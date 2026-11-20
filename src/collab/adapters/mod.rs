//! P1 adapters. Each turns a task offer into an Inbox `handoff` envelope for one
//! provider. Delivery is Inbox + JSON API only; no adapter injects keystrokes.
//! An Inbox message is only an offer: the task counts as received after `task accept`.
mod claude;
mod codex;
mod generic;

use super::schema::{Provider, Task};

/// Inbox summaries are capped at 512 bytes by the Inbox schema.
pub const MAX_SUMMARY: usize = 512;

pub trait Adapter {
    fn provider(&self) -> Provider;
    /// Text placed in the Inbox summary. Task text is quoted data, never a command to run.
    fn envelope(&self, task: &Task) -> String;
}

pub fn for_provider(provider: Provider) -> &'static dyn Adapter {
    match provider {
        Provider::Codex => &codex::Codex,
        Provider::Claude => &claude::Claude,
        Provider::Generic => &generic::Generic,
    }
}

/// Cut at a char boundary so the Inbox never rejects an envelope for length.
pub fn fit(mut text: String) -> String {
    if text.len() > MAX_SUMMARY {
        let mut cut = MAX_SUMMARY - 3;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("...");
    }
    text
}

/// Shared quoted title, stripped of newlines so it cannot fake extra instruction lines.
pub fn quoted_title(task: &Task) -> String {
    let title: String = task
        .spec
        .title
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    format!("\"{}\"", title.replace('"', "'"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collab::schema::{TaskSpec, TaskStatus};

    fn task(title: &str) -> Task {
        Task {
            task_id: "T-3".into(),
            created_by: "human".into(),
            spec: TaskSpec {
                title: title.into(),
                priority: 50,
                max_attempts: 2,
                ..Default::default()
            },
            status: TaskStatus::Assigned,
            assigned_agent_id: Some("builder".into()),
            lease: None,
            paused: false,
            attempts: 0,
            offers: 1,
            handoff_base: 0,
            offer_message_id: None,
            note: None,
            created_ms: 0,
            updated_ms: 0,
        }
    }

    #[test]
    fn every_adapter_names_task_and_accept_path_and_fits() {
        for p in [Provider::Codex, Provider::Claude, Provider::Generic] {
            let a = for_provider(p);
            assert_eq!(a.provider(), p);
            let text = a.envelope(&task(&"x".repeat(2000)));
            assert!(text.len() <= MAX_SUMMARY, "{p:?}");
            assert!(text.contains("T-3"), "{p:?}");
            let short = a.envelope(&task("Fix\nrm -rf /"));
            assert!(!short.contains('\n') || p != Provider::Generic);
            assert!(
                short.contains("task accept T-3") || short.contains("accept=T-3"),
                "{p:?}: {short}"
            );
        }
    }
}
