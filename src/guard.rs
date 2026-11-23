//! Input guard: per-pane human takeover holds, global kill-switch pause, and sensitive-command
//! blocking for API input.
//!
//! Authorization note: `Release` and `ResumeAll` refuse callers whose `CREWDESK_PANE_ID`
//! (`caller`) is set, so only a human outside an agent pane hands control back. This is a
//! responsibility check rather than cryptographic authentication; a local process outside a pane
//! (or one that unsets `CREWDESK_PANE_ID`) is treated as human.
//!
//! Submodules: `rules` (command tokeniser and sensitive-command rules), `cli` (argv parser and
//! human output formatting), `tests`.
pub(crate) mod cli;
pub(crate) mod rules;
#[cfg(test)]
mod tests;

use crate::api::{ApiError, ApiResult, Reply, Request as ApiRequest, lock, pane_id_str};
use crate::server::{Shared, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) use cli::HELP;

/// Max chars stored for a hold/pause reason.
const REASON_MAX: usize = 160;

/// Policy for sensitive-command rules on API shell input (`guard-commands = block|off`).
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CommandPolicy {
    #[default]
    Block,
    Off,
}

impl CommandPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Off => "off",
        }
    }
}

/// Wire requests under `Request::Guard(...)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Hold {
        pane: usize,
        reason: Option<String>,
        caller: Option<usize>,
    },
    Release {
        pane: usize,
        caller: Option<usize>,
    },
    PauseAll {
        reason: Option<String>,
        caller: Option<usize>,
    },
    ResumeAll {
        caller: Option<usize>,
    },
    Status,
    Check {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub reason: Option<String>,
    pub since_ms: u64,
}

/// Per-server in-memory guard state. Never stored in a static; holds drop when panes close.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GuardState {
    pub paused_all: Option<Hold>,
    pub held: BTreeMap<usize, Hold>,
}

impl GuardState {
    pub fn pane_removed(&mut self, pane: usize) {
        self.held.remove(&pane);
    }

    pub fn is_blocked(&self, pane: usize) -> bool {
        self.paused_all.is_some() || self.held.contains_key(&pane)
    }

    /// Write-time guard check for callers that already hold the `State` lock.
    ///
    /// Admission at the top of `api::handle` cannot protect a write that happens later: a hold
    /// or pause may arrive between the admitted paste and the delayed Enter. Every code path
    /// that writes API input calls this under the same lock that performs the write. Never call
    /// the locking [`admit`] from here (or from anything holding the lock).
    pub fn refuse(&self, pane: usize) -> Result<(), ApiError> {
        if let Some(pause) = &self.paused_all {
            return Err(paused_error(pause));
        }
        if let Some(hold) = self.held.get(&pane) {
            return Err(held_error(pane, hold));
        }
        Ok(())
    }

    /// [`GuardState::refuse`] for input whose pane is optional (a hub-owned protocol agent
    /// session): pause-all always applies, a hold only when there is a pane.
    pub fn refuse_for(&self, pane: Option<usize>) -> Result<(), ApiError> {
        match (pane, &self.paused_all) {
            (Some(pane), _) => self.refuse(pane),
            (None, Some(pause)) => Err(paused_error(pause)),
            (None, None) => Ok(()),
        }
    }

    /// [`GuardState::refuse`] as a plain `code: message` string for the legacy CLI command
    /// path (`exec_global`), which reports errors as untyped text. The message keeps the
    /// stable `guard_paused` / `pane_held` code so scripts can still read it.
    pub fn refuse_text(&self, pane: usize) -> Result<(), String> {
        self.refuse(pane)
            .map_err(|error| format!("{}: {}", error.code, error.message))
    }

    pub fn held_json(&self, pane: usize) -> Value {
        match self.held.get(&pane) {
            Some(hold) => json!({
                "reason": hold.reason,
                "since_ms": hold.since_ms,
            }),
            None => Value::Null,
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn clean_reason(reason: Option<&str>) -> Option<String> {
    reason.and_then(|r| crate::api::clean_text(r, REASON_MAX))
}

fn paused_error(hold: &Hold) -> ApiError {
    let msg = match &hold.reason {
        Some(reason) => format!("all API input is paused: {reason}"),
        None => "all API input is paused".into(),
    };
    ApiError::new("guard_paused", msg)
}

fn held_error(pane: usize, hold: &Hold) -> ApiError {
    let id = pane_id_str(pane);
    let msg = match &hold.reason {
        Some(reason) => format!("{id} is held by human: {reason}"),
        None => format!("{id} is held by human"),
    };
    ApiError::new("pane_held", msg)
}

fn blocked_error(pane: usize, rule: &str) -> ApiError {
    ApiError::new(
        "command_blocked",
        format!(
            "sensitive command blocked on {} by rule '{rule}'",
            pane_id_str(pane)
        ),
    )
}

/// Check whether `st` currently admits an API input request to `pane` (and optional command text).
/// Returns `Ok(())` when allowed, or a guard error (`guard_paused`, `pane_held`, `command_blocked`).
fn admit_state(st: &mut State, req: &ApiRequest) -> Result<(), ApiError> {
    enum InputTarget<'a> {
        Pane {
            pane: usize,
            check_always: bool,
            shell_text: Option<&'a str>,
        },
        Agent(&'a crate::api::Target),
    }

    let target = match req {
        ApiRequest::PaneSendText { pane, text } => InputTarget::Pane {
            pane: *pane,
            check_always: false,
            shell_text: Some(text.as_str()),
        },
        ApiRequest::PaneSendKeys { pane, .. } => InputTarget::Pane {
            pane: *pane,
            check_always: false,
            shell_text: None,
        },
        ApiRequest::PaneRun { pane, command } => InputTarget::Pane {
            pane: *pane,
            check_always: true,
            shell_text: Some(command.as_str()),
        },
        ApiRequest::PaneSubmit { pane, text, .. } => InputTarget::Pane {
            pane: *pane,
            check_always: false,
            shell_text: Some(text.as_str()),
        },
        // A resume request types the saved argv and its Enter into the pane, so it is pane
        // input like any other write; `resume_pane` re-checks under the write lock.
        ApiRequest::PaneResume { pane } => InputTarget::Pane {
            pane: *pane,
            check_always: false,
            shell_text: None,
        },
        ApiRequest::AgentSendKeys { target, .. } | ApiRequest::AgentPrompt { target, .. } => {
            InputTarget::Agent(target)
        }
        // Read-only, management, Guard, and DryRun requests never write input to a pane.
        _ => return Ok(()),
    };

    if let Some(pause) = &st.guard.paused_all {
        return Err(paused_error(pause));
    }

    let (pid, check_always, shell_text) = match target {
        InputTarget::Pane {
            pane,
            check_always,
            shell_text,
        } => {
            if !st.panes.contains_key(&pane) {
                return Ok(());
            }
            (pane, check_always, shell_text)
        }
        InputTarget::Agent(target) => {
            let Ok(pid) = crate::api::agent::resolve_target(st, target) else {
                return Ok(());
            };
            // Agent prompts and agent keys are never rule-checked.
            (pid, false, None)
        }
    };

    if let Some(hold) = st.guard.held.get(&pid) {
        return Err(held_error(pid, hold));
    }

    if st.cfg.guard_commands == CommandPolicy::Block
        && let Some(text) = shell_text
    {
        let should_check = check_always
            || st
                .panes
                .get(&pid)
                .is_some_and(|p| p.agent.is_none() && p.detected_agent.is_none());
        if should_check && let Some(rule) = rules::check(text) {
            st.events.record(
                "guard.blocked",
                Some(pid),
                json!({
                    "pane": pane_id_str(pid),
                    "rule": rule,
                }),
            );
            return Err(blocked_error(pid, rule));
        }
    }

    Ok(())
}

/// Top-of-`api::handle` admission gate for all API pane/agent input requests.
pub fn admit(shared: &Shared, req: &ApiRequest) -> Result<(), ApiError> {
    if !matches!(
        req,
        ApiRequest::PaneSendText { .. }
            | ApiRequest::PaneSendKeys { .. }
            | ApiRequest::PaneRun { .. }
            | ApiRequest::PaneSubmit { .. }
            | ApiRequest::PaneResume { .. }
            | ApiRequest::AgentSendKeys { .. }
            | ApiRequest::AgentPrompt { .. }
    ) {
        return Ok(());
    }
    let mut st = lock(shared);
    admit_state(&mut st, req)
}

/// Guard check for a `command` that a create request will run in a freshly created pane.
///
/// `PaneSplit`, `WorkspaceCreate` and `TabCreate` type their `command` into the new pane (or
/// pass it as the shell's startup argv), which never passes through the input admission above.
/// Call this before creating anything: input is refused during pause-all (`guard_paused`) and
/// the command rules (`command_blocked`) are applied. `pane` is the source pane when the
/// request has one (the new pane does not exist yet); `reason` names the request in the message.
pub fn admit_startup_command(
    st: &mut State,
    pane: Option<usize>,
    command: &str,
    reason: &str,
) -> Result<(), ApiError> {
    if let Some(pause) = &st.guard.paused_all {
        return Err(ApiError::new(
            "guard_paused",
            format!("{reason}: {}", paused_error(pause).message),
        ));
    }
    if st.cfg.guard_commands == CommandPolicy::Block
        && let Some(rule) = rules::check(command)
    {
        st.events.record(
            "guard.blocked",
            pane,
            json!({
                "pane": pane.map(pane_id_str),
                "rule": rule,
            }),
        );
        return Err(ApiError::new(
            "command_blocked",
            format!("{reason}: sensitive command blocked by rule '{rule}'"),
        ));
    }
    Ok(())
}

/// Handle `Request::Guard(...)`.
pub fn handle(shared: &Shared, req: Request) -> ApiResult {
    match req {
        Request::Hold {
            pane,
            reason,
            caller,
        } => {
            let mut st = lock(shared);
            if !st.panes.contains_key(&pane) {
                return Err(ApiError::pane_not_found(pane));
            }
            let hold = Hold {
                reason: clean_reason(reason.as_deref()),
                since_ms: now_ms(),
            };
            st.guard.held.insert(pane, hold.clone());
            st.events.record(
                "guard.hold",
                Some(pane),
                json!({
                    "pane": pane_id_str(pane),
                    "reason": hold.reason,
                    "caller": caller.map(pane_id_str),
                }),
            );
            st.mark_dirty();
            Ok(Reply::Json(json!({
                "pane": pane_id_str(pane),
                "held": {
                    "reason": hold.reason,
                    "since_ms": hold.since_ms,
                },
            })))
        }
        Request::Release { pane, caller } => {
            if caller.is_some() {
                return Err(ApiError::new(
                    "forbidden",
                    "guard release is only allowed outside an agent pane (CREWDESK_PANE_ID is set)",
                ));
            }
            let mut st = lock(shared);
            if !st.panes.contains_key(&pane) {
                return Err(ApiError::pane_not_found(pane));
            }
            let released = st.guard.held.remove(&pane).is_some();
            if released {
                st.events.record(
                    "guard.release",
                    Some(pane),
                    json!({
                        "pane": pane_id_str(pane),
                    }),
                );
                st.mark_dirty();
            }
            Ok(Reply::Json(json!({
                "pane": pane_id_str(pane),
                "released": released,
            })))
        }
        Request::PauseAll { reason, caller } => {
            let mut st = lock(shared);
            let hold = Hold {
                reason: clean_reason(reason.as_deref()),
                since_ms: now_ms(),
            };
            st.guard.paused_all = Some(hold.clone());
            st.events.record(
                "guard.pause_all",
                None,
                json!({
                    "reason": hold.reason,
                    "caller": caller.map(pane_id_str),
                }),
            );
            st.mark_dirty();
            Ok(Reply::Json(json!({
                "paused_all": {
                    "reason": hold.reason,
                    "since_ms": hold.since_ms,
                },
            })))
        }
        Request::ResumeAll { caller } => {
            if caller.is_some() {
                return Err(ApiError::new(
                    "forbidden",
                    "guard resume-all is only allowed outside an agent pane (CREWDESK_PANE_ID is set)",
                ));
            }
            let mut st = lock(shared);
            let resumed = st.guard.paused_all.take().is_some();
            if resumed {
                st.events.record("guard.resume_all", None, json!({}));
                st.mark_dirty();
            }
            Ok(Reply::Json(json!({
                "paused_all": Value::Null,
                "resumed": resumed,
            })))
        }
        Request::Status => {
            let st = lock(shared);
            let paused_all = st.guard.paused_all.as_ref().map(|h| {
                json!({
                    "reason": h.reason,
                    "since_ms": h.since_ms,
                })
            });
            let held: Vec<Value> = st
                .guard
                .held
                .iter()
                .map(|(&pid, h)| {
                    json!({
                        "pane": pane_id_str(pid),
                        "reason": h.reason,
                        "since_ms": h.since_ms,
                    })
                })
                .collect();
            Ok(Reply::Json(json!({
                "paused_all": paused_all,
                "held": held,
                "commands": st.cfg.guard_commands.as_str(),
            })))
        }
        Request::Check { text } => {
            let st = lock(shared);
            let mode = st.cfg.guard_commands;
            let rule = rules::check(&text);
            let blocked = mode == CommandPolicy::Block && rule.is_some();
            Ok(Reply::Json(json!({
                "allowed": !blocked,
                "blocked": blocked,
                "rule": rule,
                "commands": mode.as_str(),
            })))
        }
    }
}
