//! P1 capability registry and heartbeat.
use super::lease::{self, HEARTBEAT_TTL_MS, RUN_MS};
use super::policy::{Caller, reserved_agent_id};
use super::schema::{AgentRecord, EventKind, Provider, TaskStatus};
use super::state::{CollabState, Outcome};
use crate::api::ApiError;
use serde_json::json;

pub struct Registration {
    pub provider: Provider,
    pub role: String,
    pub capabilities: Vec<String>,
    pub max_parallel_tasks: u32,
    pub pane_id: Option<String>,
}

pub fn valid_capability(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 48
        && c.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
}

impl CollabState {
    /// Register (or re-register) the verified caller. A new instance id invalidates old leases.
    pub fn register(
        &mut self,
        caller: &Caller,
        reg: Registration,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        let agent_id = caller.agent()?.to_string();
        if reserved_agent_id(&agent_id) {
            return Err(ApiError::invalid("agent id is reserved"));
        }
        if reg.capabilities.len() > 32 || !reg.capabilities.iter().all(|c| valid_capability(c)) {
            return Err(ApiError::invalid(
                "capabilities: up to 32 of [a-z0-9-_.], 1..48 bytes",
            ));
        }
        if !(1..=8).contains(&reg.max_parallel_tasks) {
            return Err(ApiError::invalid("max-parallel must be 1..8"));
        }
        let role = crate::api::clean_text(&reg.role, 48).unwrap_or_else(|| "agent".into());
        let registered_ms = self
            .agents
            .get(&agent_id)
            .map_or(now_ms, |a| a.registered_ms);
        let mut capabilities = reg.capabilities;
        capabilities.sort();
        capabilities.dedup();
        let record = AgentRecord {
            agent_id: agent_id.clone(),
            instance_id: format!("inst-{}", &lease::fresh_token()[..12]),
            provider: reg.provider,
            role,
            capabilities,
            pane_id: reg.pane_id,
            max_parallel_tasks: reg.max_parallel_tasks,
            registered_ms,
            last_heartbeat_ms: now_ms,
        };
        let value = json!({"agent": record});
        let event = json!({"agent_id": agent_id, "instance_id": record.instance_id, "provider": record.provider});
        self.agents.insert(agent_id, record);
        Ok(Outcome::new(value).event(EventKind::AgentRegistered, event))
    }

    /// Heartbeat from the current instance; renews that instance's running leases.
    pub fn heartbeat(
        &mut self,
        caller: &Caller,
        instance_id: &str,
        now_ms: u64,
    ) -> Result<Outcome, ApiError> {
        let agent_id = caller.agent()?.to_string();
        let agent = self
            .agents
            .get_mut(&agent_id)
            .ok_or_else(|| ApiError::new("agent_not_registered", "register first"))?;
        if agent.instance_id != instance_id {
            return Err(ApiError::new(
                "stale_instance",
                "instance id was replaced by a newer register",
            ));
        }
        agent.last_heartbeat_ms = now_ms;
        let mut renewed = 0;
        for task in self.tasks.values_mut() {
            if let Some(lease) = task.lease.as_mut()
                && lease.instance_id == instance_id
                && matches!(
                    task.status,
                    TaskStatus::Accepted | TaskStatus::Running | TaskStatus::Blocked
                )
                && now_ms <= lease.expires_ms
            {
                lease.expires_ms = now_ms.saturating_add(RUN_MS);
                renewed += 1;
            }
        }
        Ok(Outcome::new(
            json!({"agent_id": agent_id, "renewed_leases": renewed}),
        ))
    }

    pub fn agents_json(&self, now_ms: u64) -> serde_json::Value {
        let agents: Vec<_> = self
            .agents
            .values()
            .map(|a| {
                json!({
                    "agent_id": a.agent_id,
                    "instance_id": a.instance_id,
                    "provider": a.provider,
                    "role": a.role,
                    "capabilities": a.capabilities,
                    "pane_id": a.pane_id,
                    "max_parallel_tasks": a.max_parallel_tasks,
                    "active_tasks": self.load_of(&a.agent_id),
                    "online": a.online(now_ms, HEARTBEAT_TTL_MS),
                    "last_heartbeat_ms": a.last_heartbeat_ms,
                })
            })
            .collect();
        json!({"agents": agents})
    }
}
