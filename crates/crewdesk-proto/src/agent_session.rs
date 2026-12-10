//! Snapshot DTOs of hub-owned protocol agent sessions (`crewdesk-hub agent-session`): the
//! daemon's complete replacement for one epoch, and the bounds a receiver checks before it
//! trusts a frame. The daemon builds every string already sanitized and bounded.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_SESSIONS: usize = 16;
/// Transcript entries the daemon keeps per session (`read` returns all of them); older
/// entries are dropped from the front.
pub const MAX_ENTRIES: usize = 400;
/// Bytes of all entry texts the daemon keeps per session; older entries go first.
pub const MAX_SESSION_BYTES: usize = 512 * 1024;
/// Text of one entry (one assistant message, one tool output, ...).
pub const MAX_ENTRY_BYTES: usize = 16 * 1024;
/// Entries per session in a desktop snapshot: the tail of the transcript.
pub const MAX_SNAPSHOT_ENTRIES: usize = 80;
/// Target size of one serialized desktop snapshot; the daemon trims entries to fit.
pub const SNAPSHOT_BUDGET_BYTES: usize = 256 * 1024;
/// Below this frame budget the daemon withholds the `agent_sessions` capability.
pub const MIN_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_PENDING: usize = 4;
pub const MAX_OPTIONS: usize = 6;
pub const MAX_OPTION_ID_BYTES: usize = 128;
/// Tool input shown under a permission request (pretty JSON or the command), truncated.
pub const MAX_DETAIL_BYTES: usize = 4 * 1024;
pub const MAX_LABEL_CHARS: usize = 160;
pub const MAX_TITLE_CHARS: usize = 120;
/// Model names, provider ids, cwd, error lines.
pub const MAX_FIELD_BYTES: usize = 1024;

/// Lifecycle of one session as a viewer sees it.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Spawned; the handshake has not finished.
    Starting,
    /// Ready for a prompt.
    Idle,
    /// A turn is running.
    Working,
    /// A turn is waiting on a permission decision.
    Blocked,
    /// The agent process ended (stopped, or exited by itself).
    Exited,
    /// The handshake failed or the agent reported a fatal error.
    Failed,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// A prompt the user sent.
    User,
    Assistant,
    Reasoning,
    /// A tool call; `text` is its one-line summary.
    Tool,
    /// A tool result; `status` is completed / failed / declined.
    ToolResult,
    /// A permission request and, once answered, its decision in `status`.
    Permission,
    Notice,
    Error,
    /// End of a turn; `status` is the outcome, `text` a usage line when known.
    TurnEnd,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Monotonic per session; a viewer uses it to keep scroll position across snapshots. A
    /// streamed (`partial`) entry keeps its seq when the complete message replaces its text.
    pub seq: u64,
    pub kind: EntryKind,
    /// For `Tool` / `ToolResult` / `Permission`: the provider call or request id.
    pub ref_id: Option<String>,
    /// `Tool`: the tool name.
    pub name: Option<String>,
    pub text: String,
    pub status: Option<String>,
    /// Streamed assistant/reasoning text that has not received its complete message yet.
    #[serde(default)]
    pub partial: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct OptionView {
    /// Passed back unchanged as `agent-session respond --option ID`.
    pub id: String,
    pub label: String,
    pub kind: OptionKind,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct QuestionOptionView {
    pub label: String,
    pub description: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct QuestionView {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOptionView>,
    pub multi_select: bool,
    pub allow_other: bool,
    pub secret: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RespondDecision {
    Select {
        option_id: String,
    },
    Answer {
        answers: BTreeMap<String, Vec<String>>,
    },
    Deny {
        message: Option<String>,
    },
    Cancel,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PermissionView {
    pub request_id: String,
    pub tool: String,
    /// One line: the command, the path, or the tool name.
    pub summary: String,
    /// What the tool would do, in full up to `MAX_DETAIL_BYTES` (the user decides from this).
    pub detail: String,
    pub options: Vec<OptionView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<QuestionView>,
}

/// Wire limits match the provider question parser. Keep the entire set intact for replies.
fn bounded_questions(questions: &[QuestionView]) -> bool {
    const MAX_QUESTIONS: usize = 16;
    const MAX_QUESTION_OPTIONS: usize = 32;
    const MAX_QUESTION_BYTES: usize = 16 * 1024;
    questions.len() <= MAX_QUESTIONS
        && questions
            .iter()
            .all(|q| q.options.len() <= MAX_QUESTION_OPTIONS)
        && questions
            .iter()
            .map(|q| {
                q.id.len()
                    + q.header.len()
                    + q.question.len()
                    + q.options
                        .iter()
                        .map(|o| o.label.len() + o.description.len())
                        .sum::<usize>()
            })
            .sum::<usize>()
            <= MAX_QUESTION_BYTES
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct UsageView {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SessionView {
    /// Hub id, `s<N>`.
    pub id: String,
    /// claude / codex / agy / gemini.
    pub provider: String,
    pub title: Option<String>,
    /// Pane the session was started from, when any; its card floats over that pane.
    pub pane_id: Option<u64>,
    /// Working directory the agent runs in.
    pub cwd: String,
    pub state: SessionState,
    /// Provider session/thread id once known.
    pub session_id: Option<String>,
    pub model: Option<String>,
    /// False for ACP agents: the agent may edit files without asking.
    pub enforces_read_only: bool,
    /// `read_only` or `ask`, as requested at start.
    pub approval: String,
    /// The agent accepts `steer` now (a turn is running and its id is known).
    pub can_steer: bool,
    /// The agent accepts `interrupt` now.
    pub can_interrupt: bool,
    /// The tail of the transcript (`MAX_SNAPSHOT_ENTRIES` at most in a desktop snapshot).
    pub entries: Vec<Entry>,
    /// Older entries are not in `entries` (dropped by the daemon, or left out of a snapshot).
    pub truncated: bool,
    pub pending: Vec<PermissionView>,
    /// Total of the turns so far.
    pub usage: Option<UsageView>,
    pub last_error: Option<String>,
}

/// Complete replacement of the daemon's sessions for one epoch.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub daemon_epoch: String,
    pub revision: u64,
    pub sessions: Vec<SessionView>,
}

impl Snapshot {
    /// Receiver-side bound check: a frame from the daemon is still an external input.
    pub fn validate(&self) -> bool {
        let label = |s: &str| s.chars().count() <= MAX_LABEL_CHARS;
        let field = |s: &str| s.len() <= MAX_FIELD_BYTES;
        let opt_field = |s: &Option<String>| s.as_deref().is_none_or(field);
        self.daemon_epoch.len() <= 256
            && self.sessions.len() <= MAX_SESSIONS
            && self.sessions.iter().all(|s| {
                is_session_id(&s.id)
                    && label(&s.provider)
                    && s.title
                        .as_deref()
                        .is_none_or(|t| t.chars().count() <= MAX_TITLE_CHARS)
                    && field(&s.cwd)
                    && opt_field(&s.session_id)
                    && opt_field(&s.model)
                    && label(&s.approval)
                    && opt_field(&s.last_error)
                    && s.entries.len() <= MAX_ENTRIES
                    && s.entries.iter().all(|e| {
                        e.text.len() <= MAX_ENTRY_BYTES
                            && opt_field(&e.ref_id)
                            && e.name.as_deref().is_none_or(label)
                            && e.status.as_deref().is_none_or(label)
                    })
                    && s.pending.len() <= MAX_PENDING
                    && s.pending.iter().all(|p| {
                        field(&p.request_id)
                            && label(&p.tool)
                            && label(&p.summary)
                            && p.detail.len() <= MAX_DETAIL_BYTES
                            && p.options.len() <= MAX_OPTIONS
                            && bounded_questions(&p.questions)
                            && p.options
                                .iter()
                                .all(|o| o.id.len() <= MAX_OPTION_ID_BYTES && label(&o.label))
                    })
            })
    }
}

/// `s` followed by 1..=9 ASCII digits.
pub fn is_session_id(id: &str) -> bool {
    id.strip_prefix('s')
        .is_some_and(|n| (1..=9).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str) -> SessionView {
        SessionView {
            id: id.into(),
            provider: "codex".into(),
            title: None,
            pane_id: Some(3),
            cwd: "C:/work".into(),
            state: SessionState::Idle,
            session_id: None,
            model: None,
            enforces_read_only: true,
            approval: "read_only".into(),
            can_steer: false,
            can_interrupt: false,
            entries: vec![],
            truncated: false,
            pending: vec![],
            usage: None,
            last_error: None,
        }
    }

    #[test]
    fn question_wire_round_trips_and_legacy_permissions_omit_questions() {
        use serde_json::json;
        let mut wire = json!({"request_id":"r7","tool":"requestUserInput","summary":"Color?","detail":"","options":[]});
        let legacy: PermissionView = serde_json::from_value(wire.clone()).unwrap();
        assert!(legacy.questions.is_empty());
        assert_eq!(serde_json::to_value(legacy).unwrap(), wire);
        wire["questions"] = json!([{"id":"color","header":"Color","question":"Color?",
            "options":[{"label":"Blue","description":"Cool"}],"multi_select":false,"allow_other":true,"secret":true}]);
        let view: PermissionView = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&view).unwrap(), wire);
        let mut questions = view.questions;
        assert!(bounded_questions(&questions));
        questions[0].question = "é".repeat(8192);
        assert!(!bounded_questions(&questions));
        let wire = json!({"answer":{"answers":{"color":["blue"],"size":["large","medium"]}}});
        let decision: RespondDecision = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(decision).unwrap(), wire);
    }

    #[test]
    fn validate_checks_ids_and_bounds() {
        let mut snap = Snapshot {
            daemon_epoch: "e".into(),
            revision: 1,
            sessions: vec![session("s1")],
        };
        assert!(snap.validate());
        snap.sessions[0].id = "p1".into();
        assert!(!snap.validate());
        snap.sessions[0].id = "s1".into();
        snap.sessions[0].entries.push(Entry {
            seq: 1,
            kind: EntryKind::Assistant,
            ref_id: None,
            name: None,
            text: "x".repeat(MAX_ENTRY_BYTES + 1),
            status: None,
            partial: false,
        });
        assert!(!snap.validate());
        snap.sessions[0].entries.clear();
        snap.sessions[0].pending.push(PermissionView {
            request_id: "r1".into(),
            tool: "Bash".into(),
            summary: "rm -rf x".into(),
            detail: "d".repeat(MAX_DETAIL_BYTES),
            questions: vec![],
            options: vec![OptionView {
                id: "o".repeat(MAX_OPTION_ID_BYTES),
                label: "Allow".into(),
                kind: OptionKind::AllowOnce,
            }],
        });
        assert!(snap.validate());
        snap.sessions[0].pending[0].detail.push('d');
        assert!(!snap.validate());
        snap.sessions[0].pending[0].detail.pop();
        snap.sessions[0].pending[0].options[0].id.push('o');
        assert!(!snap.validate());
        snap.sessions[0].pending.clear();
        snap.sessions[0].cwd = "c".repeat(MAX_FIELD_BYTES + 1);
        assert!(!snap.validate());
    }

    #[test]
    fn session_ids() {
        assert!(is_session_id("s1"));
        assert!(is_session_id("s123456789"));
        assert!(!is_session_id("s"));
        assert!(!is_session_id("s1234567890"));
        assert!(!is_session_id("s-1"));
    }

    #[test]
    fn states_serialize_snake_case() {
        assert_eq!(
            serde_json::to_string(&SessionState::Blocked).unwrap(),
            "\"blocked\""
        );
        assert_eq!(
            serde_json::to_string(&EntryKind::ToolResult).unwrap(),
            "\"tool_result\""
        );
    }
}
