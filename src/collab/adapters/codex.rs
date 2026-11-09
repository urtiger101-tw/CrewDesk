use super::{Adapter, fit, quoted_title};
use crate::collab::schema::{Provider, Task};

/// Codex CLI agents poll `msg list` in their loop; spell out the exact commands.
pub struct Codex;

impl Adapter for Codex {
    fn provider(&self) -> Provider {
        Provider::Codex
    }
    fn envelope(&self, task: &Task) -> String {
        fit(format!(
            "[crewdesk task {id}] {title} | accept: crewdesk-hub task accept {id} | then report with task progress/complete {id} --lease TOKEN | scopes: {scopes}",
            id = task.task_id,
            title = quoted_title(task),
            scopes = if task.spec.write_scopes.is_empty() {
                "-".into()
            } else {
                task.spec.write_scopes.join(",")
            },
        ))
    }
}
