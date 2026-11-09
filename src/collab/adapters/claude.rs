use super::{Adapter, fit, quoted_title};
use crate::collab::schema::{Provider, Task};

/// Claude Code agents read the Inbox from hooks; keep the task first and the steps short.
pub struct Claude;

impl Adapter for Claude {
    fn provider(&self) -> Provider {
        Provider::Claude
    }
    fn envelope(&self, task: &Task) -> String {
        fit(format!(
            "CrewDesk offers task {id}: {title}. Run `crewdesk-hub task accept {id}` to take it (offer expires), report via `task progress`/`task complete` with the lease token. Capabilities: {caps}.",
            id = task.task_id,
            title = quoted_title(task),
            caps = if task.spec.required_capabilities.is_empty() {
                "any".into()
            } else {
                task.spec.required_capabilities.join(",")
            },
        ))
    }
}
