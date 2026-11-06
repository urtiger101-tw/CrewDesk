//! Task Router: hard filters first, then an explainable local score.
//! P3 adds an optional advisor (Luna `agent_route`); its answer is re-checked here.
use super::lease::HEARTBEAT_TTL_MS;
use super::policy::conflicts_with_active;
use super::schema::{AgentRecord, Task};
use super::state::CollabState;

/// Optional external advisor. Advice is a recommendation only; it never authorizes.
pub trait AgentAdvisor {
    fn recommend(&self, task: &Task, candidates: &[&AgentRecord]) -> Option<String>;
}

/// Why an agent may (not) take a task. Hard rules are never traded for score.
pub fn eligible(
    state: &CollabState,
    task: &Task,
    agent: &AgentRecord,
    now_ms: u64,
) -> Result<(), &'static str> {
    if !agent.online(now_ms, HEARTBEAT_TTL_MS) {
        return Err("offline");
    }
    if task.pinned().is_some_and(|p| p != agent.agent_id) {
        return Err("pinned_elsewhere");
    }
    if !agent.has_all(&task.spec.required_capabilities) {
        return Err("missing_capability");
    }
    if state.load_of(&agent.agent_id) >= agent.max_parallel_tasks {
        return Err("at_capacity");
    }
    if conflicts_with_active(task, state.tasks.values()) {
        return Err("write_scope_conflict");
    }
    Ok(())
}

fn score(state: &CollabState, task: &Task, agent: &AgentRecord) -> i64 {
    let required = task.spec.required_capabilities.len() as i64;
    let extra = agent.capabilities.len() as i64 - required;
    let load = i64::from(state.load_of(&agent.agent_id));
    // Prefer idle, then specialists (fewer unrelated capabilities).
    1000 - load * 100 - extra.max(0)
}

/// Pick an agent for `task`, or `None` when nobody passes the hard filters.
pub fn route(
    state: &CollabState,
    task: &Task,
    now_ms: u64,
    advisor: Option<&dyn AgentAdvisor>,
) -> Option<String> {
    let candidates: Vec<&AgentRecord> = state
        .agents
        .values()
        .filter(|a| eligible(state, task, a, now_ms).is_ok())
        .collect();
    if candidates.is_empty() {
        return None;
    }
    if let Some(advice) = advisor.and_then(|a| a.recommend(task, &candidates))
        && candidates.iter().any(|c| c.agent_id == advice)
    {
        return Some(advice);
    }
    candidates
        .iter()
        .max_by(|a, b| {
            score(state, task, a)
                .cmp(&score(state, task, b))
                .then_with(|| b.agent_id.cmp(&a.agent_id))
        })
        .map(|a| a.agent_id.clone())
}
