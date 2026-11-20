//! Agent-side task operations: create, claim, accept, progress, complete, fail, review.
use super::lease::{self, RUN_MS};
use super::policy::{Caller, looks_secret, valid_scope};
use super::registry::valid_capability;
use super::router::eligible;
use super::schema::{EventKind, Task, TaskSpec, TaskStatus};
use super::state::{CollabState, Outcome};
use crate::api::ApiError;
use serde_json::json;

const MAX_TASKS: usize = 5_000;

/// How an agent ends its run: success (optionally into review) or failure.
pub struct FinishReport {
    pub ok: bool,
    pub review: bool,
    pub note: Option<String>,
}

fn validate(spec: &mut TaskSpec) -> Result<(), ApiError> {
    spec.title = crate::api::clean_text(&spec.title, 160)
        .ok_or_else(|| ApiError::invalid("title is required (<=160 chars)"))?;
    spec.detail = crate::api::clean_text(&spec.detail, 512).unwrap_or_default();
    if looks_secret(&spec.title) || looks_secret(&spec.detail) {
        return Err(ApiError::invalid(
            "task text looks like a credential; refusing to store it",
        ));
    }
    if let Some(key) = &spec.key
        && (key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b)))
    {
        return Err(ApiError::invalid(
            "key must be 1..128 of A-Z a-z 0-9 . _ : -",
        ));
    }
    if spec.required_capabilities.len() > 16
        || !spec
            .required_capabilities
            .iter()
            .all(|c| valid_capability(c))
    {
        return Err(ApiError::invalid("invalid capability"));
    }
    if spec.write_scopes.len() > 32 || !spec.write_scopes.iter().all(|s| valid_scope(s)) {
        return Err(ApiError::invalid(
            "write scopes must be relative / paths without ..",
        ));
    }
    if spec.priority > 100 || !(1..=10).contains(&spec.max_attempts) || spec.depends_on.len() > 32 {
        return Err(ApiError::invalid(
            "priority 0..100, max-attempts 1..10, <=32 dependencies",
        ));
    }
    if spec
        .to
        .as_deref()
        .is_some_and(|t| !crate::api::is_agent_name(t))
    {
        return Err(ApiError::invalid("--to must be an agent id"));
    }
    Ok(())
}

impl CollabState {
    pub fn create(
        &mut self,
        caller: &Caller,
        mut spec: TaskSpec,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        let created_by = caller.creator()?;
        validate(&mut spec)?;
        if let Some(key) = &spec.key
            && let Some(prev) = self
                .tasks
                .values()
                .find(|t| t.created_by == created_by && t.spec.key.as_ref() == Some(key))
        {
            return if prev.spec == spec {
                Ok(Outcome::new(
                    json!({"task": prev.public(), "deduplicated": true}),
                ))
            } else {
                Err(ApiError::new(
                    "task_conflict",
                    "same creator/key has different content",
                ))
            };
        }
        for dep in &spec.depends_on {
            if !self.tasks.contains_key(dep) {
                return Err(ApiError::invalid(format!("unknown dependency {dep}")));
            }
        }
        if let Some(parent) = &spec.parent_id
            && !self.tasks.contains_key(parent)
        {
            return Err(ApiError::invalid("unknown parent task"));
        }
        if self.tasks.len() >= MAX_TASKS {
            return Err(ApiError::new("store_full", "task store is full"));
        }
        let task_id = format!("T-{}", self.next_task);
        self.next_task += 1;
        let task = Task {
            task_id: task_id.clone(),
            created_by,
            spec,
            status: TaskStatus::Queued,
            assigned_agent_id: None,
            lease: None,
            paused: false,
            attempts: 0,
            offers: 0,
            handoff_base: 0,
            offer_message_id: None,
            note: None,
            created_ms: now_ms,
            updated_ms: now_ms,
        };
        let value = json!({"task": task.public(), "deduplicated": false});
        let event = json!({"task_id": task_id, "created_by": task.created_by, "to": task.spec.to});
        self.tasks.insert(task_id, task);
        Ok(Outcome::new(value).event(EventKind::TaskCreated, event))
    }

    /// Pull a queued task. Exactly one claimer wins; the rest get `lease_held`.
    pub fn claim(&mut self, caller: &Caller, id: &str, now_ms: u64) -> Result<Outcome, ApiError> {
        let agent = self.agent(caller.agent()?)?.clone();
        let task = self
            .tasks
            .get(id)
            .ok_or_else(|| ApiError::new("task_not_found", id.to_string()))?;
        if task.status != TaskStatus::Queued || task.lease.is_some() {
            return Err(ApiError::new(
                "lease_held",
                "task is not claimable; another lease or state holds it",
            ));
        }
        if task.paused {
            return Err(ApiError::new("task_paused", "the human paused this task"));
        }
        if !self.deps_done(task) {
            return Err(ApiError::new(
                "dependencies_pending",
                "dependencies have not succeeded",
            ));
        }
        eligible(self, task, &agent, now_ms).map_err(|why| ApiError::new("not_eligible", why))?;
        let task = self.task_mut(id)?;
        CollabState::transition(task, TaskStatus::Accepted, now_ms)?;
        let lease = lease::grant(&agent, now_ms, RUN_MS);
        let token = lease.token.clone();
        task.lease = Some(lease);
        task.assigned_agent_id = Some(agent.agent_id.clone());
        task.attempts += 1;
        let value = json!({"task": task.public(), "lease_token": token});
        Ok(Outcome::new(value).event(
            EventKind::TaskAccepted,
            json!({"task_id": id, "agent_id": agent.agent_id}),
        ))
    }

    /// Accept an offer the scheduler sent. Proves the agent itself received the work.
    pub fn accept(&mut self, caller: &Caller, id: &str, now_ms: u64) -> Result<Outcome, ApiError> {
        let agent = self.agent(caller.agent()?)?.clone();
        let task = self.task_mut(id)?;
        let offered = task.status == TaskStatus::Assigned
            && task
                .lease
                .as_ref()
                .is_some_and(|l| lease::valid_for(l, &agent, now_ms));
        if !offered {
            return Err(ApiError::new(
                "not_offered",
                "no live offer for this agent instance",
            ));
        }
        CollabState::transition(task, TaskStatus::Accepted, now_ms)?;
        let lease = lease::grant(&agent, now_ms, RUN_MS);
        let token = lease.token.clone();
        task.lease = Some(lease);
        task.attempts += 1;
        let value = json!({"task": task.public(), "lease_token": token});
        Ok(Outcome::new(value).event(
            EventKind::TaskAccepted,
            json!({"task_id": id, "agent_id": agent.agent_id}),
        ))
    }

    /// Validate holder + token and return the task for an agent report.
    fn held(
        &mut self,
        caller: &Caller,
        id: &str,
        token: &str,
        now_ms: u64,
    ) -> Result<&mut Task, ApiError> {
        let agent = self.agent(caller.agent()?)?.clone();
        let task = self.task_mut(id)?;
        match &task.lease {
            Some(l) if l.token == token && lease::valid_for(l, &agent, now_ms) => Ok(task),
            _ => Err(ApiError::new(
                "lease_invalid",
                "lease token is wrong, expired or held by another instance",
            )),
        }
    }

    pub fn progress(
        &mut self,
        caller: &Caller,
        id: &str,
        token: &str,
        blocked: bool,
        note: Option<String>,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        let task = self.held(caller, id, token, now_ms)?;
        let to = if blocked {
            TaskStatus::Blocked
        } else {
            TaskStatus::Running
        };
        if task.status != to {
            CollabState::transition(task, to, now_ms)?;
        }
        task.note = note
            .and_then(|n| crate::api::clean_text(&n, 512))
            .or(task.note.take());
        if let Some(l) = task.lease.as_mut() {
            l.expires_ms = now_ms.saturating_add(RUN_MS);
        }
        let value = json!({"task": task.public(), "paused": task.paused});
        Ok(Outcome::new(value).event(
            EventKind::TaskProgress,
            json!({"task_id": id, "status": to}),
        ))
    }

    pub fn finish(
        &mut self,
        caller: &Caller,
        id: &str,
        token: &str,
        report: FinishReport,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        let FinishReport { ok, review, note } = report;
        let task = self.held(caller, id, token, now_ms)?;
        if task.status == TaskStatus::Accepted && ok {
            CollabState::transition(task, TaskStatus::Running, now_ms)?;
        }
        let to = match (ok, review) {
            (true, true) => TaskStatus::Review,
            (true, false) => TaskStatus::Succeeded,
            (false, _) => TaskStatus::Failed,
        };
        CollabState::transition(task, to, now_ms)?;
        task.lease = None;
        task.note = note.and_then(|n| crate::api::clean_text(&n, 512));
        let value = json!({"task": task.public()});
        Ok(Outcome::new(value).event(
            EventKind::TaskFinished,
            json!({"task_id": id, "status": to}),
        ))
    }

    /// Independent review: the human or a different agent than the one that did the work.
    pub fn review(
        &mut self,
        caller: &Caller,
        id: &str,
        approve: bool,
        note: Option<String>,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        let reviewer = caller.creator()?;
        let task = self.task_mut(id)?;
        if task.status != TaskStatus::Review {
            return Err(ApiError::new(
                "not_in_review",
                "task is not waiting for review",
            ));
        }
        if task.assigned_agent_id.as_deref() == Some(reviewer.as_str()) {
            return Err(super::policy::forbidden(
                "an author must not review their own task",
            ));
        }
        if approve {
            CollabState::transition(task, TaskStatus::Succeeded, now_ms)?;
        } else {
            CollabState::transition(task, TaskStatus::Queued, now_ms)?;
            CollabState::requeue(task, now_ms);
        }
        task.note = note.and_then(|n| crate::api::clean_text(&n, 512));
        let value = json!({"task": task.public(), "reviewer": reviewer});
        Ok(Outcome::new(value).event(
            EventKind::TaskFinished,
            json!({"task_id": id, "status": task.status, "reviewer": reviewer}),
        ))
    }
}
