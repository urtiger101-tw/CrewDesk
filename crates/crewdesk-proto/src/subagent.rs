//! Snapshot DTOs of the subagent view: the daemon's complete replacement for one epoch,
//! and the bounds a receiver checks before it trusts a frame.
use serde::{Deserialize, Serialize};

pub const MAX_CHILDREN: usize = 64;
/// Retained text per child; older text is dropped from the front.
pub const MAX_CONTENT_BYTES: usize = 8 * 1024;
pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_MESSAGE_CHARS: usize = 160;

/// Non-terminal display state. `Unknown` and `Error` stay visible until `complete`.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChildState {
    Running,
    Unknown,
    Error,
}

impl ChildState {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "running" => Self::Running,
            "unknown" => Self::Unknown,
            "error" => Self::Error,
            _ => return None,
        })
    }
}

/// One child as a viewer sees it. All text is already sanitized and bounded by the daemon.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ChildView {
    pub pane_id: u64,
    pub source: String,
    pub child: String,
    pub agent: Option<String>,
    pub label: String,
    pub state: ChildState,
    pub message: Option<String>,
    pub content: String,
    /// Older text was dropped, by the daemon's bound or by a smaller snapshot budget.
    pub truncated: bool,
    /// The last lifecycle signal was a stop attempt with no confirmed end.
    #[serde(default)]
    pub stop_reported: bool,
}

/// Complete replacement of the daemon's children for one epoch. Absent means closed.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Snapshot {
    pub daemon_epoch: String,
    pub revision: u64,
    pub children: Vec<ChildView>,
}

impl Snapshot {
    /// Receiver-side bound check: a frame from the daemon is still an external input.
    pub fn validate(&self) -> bool {
        self.daemon_epoch.len() <= 256
            && self.children.len() <= MAX_CHILDREN
            && self.children.iter().all(|child| {
                is_identifier(&child.source)
                    && is_identifier(&child.child)
                    && child.agent.as_deref().is_none_or(is_identifier)
                    && child.label.chars().count() <= MAX_LABEL_CHARS
                    && child
                        .message
                        .as_deref()
                        .is_none_or(|m| m.chars().count() <= MAX_MESSAGE_CHARS)
                    && child.content.len() <= MAX_CONTENT_BYTES
            })
    }
}

/// Children of `pane_id` that are running and have not reported a stop attempt.
pub fn running_children(snapshot: &Snapshot, pane_id: u64) -> usize {
    snapshot
        .children
        .iter()
        .filter(|c| c.pane_id == pane_id && c.state == ChildState::Running && !c.stop_reported)
        .count()
}

/// `1..=80` ASCII letters, digits, colon, dot, underscore or hyphen.
pub fn is_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-'))
}
