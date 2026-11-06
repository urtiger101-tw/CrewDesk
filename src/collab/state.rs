//! The pure collaboration state. No I/O: every operation takes `now_ms` and returns
//! the reply plus journal events, so tests can drive time and the store owns persistence.
use super::schema::{AgentRecord, EventKind, SCHEMA_VERSION, Task, TaskStatus};
use crate::api::ApiError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollabState {
    pub version: u32,
    pub next_task: u64,
    pub agents: BTreeMap<String, AgentRecord>,
    pub tasks: BTreeMap<String, Task>,
}

impl Default for CollabState {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            next_task: 1,
            agents: BTreeMap::new(),
            tasks: BTreeMap::new(),
        }
    }
}

/// Reply value plus events for the daemon journal.
#[derive(Debug, Default)]
pub struct Outcome {
    pub value: Value,
    pub events: Vec<(EventKind, Value)>,
}

impl Outcome {
    pub fn new(value: Value) -> Self {
        Self {
            value,
            events: Vec::new(),
        }
    }
    pub fn event(mut self, kind: EventKind, data: Value) -> Self {
        self.events.push((kind, data));
        self
    }
}

pub fn invalid_transition(from: TaskStatus, to: TaskStatus) -> ApiError {
    ApiError::new(
        "invalid_transition",
        format!("task cannot move from {from:?} to {to:?}"),
    )
}

impl CollabState {
    pub fn task_mut(&mut self, id: &str) -> Result<&mut Task, ApiError> {
        self.tasks
            .get_mut(id)
            .ok_or_else(|| ApiError::new("task_not_found", format!("no task {id}")))
    }

    pub fn agent(&self, id: &str) -> Result<&AgentRecord, ApiError> {
        self.agents.get(id).ok_or_else(|| {
            ApiError::new("agent_not_registered", format!("{id} has not registered"))
        })
    }

    /// Active tasks currently held by `agent_id`.
    pub fn load_of(&self, agent_id: &str) -> u32 {
        self.tasks
            .values()
            .filter(|t| t.status.active() && t.assigned_agent_id.as_deref() == Some(agent_id))
            .count() as u32
    }

    /// Move a task through the agent state machine.
    pub fn transition(task: &mut Task, to: TaskStatus, now_ms: u64) -> Result<(), ApiError> {
        if !task.status.can_move(to) {
            return Err(invalid_transition(task.status, to));
        }
        task.status = to;
        task.updated_ms = now_ms;
        Ok(())
    }

    /// Return a task to the queue, dropping its lease and assignment.
    pub fn requeue(task: &mut Task, now_ms: u64) {
        task.status = TaskStatus::Queued;
        task.lease = None;
        task.assigned_agent_id = None;
        task.offer_message_id = None;
        task.updated_ms = now_ms;
    }

    pub fn deps_done(&self, task: &Task) -> bool {
        task.spec.depends_on.iter().all(|d| {
            self.tasks
                .get(d)
                .is_some_and(|t| t.status == TaskStatus::Succeeded)
        })
    }
}
