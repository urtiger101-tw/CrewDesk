//! Shared event model and the codec contract every provider adapter implements.
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// ACP agents differ only in how they are launched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AcpFlavor {
    /// Antigravity: `agy acp`.
    Agy,
    /// Gemini CLI: `gemini --experimental-acp` (newer releases: `--acp`).
    Gemini,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "provider", content = "flavor")]
pub enum Provider {
    Claude,
    Codex,
    Acp(AcpFlavor),
}

impl Provider {
    /// Default executable name looked up on PATH.
    pub fn program(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::Acp(AcpFlavor::Agy) => "agy",
            Provider::Acp(AcpFlavor::Gemini) => "gemini",
        }
    }

    pub fn name(self) -> &'static str {
        self.program()
    }
}

/// How much the agent may do without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMode {
    /// Ask for the safest mode the protocol can enforce: Codex `sandbox: "read-only"` +
    /// `approvalPolicy: "untrusted"`, Claude `--permission-mode plan`. ACP cannot enforce it;
    /// such codecs report `enforces_read_only: false`.
    #[default]
    ReadOnly,
    /// Use the provider's normal settings; permission requests reach the caller.
    Ask,
}

/// What the caller wants for the session. Codecs map this to argv and handshake fields.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    /// Working directory of the agent session. Required by Codex and ACP.
    pub cwd: PathBuf,
    pub model: Option<String>,
    /// Provider session/thread id to resume instead of starting a new one.
    pub resume: Option<String>,
    pub approval: ApprovalMode,
}

/// What the protocol defines. `true` only when the provider's protocol has the operation;
/// a live probe confirms it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub provider: Provider,
    /// Assistant text arrives as deltas while the model is still writing.
    pub streaming_text: bool,
    /// Tool permission requests are delivered to the client for an explicit decision.
    pub permission_requests: bool,
    /// [`Codec::steer`] adds input to a running turn (not merely queues it).
    pub steer_mid_turn: bool,
    pub interrupt: bool,
    pub resume: bool,
    /// [`ApprovalMode::ReadOnly`] is enforced by the agent, not only requested.
    pub enforces_read_only: bool,
    /// Short caveats, e.g. "experimental in codex 0.171".
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PermissionOption {
    /// Passed back in [`Decision::Select`]. ACP: the agent's `optionId`. Other codecs define
    /// stable ids of their own (e.g. `allow_once`, `allow_session`).
    pub id: String,
    pub label: String,
    pub kind: PermissionKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
    pub allow_other: bool,
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PermissionRequest {
    /// Codec-issued key passed back to [`Codec::respond_permission`]. Unique per session.
    pub request_id: String,
    /// Tool or action name, e.g. `Bash`, `commandExecution`, `fileChange`.
    pub tool: String,
    /// One line a human can approve: the command, the file, or the tool title.
    pub summary: String,
    /// The provider's raw input/params for display.
    pub input: Value,
    /// For questions, answer with `Decision::Answer`; options hold only reject choices.
    /// Ordinary approvals advertise the choices the provider can honor.
    pub options: Vec<PermissionOption>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
}

/// A caller's explicit answer to a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "decision")]
pub enum Decision {
    /// Choose one of the request's [`PermissionOption`]s by id.
    Select { option_id: String },
    /// One entry per question, keyed by the advertised id.
    Answer {
        answers: BTreeMap<String, Vec<String>>,
    },
    /// Refuse; the turn continues (Codex `decline`, Claude `deny`, ACP the reject-once option).
    Deny { message: Option<String> },
    /// Refuse and end the turn (Codex `cancel`, ACP `cancelled`, Claude deny + interrupt).
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Completed,
    Failed,
    /// Not run because a permission was refused.
    Declined,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum TurnOutcome {
    Completed,
    Interrupted,
    /// The provider ended the turn for a limit or refusal (`max_tokens`, `refusal`, ...).
    Stopped {
        reason: String,
    },
    Failed {
        message: String,
    },
}

/// Whole-turn usage. `input_tokens` counts every input token including cached reads and cache
/// writes, so the numbers compare across providers.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

/// Normalized agent events. Codecs emit only what the provider actually reported, except the
/// synthesized ones documented on the variant.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Event {
    /// The provider session/thread id is known. May arrive after [`Codec::ready`] is true
    /// (Claude reports `system/init` only after the first prompt).
    SessionStarted {
        session_id: String,
        model: Option<String>,
    },
    /// Synthesized by Claude and ACP codecs when they send a prompt (`prompt` returns only
    /// lines, so the event is queued and delivered first in the next `decode` or `on_eof`
    /// result); Codex reports it.
    TurnStarted {
        turn_id: Option<String>,
    },
    /// `delta: true` is a streamed fragment; `false` is the complete message. A complete
    /// message with the same `item_id` as earlier deltas replaces them; consumers must not
    /// print both.
    AssistantText {
        item_id: Option<String>,
        text: String,
        delta: bool,
    },
    Reasoning {
        item_id: Option<String>,
        text: String,
        delta: bool,
    },
    ToolCall {
        call_id: String,
        name: String,
        /// One-line human summary (command, path, title).
        summary: String,
        input: Value,
    },
    ToolResult {
        call_id: String,
        status: ToolStatus,
        output: Option<String>,
    },
    PermissionRequest(PermissionRequest),
    /// A pending request ended without the caller: the agent withdrew it, or the turn ended.
    /// Its `request_id` is no longer valid for `respond_permission`.
    PermissionResolved {
        request_id: String,
    },
    TurnCompleted {
        turn_id: Option<String>,
        #[serde(flatten)]
        outcome: TurnOutcome,
        usage: Option<Usage>,
    },
    Error {
        message: String,
        /// The session cannot continue.
        fatal: bool,
    },
    /// A provider warning meant for the user (Codex `warning` / `configWarning` /
    /// `deprecationNotice`). Not an error and not a turn end.
    Notice {
        message: String,
    },
    /// The provider named or renamed the session (ACP `session_info_update`, Codex
    /// `thread/name/updated`).
    SessionInfo {
        title: Option<String>,
    },
    /// A well-formed message whose type this codec does not map. `raw_type` is the provider's
    /// type/method string, so the probe can count what it has not learned yet. Messages known
    /// from live recordings to carry nothing for the caller (MCP startup status, rate-limit and
    /// account updates, context-size meters, command lists) are skipped instead.
    Unknown {
        raw_type: String,
    },
}

/// Result of decoding one stdout line.
#[derive(Debug, Default, PartialEq)]
pub struct Decoded {
    pub events: Vec<Event>,
    /// Lines the transport must write to the agent's stdin now (JSON-RPC replies, the next
    /// handshake step). Each is one JSON value without a trailing newline.
    pub replies: Vec<String>,
}

impl Decoded {
    pub fn event(event: Event) -> Self {
        Self {
            events: vec![event],
            replies: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    /// The handshake has not finished.
    NotReady,
    /// A turn is running (for `prompt`), or the running turn's id is not known yet (for
    /// `steer` / `interrupt` on Codex before the `turn/start` response).
    Busy,
    /// `respond_permission` got a key that is not pending, or an option id the request did not
    /// offer.
    UnknownRequest(String),
    InvalidAnswer(String),
    /// The protocol has no such operation.
    Unsupported(&'static str),
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodecError::NotReady => write!(f, "agent session is not ready"),
            CodecError::Busy => write!(f, "a turn is running"),
            CodecError::UnknownRequest(id) => write!(f, "no pending permission request {id}"),
            CodecError::InvalidAnswer(message) => f.write_str(message),
            CodecError::Unsupported(what) => write!(f, "not supported by this protocol: {what}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// A provider adapter. Pure: no IO, no clocks, no threads. Every returned `String` is exactly
/// one JSON value to be written as one line.
///
/// Rules every codec follows:
/// - `TurnCompleted` comes only from the provider's own end-of-turn message, an error response
///   to the codec's own turn request (`Failed`), or [`Codec::on_eof`]. Never from silence.
/// - Never auto-approve. Permission requests become [`Event::PermissionRequest`]; only
///   [`Codec::respond_permission`] answers them. When a turn ends, every still-pending request
///   gets [`Event::PermissionResolved`] before `TurnCompleted`.
/// - The codec owns its outgoing request-id counter and remembers what each id was for.
///   An error response to a handshake request is `Error { fatal: true }`.
/// - Inbound JSON-RPC ids are echoed back verbatim (string or integer). Every server-to-client
///   request is answered; unsupported ones get JSON-RPC error `-32601`, never silence.
/// - Events for other threads or sub-agents (Codex child threads, Claude `parent_tool_use_id`)
///   must not end or start this session's turn. Map them to `Unknown` or skip them.
/// - Malformed or non-JSON lines become `Error { fatal: false }`. Never panic on input.
pub trait Codec {
    fn provider(&self) -> Provider;
    fn capabilities(&self) -> Capabilities;
    /// Arguments after the program name that start the agent in protocol mode.
    fn launch_args(&self, opts: &LaunchOptions) -> Vec<String>;
    /// Lines to write right after spawn. Later handshake steps come back as
    /// [`Decoded::replies`] once the agent answers.
    fn start(&mut self, opts: &LaunchOptions) -> Vec<String>;
    /// Decode one stdout line (without its newline).
    fn decode(&mut self, line: &str) -> Decoded;
    /// The agent's stdout closed. Emit a fatal `Error`, clear pending requests
    /// (`PermissionResolved`), and end a running turn as `Failed`.
    fn on_eof(&mut self) -> Vec<Event>;
    /// True once the handshake is answered and a prompt may be sent. The session id may still
    /// be unknown (see [`Event::SessionStarted`]).
    fn ready(&self) -> bool;
    /// True while a turn this codec started has not reported completion.
    fn turn_running(&self) -> bool;
    /// Lines that start one user turn. `NotReady` before the handshake, `Busy` while a turn
    /// is running.
    fn prompt(&mut self, text: &str) -> Result<Vec<String>, CodecError>;
    /// Add input to the running turn. `Unsupported("steer_mid_turn")` only when the protocol
    /// has no steering at all; `NotReady` when no turn is running; `Busy` when the turn id is
    /// not known yet.
    fn steer(&mut self, text: &str) -> Result<Vec<String>, CodecError>;
    fn respond_permission(
        &mut self,
        request_id: &str,
        decision: &Decision,
    ) -> Result<Vec<String>, CodecError>;
    /// Lines that interrupt the running turn, including `cancelled` answers to pending
    /// permission requests where the protocol needs them. Empty when no turn is running.
    fn interrupt(&mut self) -> Result<Vec<String>, CodecError>;
}

/// Keep up to `max` scalar values from the first display line, plus an ellipsis if shortened.
pub fn one_line(text: &str, max: usize) -> String {
    let text = text.trim();
    let line = text
        .split(['\r', '\n'])
        .next()
        .unwrap_or_default()
        .trim_end();
    let prefix = crate::grapheme::display_prefix(line, max);
    let mut out = prefix.to_owned();
    if prefix.len() < text.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_trims_and_marks_cuts() {
        assert_eq!(one_line("ls -la", 80), "ls -la");
        assert_eq!(one_line("\n  cargo test\nmore", 80), "cargo test…");
        assert_eq!(one_line("first\rsecond", 80), "first…");
        assert_eq!(one_line("abcdef", 3), "abc…");
        assert_eq!(one_line("", 3), "");
    }

    #[test]
    fn one_line_keeps_whole_clusters_at_every_cut() {
        for cluster in [
            "e\u{301}",
            "ש\u{05b8}",
            "का",
            "👩‍👩‍👧‍👦",
            "🇹🇼",
            "1\u{fe0f}\u{20e3}",
            "👍🏽",
            "漢\u{e0100}",
        ] {
            let text = format!("a{cluster}z");
            let end = 1 + cluster.chars().count();
            for max in 1..end {
                assert_eq!(one_line(&text, max), "a…", "{cluster:?} at {max}");
            }
            assert_eq!(one_line(&text, end), format!("a{cluster}…"));
            assert_eq!(one_line(&text, end + 1), text);
        }
        assert_eq!(one_line("🇹🇼🇯🇵x", 3), "🇹🇼…");
        assert_eq!(one_line("x", 0), "…");
    }

    #[test]
    fn events_serialize_with_kind_tag() {
        let e = Event::TurnCompleted {
            turn_id: Some("t1".into()),
            outcome: TurnOutcome::Stopped {
                reason: "max_tokens".into(),
            },
            usage: None,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "turn_completed");
        assert_eq!(v["outcome"], "stopped");
        assert_eq!(v["reason"], "max_tokens");
        let d = serde_json::to_value(Decision::Select {
            option_id: "allow_once".into(),
        })
        .unwrap();
        assert_eq!(d["decision"], "select");
    }
}
