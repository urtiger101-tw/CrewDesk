//! Pane, session and snapshot handlers.
//!
//! Handlers lock `shared` themselves. Anything that waits (`PaneWaitOutput`, the Enter delay in
//! `submit`) releases the lock between polls, so the server keeps rendering and reading.
//! Submodules: `query` (snapshot, sessions, pane list), `layout` (split, focus, zoom, rename,
//! close), `keys` (key specs to bytes, send, submit), `read` (pane text and the wait matcher).
use super::{
    ApiError, ApiResult, POLL_INTERVAL, Pattern, ReadSource, Reply, Request, lock, pane_id_str,
    pane_json, still_connected,
};
use crate::server::{Shared, State};
use serde_json::json;
use std::time::{Duration, Instant};

mod keys;
mod layout;
mod query;
mod read;
mod resume;
pub(crate) mod submit;

// Kept public path for `super::pane::key_bytes`; no caller outside this module uses it yet.
#[allow(unused_imports)]
pub use keys::key_bytes;
pub use keys::{PendingInput, send_keys, submit, submit_human};
pub use read::read_text;
pub use resume::{resume, resume_pane};

use read::{Matcher, find_line};

/// Delay between pasting text and sending Enter in `submit` (`PaneRun`).
const RUN_ENTER_DELAY_MS: u64 = 30;
/// `PaneRun` into an agent TUI (Codex, Claude Code, ...): those apps detect fast keystroke
/// bursts as a paste and turn an Enter that arrives too soon into a newline, so the text sits
/// unsent in the prompt. Matches `agent prompt`'s delay.
const AGENT_RUN_ENTER_DELAY_MS: u64 = 150;

/// Enter delay for `pane run`: longer when the pane hosts a reported or detected agent.
fn run_enter_delay(shared: &Shared, pid: usize) -> u64 {
    let st = lock(shared);
    let is_agent = st
        .panes
        .get(&pid)
        .is_some_and(|p| p.agent.is_some() || p.detected_agent.is_some());
    if is_agent {
        AGENT_RUN_ENTER_DELAY_MS
    } else {
        RUN_ENTER_DELAY_MS
    }
}

/// [`handle_for`] for a caller that cannot disconnect.
#[cfg(test)]
pub fn handle(shared: &Shared, req: Request) -> ApiResult {
    handle_for(shared, req, &|| false)
}

pub(super) fn handle_for(shared: &Shared, req: Request, gone: &dyn Fn() -> bool) -> ApiResult {
    match req {
        Request::PaneResume { pane } => resume(shared, pane),
        Request::PanePorts { pane } => crate::ports::handle(shared, pane),
        Request::ApiSnapshot
        | Request::SessionList
        | Request::PaneList { .. }
        | Request::PaneGet { .. }
        | Request::PaneCurrent { .. } => query::query(shared, req),
        Request::PaneSplit { .. }
        | Request::PaneSwap { .. }
        | Request::PaneFocus { .. }
        | Request::PaneFocusDirection { .. }
        | Request::PaneZoom { .. }
        | Request::PaneLayout { .. }
        | Request::PaneAutoFocus { .. }
        | Request::PaneRename { .. }
        | Request::PaneClose { .. } => layout::layout_op(shared, req),
        Request::PaneRead { .. }
        | Request::PaneSendText { .. }
        | Request::PaneSendKeys { .. }
        | Request::PaneRun { .. }
        | Request::PaneSubmit { .. }
        | Request::PaneWaitOutput { .. } => io_op(shared, req, gone),
        other => Err(unexpected(&other)),
    }
}

fn unexpected(req: &Request) -> ApiError {
    ApiError::new(
        "internal",
        format!("pane handler got an unexpected request: {req:?}"),
    )
}

fn sent() -> Reply {
    Reply::Json(json!({"sent": true}))
}

fn ensure_pane(st: &State, pid: usize) -> Result<(), ApiError> {
    if st.panes.contains_key(&pid) {
        Ok(())
    } else {
        Err(ApiError::pane_not_found(pid))
    }
}

/// Resolve an optional request pane. `None` = focused pane of the most recently used session.
pub fn resolve_pane(st: &State, pane: Option<usize>) -> Result<usize, ApiError> {
    match pane {
        Some(pid) => ensure_pane(st, pid).map(|()| pid),
        None => {
            let si = st
                .target_session(None)
                .map_err(|_| ApiError::new("session_not_found", "no sessions"))?;
            Ok(st.active_pane(si))
        }
    }
}

fn pane_reply(st: &State, pid: usize) -> ApiResult {
    let pane = pane_json(st, pid).ok_or_else(|| ApiError::pane_not_found(pid))?;
    Ok(Reply::Json(json!({ "pane": pane })))
}

// ---------------------------------------------------------------------------
// terminal I/O: read, send text/keys, run, wait
// ---------------------------------------------------------------------------

fn io_op(shared: &Shared, req: Request, gone: &dyn Fn() -> bool) -> ApiResult {
    match req {
        Request::PaneRead {
            pane,
            source,
            lines,
        } => read_pane(shared, pane, source, lines),
        Request::PaneSendText { pane, text } => send_text(shared, pane, &text),
        Request::PaneSendKeys { pane, keys } => send_keys_op(shared, pane, &keys),
        Request::PaneRun { pane, command } => {
            let delay = run_enter_delay(shared, pane);
            submit(shared, pane, &command, delay)?;
            Ok(sent())
        }
        Request::PaneSubmit {
            pane,
            text,
            settle_ms,
        } => submit::submit_checked(shared, pane, &text, settle_ms),
        Request::PaneWaitOutput {
            pane,
            pattern,
            source,
            lines,
            timeout_ms,
        } => wait_output(shared, pane, &pattern, source, lines, timeout_ms, gone),
        other => Err(unexpected(&other)),
    }
}

fn read_pane(shared: &Shared, pane: usize, source: ReadSource, lines: Option<usize>) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_pane(&st, Some(pane))?;
    read_text(&mut st, pid, source, lines).map(Reply::Text)
}

/// Type raw text (any bytes, including `\r`) into a pane.
///
/// `api::handle` admitted this request before the handler ran, but admission takes and releases
/// the lock on its own: a hold or pause-all that lands in between must still stop this write, so
/// the guard is re-checked here, under the same lock as the write.
fn send_text(shared: &Shared, pane: usize, text: &str) -> ApiResult {
    let pending = {
        let mut st = lock(shared);
        let pid = resolve_pane(&st, Some(pane))?;
        st.guard.refuse(pid)?;
        let pending = PendingInput::write(&mut st, pid, text.as_bytes())?;
        st.mark_dirty();
        pending
    };
    pending.confirm()?;
    Ok(sent())
}

fn send_keys_op(shared: &Shared, pane: usize, keys: &[String]) -> ApiResult {
    let pending = {
        let mut st = lock(shared);
        let pid = resolve_pane(&st, Some(pane))?;
        let pending = send_keys(&mut st, pid, keys)?;
        st.mark_dirty();
        pending
    };
    pending.confirm()?;
    Ok(sent())
}

/// Poll the pane's logical lines every `POLL_INTERVAL` until one matches or the deadline passes.
/// `timeout_ms: None` (or a timeout too large to represent) waits indefinitely.
fn wait_output(
    shared: &Shared,
    pane: usize,
    pattern: &Pattern,
    source: ReadSource,
    lines: Option<usize>,
    timeout_ms: Option<u64>,
    gone: &dyn Fn() -> bool,
) -> ApiResult {
    let matcher = Matcher::new(pattern)?;
    let deadline = timeout_ms.and_then(|ms| Instant::now().checked_add(Duration::from_millis(ms)));
    loop {
        still_connected(gone)?;
        if let Some(line) = find_line(shared, pane, &matcher, source, lines)? {
            return Ok(Reply::Json(json!({"matched": true, "line": line})));
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(ApiError::new(
                "timeout",
                format!("timed out waiting for output in {}", pane_id_str(pane)),
            ));
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}
