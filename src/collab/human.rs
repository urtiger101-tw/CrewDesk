//! Human Control: pause, resume, take over, reassign, cancel. Never accepted from agent panes.
use super::policy::Caller;
use super::schema::{EventKind, HUMAN, TaskStatus};
use super::state::{CollabState, Outcome, invalid_transition};
use crate::api::ApiError;
use serde_json::json;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanOp {
    Pause,
    Resume,
    /// Revoke the lease, pull the task back and keep it paused for the human.
    Takeover,
    /// Revoke the lease and queue it again, optionally pinned to another agent.
    Reassign {
        to: Option<String>,
    },
    Cancel,
    /// Human marks a taken-over or reviewed task as done.
    Complete,
}

impl CollabState {
    pub fn human(
        &mut self,
        caller: &Caller,
        id: &str,
        op: HumanOp,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        caller.require_human()?;
        if let HumanOp::Reassign { to: Some(to) } = &op
            && !crate::api::is_agent_name(to)
        {
            return Err(ApiError::invalid("--to must be an agent id"));
        }
        let task = self.task_mut(id)?;
        let previous = task.assigned_agent_id.clone();
        match &op {
            HumanOp::Pause => task.paused = true,
            HumanOp::Resume => {
                task.paused = false;
                task.handoff_base = task.offers;
            }
            HumanOp::Takeover | HumanOp::Reassign { .. } | HumanOp::Cancel => {
                let to = if op == HumanOp::Cancel {
                    TaskStatus::Canceled
                } else {
                    TaskStatus::Queued
                };
                if !task.status.human_can_move(to) {
                    return Err(invalid_transition(task.status, to));
                }
                CollabState::requeue(task, now_ms);
                task.status = to;
                match &op {
                    HumanOp::Takeover => {
                        task.paused = true;
                        task.assigned_agent_id = Some(HUMAN.into());
                    }
                    HumanOp::Reassign { to } => {
                        task.paused = false;
                        task.spec.to = to.clone();
                    }
                    _ => {}
                }
            }
            HumanOp::Complete => {
                if task.status.terminal() {
                    return Err(invalid_transition(task.status, TaskStatus::Succeeded));
                }
                task.lease = None;
                task.status = TaskStatus::Succeeded;
                task.paused = false;
            }
        }
        task.updated_ms = now_ms;
        let value = json!({"task": task.public(), "previous_agent_id": previous});
        let event = json!({"task_id": id, "op": op, "previous_agent_id": previous});
        Ok(Outcome::new(value).event(EventKind::TaskHuman, event))
    }
}
