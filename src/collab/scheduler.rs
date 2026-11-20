//! P2 daemon-resident scheduler. One `tick` expires leases, retries failures and
//! offers ready tasks. The daemon housekeeping thread and every collab request call it.
use super::lease::{self, OFFER_MS};
use super::router::{AgentAdvisor, route};
use super::schema::{EventKind, TaskStatus};
use super::state::{CollabState, Outcome};
use serde_json::json;

/// Maximum offer/requeue attempts since creation (or last human resume) before pausing the task.
pub const MAX_HANDOFFS: u32 = 6;

impl CollabState {
    pub fn tick(&mut self, now_ms: u64, advisor: Option<&dyn AgentAdvisor>) -> Outcome {
        let mut out = Outcome::default();
        self.expire(now_ms, &mut out);
        self.retry_failed(now_ms);
        self.offer_ready(now_ms, advisor, &mut out);
        out
    }

    /// Lapsed or orphaned leases: offers go back to the queue; started work needs reconciling.
    fn expire(&mut self, now_ms: u64, out: &mut Outcome) {
        let agents = self.agents.clone();
        for task in self.tasks.values_mut() {
            let Some(l) = &task.lease else { continue };
            let current = agents
                .get(&l.agent_id)
                .is_some_and(|a| a.instance_id == l.instance_id);
            if current && now_ms <= l.expires_ms {
                continue;
            }
            let from = task.status;
            if from == TaskStatus::Assigned {
                CollabState::requeue(task, now_ms);
            } else if CollabState::transition(task, TaskStatus::RecoveryRequired, now_ms).is_ok() {
                task.lease = None;
            } else {
                continue;
            }
            out.events.push((
                EventKind::TaskLeaseExpired,
                json!({"task_id": task.task_id, "from": from, "to": task.status, "instance_replaced": !current}),
            ));
        }
    }

    fn retry_failed(&mut self, now_ms: u64) {
        for task in self.tasks.values_mut() {
            if task.status == TaskStatus::Failed && task.attempts < task.spec.max_attempts {
                CollabState::requeue(task, now_ms);
            }
        }
    }

    fn offer_ready(&mut self, now_ms: u64, advisor: Option<&dyn AgentAdvisor>, out: &mut Outcome) {
        let mut ready: Vec<(u8, u64, String)> = self
            .tasks
            .values()
            .filter(|t| t.status == TaskStatus::Queued && !t.paused && t.lease.is_none())
            .filter(|t| self.deps_done(t))
            .map(|t| (t.spec.priority, t.created_ms, t.task_id.clone()))
            .collect();
        // Highest priority first, then oldest.
        ready.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        for (_, _, id) in ready {
            let Some(task) = self.tasks.get(&id) else {
                continue;
            };
            if task.offers.saturating_sub(task.handoff_base) >= MAX_HANDOFFS {
                let offers = task.offers;
                if let Some(task) = self.tasks.get_mut(&id) {
                    task.paused = true;
                    task.updated_ms = now_ms;
                }
                out.events.push((
                    EventKind::TaskGuard,
                    json!({
                        "task_id": id,
                        "reason": "max_handoffs",
                        "offers": offers,
                    }),
                ));
                continue;
            }
            let Some(agent_id) = route(self, task, now_ms, advisor) else {
                continue;
            };
            let Some(agent) = self.agents.get(&agent_id).cloned() else {
                continue;
            };
            let Some(task) = self.tasks.get_mut(&id) else {
                continue;
            };
            if CollabState::transition(task, TaskStatus::Assigned, now_ms).is_err() {
                continue;
            }
            task.lease = Some(lease::grant(&agent, now_ms, OFFER_MS));
            task.assigned_agent_id = Some(agent_id.clone());
            task.offers += 1;
            task.offer_message_id = None;
            out.events.push((
                EventKind::TaskOffered,
                json!({"task_id": id, "agent_id": agent_id}),
            ));
        }
    }

    /// Offers whose Inbox message is not confirmed yet (also re-sent after a restart).
    pub fn undelivered(&self) -> Vec<(String, String)> {
        self.tasks
            .values()
            .filter(|t| t.status == TaskStatus::Assigned && t.offer_message_id.is_none())
            .filter_map(|t| Some((t.task_id.clone(), t.assigned_agent_id.clone()?)))
            .collect()
    }
}
