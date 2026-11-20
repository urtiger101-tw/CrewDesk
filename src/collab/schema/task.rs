use super::TaskStatus;
use serde::{Deserialize, Serialize};

/// Exclusive lease. Only the holder instance with the current token may report on the task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub token: String,
    pub agent_id: String,
    pub instance_id: String,
    pub expires_ms: u64,
}

/// What a creator supplies. Also the dedup content for `key` retries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSpec {
    pub key: Option<String>,
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub write_scopes: Vec<String>,
    #[serde(default = "default_priority")]
    pub priority: u8,
    #[serde(default = "default_attempts")]
    pub max_attempts: u32,
    /// Assign to this agent only (A -> B handoff, or a human pin).
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
}

fn default_priority() -> u8 {
    50
}
fn default_attempts() -> u32 {
    2
}
fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub task_id: String,
    pub created_by: String,
    pub spec: TaskSpec,
    pub status: TaskStatus,
    pub assigned_agent_id: Option<String>,
    /// Never serialized to events or list output; see `Task::public`.
    pub lease: Option<Lease>,
    pub paused: bool,
    /// Runs started (accept/claim). Compared with `spec.max_attempts` after failure.
    pub attempts: u32,
    /// Offers sent; part of the deterministic Inbox key so re-sends deduplicate.
    pub offers: u32,
    /// Offer count at the last human resume; offers since then are capped by `MAX_HANDOFFS`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub handoff_base: u32,
    pub offer_message_id: Option<String>,
    pub note: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl Task {
    /// The pinned recipient, if a creator or human chose one.
    pub fn pinned(&self) -> Option<&str> {
        self.spec.to.as_deref()
    }

    pub fn offer_key(&self) -> String {
        format!("task-{}-o{}", self.task_id, self.offers)
    }

    /// JSON view without the lease token.
    pub fn public(&self) -> serde_json::Value {
        serde_json::json!({
            "task_id": self.task_id,
            "created_by": self.created_by,
            "title": self.spec.title,
            "detail": self.spec.detail,
            "required_capabilities": self.spec.required_capabilities,
            "depends_on": self.spec.depends_on,
            "write_scopes": self.spec.write_scopes,
            "priority": self.spec.priority,
            "max_attempts": self.spec.max_attempts,
            "to": self.spec.to,
            "parent_id": self.spec.parent_id,
            "key": self.spec.key,
            "status": self.status,
            "assigned_agent_id": self.assigned_agent_id,
            "lease_expires_ms": self.lease.as_ref().map(|l| l.expires_ms),
            "paused": self.paused,
            "attempts": self.attempts,
            "offers": self.offers,
            "offer_message_id": self.offer_message_id,
            "note": self.note,
            "created_ms": self.created_ms,
            "updated_ms": self.updated_ms,
        })
    }
}
