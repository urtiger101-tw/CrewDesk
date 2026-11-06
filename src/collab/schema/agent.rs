use serde::{Deserialize, Serialize};

/// Which adapter delivers work to the agent. Unknown providers use `Generic`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Codex,
    Claude,
    Generic,
}

impl Provider {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "codex" => Self::Codex,
            "claude" => Self::Claude,
            "generic" => Self::Generic,
            _ => return None,
        })
    }
}

/// One logical agent. `agent_id` is permanent; `instance_id` changes on every register.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRecord {
    pub agent_id: String,
    pub instance_id: String,
    pub provider: Provider,
    pub role: String,
    pub capabilities: Vec<String>,
    /// Pane the registering call came from; display/diagnostic only, never identity.
    pub pane_id: Option<String>,
    pub max_parallel_tasks: u32,
    pub registered_ms: u64,
    pub last_heartbeat_ms: u64,
}

impl AgentRecord {
    /// An agent is online while its heartbeat is younger than `ttl_ms`.
    pub fn online(&self, now_ms: u64, ttl_ms: u64) -> bool {
        now_ms.saturating_sub(self.last_heartbeat_ms) <= ttl_ms
    }

    pub fn has_all(&self, required: &[String]) -> bool {
        required.iter().all(|c| self.capabilities.contains(c))
    }
}
