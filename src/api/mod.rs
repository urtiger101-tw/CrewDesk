//! herdr-style automation API: typed requests sent by the CLI, handled by the server.
//!
//! Contract owned by the coordinator. Submodules:
//! - `cli`   argv -> `Request` (pure, no I/O)
//! - `pane`  pane/session/snapshot handlers and terminal I/O helpers
//! - `agent` agent state model, reports, waits and prompts
use crate::server::{Shared, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub mod agent;
pub mod cli;
pub mod dry_run;
pub mod pane;

/// Agent/pane status. `Done` = idle but not yet seen by a viewer.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Idle,
    Working,
    Blocked,
    Done,
    Unknown,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Working => "working",
            Status::Blocked => "blocked",
            Status::Done => "done",
            Status::Unknown => "unknown",
        }
    }
    pub fn parse(s: &str) -> Option<Status> {
        Some(match s {
            "idle" => Status::Idle,
            "working" => Status::Working,
            "blocked" => Status::Blocked,
            "done" => Status::Done,
            "unknown" => Status::Unknown,
            _ => return None,
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ReadSource {
    /// the visible screen
    Visible,
    /// the last N rows (default 80) including scrollback
    Recent,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ZoomMode {
    Toggle,
    On,
    Off,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Pattern {
    /// literal substring on one line
    Match(String),
    /// Rust regex, matched one line at a time
    Regex(String),
}

/// Agent target: pane id or unique live agent name.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Pane(usize),
    Name(String),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct WaitSpec {
    /// empty = default set (idle, done, blocked)
    pub until: Vec<Status>,
    /// None = wait indefinitely
    pub timeout_ms: Option<u64>,
}

/// Every API request. Pane ids are the numeric part of `p<N>`.
/// `None` pane targets mean "the focused pane of the most recently used session".
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Request {
    ProfileList,
    AccountList,
    Workspace(crate::workspace::Request),
    Worktree(crate::worktree::Request),
    Events(crate::events::Request),
    Inbox(crate::inbox::Request),
    Collab(crate::collab::Request),
    Metadata(Box<crate::metadata::Request>),
    Subagent(crate::subagent::Request),
    AgentSession(crate::agent_session::Request),
    ClaudeCompact(crate::claude_compact::Request),
    ImagePreview {
        pane: usize,
        key: String,
        png: Vec<u8>,
        #[serde(alias = "width")]
        w: u32,
        #[serde(alias = "height")]
        h: u32,
        sha256: String,
    },
    ApiSnapshot,
    /// Internal federation view: resource IDs and daemon identity share one lock.
    FederationSnapshot,
    SessionList,
    ServerDoctor,
    ServerStop,
    /// Stop only the daemon lifetime observed by the desktop before confirmation.
    ServerStopForRestart {
        expected_epoch: String,
    },
    PaneList {
        session: Option<String>,
    },
    PaneGet {
        pane: usize,
    },
    PaneResume {
        pane: usize,
    },
    PaneCurrent {
        pane: Option<usize>,
    },
    PaneSplit {
        pane: Option<usize>,
        direction: Direction,
        ratio: Option<f32>,
        cwd: Option<String>,
        focus: bool,
        #[serde(default)]
        command: Option<String>,
        #[serde(default)]
        profile: Option<String>,
        /// Explicit account; omitted inherits the source pane's account.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account: Option<String>,
        /// Start the new pane without the source pane's account.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_account: bool,
    },
    PaneFocus {
        pane: usize,
    },
    PaneSwap {
        pane: usize,
        target: usize,
    },
    PaneFocusDirection {
        pane: Option<usize>,
        direction: Direction,
    },
    PaneZoom {
        pane: Option<usize>,
        mode: ZoomMode,
    },
    PaneLayout {
        layout: crate::layout::Preset,
        pane: Option<usize>,
        window: Option<usize>,
        session: Option<String>,
    },
    PaneAutoFocus {
        pane: usize,
        enabled: bool,
    },
    PaneRename {
        pane: usize,
        label: Option<String>,
    },
    PaneClose {
        pane: usize,
    },
    PaneRead {
        pane: usize,
        source: ReadSource,
        lines: Option<usize>,
    },
    PaneSendText {
        pane: usize,
        text: String,
    },
    PaneSendKeys {
        pane: usize,
        keys: Vec<String>,
    },
    PaneRun {
        pane: usize,
        command: String,
    },
    PaneSubmit {
        pane: usize,
        text: String,
        settle_ms: Option<u64>,
    },
    PaneWaitOutput {
        pane: usize,
        pattern: Pattern,
        source: ReadSource,
        lines: Option<usize>,
        timeout_ms: Option<u64>,
    },
    PaneReportAgent {
        pane: usize,
        source: String,
        agent: String,
        state: Status,
        message: Option<String>,
        seq: Option<u64>,
        resume: Vec<String>,
    },
    /// Listening TCP ports of the processes in each pane; `None` = every pane.
    PanePorts {
        pane: Option<usize>,
    },
    PaneReleaseAgent {
        pane: usize,
        source: String,
        agent: String,
        seq: Option<u64>,
    },
    /// One event of CrewDesk's injected Claude hooks, sent by `integration subagent-hook`.
    PaneClaudeHook {
        pane: usize,
        event: crate::integrations::claude_status::HookEvent,
    },
    AgentList,
    AgentGet {
        target: Target,
    },
    AgentRead {
        target: Target,
        source: ReadSource,
        lines: Option<usize>,
    },
    AgentSendKeys {
        target: Target,
        keys: Vec<String>,
    },
    AgentPrompt {
        target: Target,
        text: String,
        wait: Option<WaitSpec>,
    },
    AgentWait {
        target: Target,
        wait: WaitSpec,
    },
    AgentRename {
        target: Target,
        name: Option<String>,
    },
    AgentFocus {
        target: Target,
    },
    Guard(crate::guard::Request),
    /// Plan a destructive request without performing it (`--dry-run` on pane, tab and
    /// workspace close, worktree remove and server stop); see `dry_run`. A variant, never a
    /// field: `Request` does not deny unknown fields, so a daemon that predates dry runs would
    /// drop a `dry_run: true` field and execute the request. It rejects this unknown variant
    /// instead (`dry_run::tests::older_daemons_reject_the_variant_instead_of_executing`).
    /// Keep it the last variant.
    DryRun(Box<Request>),
}

/// Reported agent state stored on a pane (`Pane::agent`).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentInfo {
    /// Occupant identity, changed when an agent is released or replaced.
    pub instance: u64,
    /// reporter id (`--source`)
    pub source: String,
    /// agent kind label (`--agent`, e.g. "claude")
    pub agent: String,
    /// last reported state (idle|working|blocked|unknown)
    pub state: Status,
    pub message: Option<String>,
    pub seq: Option<u64>,
    /// unique live agent name (`agent rename`)
    pub name: Option<String>,
    /// command to resume this agent after a server restart (`-- CMD...`)
    pub resume: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ApiError {
    /// stable machine code: pane_not_found, agent_not_found, invalid_argument, timeout,
    /// agent_blocked, agent_prompt_stalled, spawn_failed, not_implemented, internal
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        ApiError {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn pane_not_found(id: usize) -> Self {
        Self::new(
            "pane_not_found",
            format!("pane not found: {}", pane_id_str(id)),
        )
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_argument", message)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

/// Successful reply: JSON is printed as `{"result": ...}`; Text is printed verbatim.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Reply {
    Json(Value),
    Text(String),
}

pub type ApiResult = Result<Reply, ApiError>;

/// Poll period for every wait; the server lock is never held while sleeping.
pub const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// `AgentInfo::source` of agents rebuilt from the state file after a server restart.
pub const RESTORE_SOURCE: &str = "restore";

/// Max chars for labels, agent labels, messages and other display text.
pub const LABEL_MAX: usize = 80;

/// Lock the server state; a poisoned lock is recovered so socket input never panics a handler.
pub fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// Trim, drop control characters and cap at `max` chars. Empty result -> None.
pub fn clean_text(s: &str, max: usize) -> Option<String> {
    let t: String = s
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect();
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// Valid live agent name: `[a-z][a-z0-9_-]{0,31}` and not shaped like a pane id (`p12`),
/// so a name can never shadow a pane target.
pub fn is_agent_name(s: &str) -> bool {
    let mut cs = s.chars();
    let first_ok = cs.next().is_some_and(|c| c.is_ascii_lowercase());
    first_ok
        && s.len() <= 32
        && cs.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        && parse_pane_id(s).is_none()
}

/// `p12` -> 12. Also accepts tmux-style `%12`. Rejects 0, leading zeros, signs and junk.
pub fn parse_pane_id(s: &str) -> Option<usize> {
    let digits = s.strip_prefix('p').or_else(|| s.strip_prefix('%'))?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

pub fn pane_id_str(id: usize) -> String {
    format!("p{id}")
}

/// Readable cwd only; never use this representation for process or filesystem operations.
pub(crate) fn display_cwd(path: &str) -> std::borrow::Cow<'_, str> {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return std::borrow::Cow::Owned(format!(r"\\{unc}"));
    }
    if let Some(drive) = path.strip_prefix(r"\\?\")
        && drive.as_bytes().get(1) == Some(&b':')
    {
        return std::borrow::Cow::Borrowed(drive);
    }
    std::borrow::Cow::Borrowed(path)
}

/// Canonical JSON for one pane. Shared by `pane list/get`, `agent list/get` and snapshots.
/// Fields: pane_id, session, window, window_name, focused, zoomed, label, cwd, cols, rows,
/// status, agent (null or {source, agent, state, message, name}).
pub fn pane_json(st: &State, pid: usize) -> Option<Value> {
    let p = st.panes.get(&pid)?;
    let (si, wi) = st.locate(pid)?;
    let s = &st.sessions[si];
    let w = &s.windows[wi];
    let agent = p.agent.as_ref().map(|a| {
        json!({
            "instance": a.instance,
            "source": a.source,
            "agent": a.agent,
            "state": a.state.as_str(),
            "message": a.message,
            "name": a.name,
            "resume": a.resume,
        })
    });
    let mut display = crate::metadata::display::pane(st, pid, crate::i18n::Lang::En);
    if let Some((label, "program-status")) = p.effective_agent_kind()
        && let Some(display) = &mut display
    {
        display.presentation = st.metadata.presentation(
            crate::metadata::Key::Pane(pid),
            std::time::Instant::now(),
            Some(label),
            None,
        );
        display.agent = display
            .presentation
            .display_agent
            .clone()
            .or_else(|| Some(label.to_owned()));
        display.kind_source = "program-status";
    }
    let mut pane = json!({
        "pane_id": pane_id_str(pid),
        "root_process_id": p.child.process_id(),
        "workspace_id": crate::workspace::workspace_id_str(s.id),
        "tab_id": crate::workspace::tab_id_str(w.id),
        "session": s.name,
        "window": wi,
        "window_name": w.name,
        "focused": s.active == wi && w.active == pid,
        "zoomed": w.zoomed && w.active == pid,
        "label": p.label,
        "account": p.account,
        "cwd": p.cwd.as_deref().map(display_cwd),
        "auto_focus": !p.auto_focus_disabled,
        "plugin_path_dirs": p.plugin_path_dirs,
        "plugin_path_diagnostics": p.plugin_path_diagnostics,
        "cols": p.rect.w,
        "rows": p.rect.h,
        "status": agent::status(p, &st.cfg).as_str(),
        "agent": agent,
        "restore_state": crate::persist::restore_state(p),
        "detected_agent": p.detected_agent,
        "attention_hint": p.active_prompt_hint(&st.cfg).map(|rule| json!({
            "source": "prompt-heuristic",
            "rule": rule,
        })),
        "shell": p.parser.callbacks().shell,
        "held": st.guard.held_json(pid),
        "host_lost": p.host_lost.as_ref().map(|l| json!({
            "processes": crate::server::host::processes_json(&l.survivors),
        })),
        "process_detection": {"enabled": st.cfg.agent_detection, "backend": crate::agent_detection::backend(), "kind_only": true},
        "display": display,
        "tokens": st.metadata.values(crate::metadata::Key::Pane(pid), std::time::Instant::now()),
    });
    if let Some(program) = p.program_status() {
        pane["program_status"] = json!(program);
    }
    Some(pane)
}

/// Server entry point for every API request. Long waits must not hold the lock. The hub itself
/// calls [`handle_for`]; this is for callers with no connection to watch.
#[cfg_attr(not(test), allow(dead_code))]
pub fn handle(shared: &Shared, req: Request) -> ApiResult {
    handle_for(shared, req, &|| false)
}

/// Stop a wait whose caller disconnected: nobody is left to read its reply.
pub(crate) fn still_connected(gone: &dyn Fn() -> bool) -> Result<(), ApiError> {
    if gone() {
        Err(ApiError::new(
            "client_disconnected",
            "the caller closed the connection",
        ))
    } else {
        Ok(())
    }
}

/// [`handle`] for a connected caller: waits end once `gone` reports that it left.
pub(crate) fn handle_for(shared: &Shared, req: Request, gone: &dyn Fn() -> bool) -> ApiResult {
    crate::guard::admit(shared, &req)?;
    match req {
        Request::ProfileList => crate::profile::summaries(&lock(shared)).map(Reply::Json),
        Request::AccountList => crate::account::summaries().map(Reply::Json),
        Request::Workspace(req) => crate::workspace::handle(shared, req),
        Request::Worktree(req) => crate::worktree::handle(shared, req),
        Request::Events(req) => crate::events::handle(shared, req),
        Request::Inbox(req) => crate::inbox::handle(shared, req),
        Request::Collab(req) => crate::collab::handle(shared, req),
        Request::Metadata(req) => crate::metadata::handle(shared, *req),
        Request::Subagent(req) => crate::subagent::handle(shared, req),
        Request::AgentSession(req) => crate::agent_session::handle(shared, req),
        Request::ClaudeCompact(req) => crate::claude_compact::handle(shared, req),
        Request::ImagePreview {
            pane,
            key,
            png,
            w,
            h,
            sha256,
        } => crate::image_preview::handle(shared, pane, key, png, w, h, sha256),
        Request::ServerDoctor => Ok(Reply::Json(lock(shared).diagnostics.clone())),
        Request::FederationSnapshot => {
            let st = lock(shared);
            let workspaces: Vec<_> = (0..st.sessions.len())
                .map(|si| crate::workspace::workspace_json(&st, si))
                .collect();
            let agents = agent::agent_list(&st);
            Ok(Reply::Json(json!({
                "epoch": st.events.epoch(), "workspaces": workspaces,
                "agents": agents["agents"], "version": env!("CARGO_PKG_VERSION"),
                "restart_stop_guard": true,
            })))
        }
        Request::ServerStop => prepare_server_stop(&lock(shared), None, crate::persist::save_now),
        Request::ServerStopForRestart { expected_epoch } => prepare_server_stop(
            &lock(shared),
            Some(&expected_epoch),
            crate::persist::save_now,
        ),
        Request::PaneReportAgent { .. }
        | Request::PaneReleaseAgent { .. }
        | Request::PaneClaudeHook { .. }
        | Request::AgentList
        | Request::AgentGet { .. }
        | Request::AgentRead { .. }
        | Request::AgentSendKeys { .. }
        | Request::AgentPrompt { .. }
        | Request::AgentWait { .. }
        | Request::AgentRename { .. }
        | Request::AgentFocus { .. } => agent::handle_for(shared, req, gone),
        Request::Guard(req) => crate::guard::handle(shared, req),
        Request::DryRun(inner) => dry_run::plan(shared, *inner),
        other => pane::handle_for(shared, other, gone),
    }
}

/// Validate and save while the caller holds the state lock through the stop transition.
pub(crate) fn prepare_server_stop(
    st: &State,
    expected_epoch: Option<&str>,
    save: impl FnOnce(&State) -> Result<(), String>,
) -> ApiResult {
    if expected_epoch.is_some_and(|epoch| epoch != st.events.epoch()) {
        return Err(ApiError::new(
            "stale_epoch",
            "the Hub changed since restart was confirmed",
        ));
    }
    if st.cfg.persist {
        save(st).map_err(|error| ApiError::new("snapshot_save_failed", error))?;
    }
    Ok(Reply::Json(json!({ "stopped": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_stop_rejects_stale_epoch_before_saving() {
        let mut st = crate::server::test_state();
        st.cfg.persist = true;
        let result = prepare_server_stop(&st, Some("stale"), |_| panic!("must not save"));
        assert_eq!(result.unwrap_err().code, "stale_epoch");
    }

    #[test]
    fn restart_stop_reports_snapshot_failure_and_skips_save_when_disabled() {
        let mut st = crate::server::test_state();
        st.cfg.persist = true;
        let epoch = st.events.epoch().to_owned();
        let result = prepare_server_stop(&st, Some(&epoch), |_| Err("disk failure".into()));
        let error = result.unwrap_err();
        assert_eq!(error.code, "snapshot_save_failed");
        assert_eq!(error.message, "disk failure");
        st.cfg.persist = false;
        assert_eq!(
            prepare_server_stop(&st, Some(&epoch), |_| panic!("must not save")),
            Ok(Reply::Json(json!({ "stopped": true })))
        );
    }

    #[test]
    fn cwd_display_handles_windows_drive_and_unc_without_changing_other_paths() {
        for (raw, expected) in [
            (r"\\?\D:\Crew", r"D:\Crew"),
            (r"\\?\UNC\server\share\中文", r"\\server\share\中文"),
            (r"D:\Crew", r"D:\Crew"),
            (r"\\server\share", r"\\server\share"),
            ("/home/worker/project", "/home/worker/project"),
            (r"\\?\Volume{test}\folder", r"\\?\Volume{test}\folder"),
        ] {
            assert_eq!(display_cwd(raw), expected);
        }
    }

    #[test]
    fn federation_snapshot_carries_daemon_epoch_with_its_workspace_rows() {
        let mut state = crate::server::test_state();
        state.sessions.push(crate::server::Session {
            id: 1,
            name: "first".into(),
            windows: vec![],
            active: 0,
            cols: 80,
            rows: 24,
            sidebar: false,
            cwd: None,
            env: Default::default(),
            last_used: std::time::Instant::now(),
        });
        let epoch = state.events.epoch().to_owned();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let Reply::Json(first) = handle(&shared, Request::FederationSnapshot).unwrap() else {
            panic!("expected a JSON snapshot");
        };
        assert_eq!(first["epoch"], epoch);
        assert_eq!(first["restart_stop_guard"], true);
        assert_eq!(first["workspaces"][0]["workspace_id"], "w1");
        assert_eq!(first["workspaces"][0]["name"], "first");
        assert_eq!(first["agents"], json!([]));
        {
            let mut st = lock(&shared);
            st.events = crate::events::Journal::default();
            st.sessions[0].name = "replacement".into();
        }
        let Reply::Json(second) = handle(&shared, Request::FederationSnapshot).unwrap() else {
            panic!("expected a JSON snapshot");
        };
        assert_ne!(second["epoch"], first["epoch"]);
        assert_eq!(second["epoch"], lock(&shared).events.epoch());
        assert_eq!(second["workspaces"][0]["workspace_id"], "w1");
        assert_eq!(second["workspaces"][0]["name"], "replacement");
        assert_eq!(first["workspaces"][0]["name"], "first");
    }

    #[test]
    fn pane_ids() {
        assert_eq!(parse_pane_id("p42"), Some(42));
        assert_eq!(parse_pane_id("%7"), Some(7));
        for bad in ["42", "p0", "p01", "p", "p+1", "p1.2", "w1:p1", "p１"] {
            assert_eq!(parse_pane_id(bad), None, "{bad}");
        }
        assert_eq!(pane_id_str(3), "p3");
    }
    #[test]
    fn agent_names() {
        for ok in ["a", "reviewer", "claude-2", "x_y", "pa", "p1x"] {
            assert!(is_agent_name(ok), "{ok}");
        }
        for bad in ["", "P1", "1a", "p1", "p42", "a b", "a.b", &"a".repeat(33)] {
            assert!(!is_agent_name(bad), "{bad}");
        }
    }
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// A valid pane ID cannot also be registered as a live agent name
        /// (511ca59, fd85db6).
        #[test]
        fn prop_api_agent_names_cannot_shadow_pane_ids(id in 1usize..usize::MAX) {
            let pane = format!("p{id}");
            prop_assert_eq!(parse_pane_id(&pane), Some(id));
            prop_assert!(!is_agent_name(&pane));
            let agent = format!("p{id}-worker");
            prop_assert!(is_agent_name(&agent));
        }

        /// A label is bounded in characters and stripped of terminal controls
        /// (511ca59, fd85db6).
        #[test]
        fn prop_api_labels_keep_printable_unicode_within_char_budget(
            text in "[\u{0000}-\u{001f}界a\u{007f}]{1,50}",
            cap in 0usize..30,
        ) {
            let visible: String = text.chars().filter(|c| !c.is_control()).take(cap).collect();
            let result = clean_text(&text, cap);
            prop_assert_eq!(result.as_deref(), (!visible.is_empty()).then_some(visible.as_str()));
        }
    }

    #[test]
    fn clean_text_strips_controls() {
        assert_eq!(clean_text("  a\u{1b}b\n ", 80).as_deref(), Some("ab"));
        assert_eq!(clean_text(" \t ", 80), None);
        assert_eq!(clean_text("中文字", 2).as_deref(), Some("中文"));
    }
}

#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod wait_tests;
