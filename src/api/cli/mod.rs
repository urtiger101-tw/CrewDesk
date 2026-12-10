//! argv -> `Request` for the herdr-style CLI (`crewdesk-hub pane ...`, `crewdesk-hub agent ...`).
//! Pure: no I/O, no environment access (the caller passes `current`).
//! Public API: `API_COMMANDS`, `HELP`, `parse`. Submodules: `scan` (option scanner and option
//! specs), `args` (validators), `pane_cmds`, `agent_cmds`, `tests`.
mod agent_cmds;
mod args;
mod pane_cmds;
mod scan;
#[cfg(test)]
mod tests;

use crate::api::Request;
use args::{check_count, none, unknown_sub};
use scan::{flag, no_opts, scan};

/// Top-level words routed to this parser by `main.rs`.
pub const API_COMMANDS: &[&str] = &[
    "pane",
    "agent",
    "api",
    "session",
    "server",
    "workspace",
    "tab",
    "worktree",
    "events",
    "peer",
    "msg",
    "collab",
    "task",
    "profile",
    "account",
    "guard",
    "agent-session",
];

/// Subcommands of the `pane` and `agent` groups, for shell completion.
pub(crate) const PANE_WORDS: &[&str] = pane_cmds::PANE_SUBS;
pub(crate) const AGENT_WORDS: &[&str] = agent_cmds::AGENT_SUBS;

/// Sentinel error returned for every help request (`pane --help`, `pane` alone, ...). The
/// usage text itself is the `cli.api_help` catalog entry; `main.rs` prints it in the CLI language.
pub const HELP: &str = "__help__";

/// Parse `args` (starting at the group word, e.g. `["pane", "list"]`).
/// `current` is the caller's pane id from `$CREWDESK_PANE_ID`, used by `--current` and as the
/// fallback for omitted pane targets. Err = usage error message (CLI exits with status 2), or
/// `HELP` exactly for every help request. `--dry-run` on a destructive command (pane, tab or
/// workspace close, worktree remove, server stop) wraps the parsed request in `Request::DryRun`.
pub fn parse(args: &[String], current: Option<usize>) -> Result<Request, String> {
    let [group, sub, rest @ ..] = args else {
        return Err(HELP.to_string());
    };
    let destructive = matches!(
        (group.as_str(), sub.as_str()),
        ("pane" | "workspace" | "tab", "close") | ("worktree", "remove") | ("server", "stop")
    );
    if is_help_word(sub) || (destructive && rest.iter().any(|arg| is_help_flag(arg))) {
        return Err(HELP.to_string());
    }
    if let Some(rest) = strip_dry_run(group, sub, rest, destructive)? {
        return dispatch(group, sub, &rest, current).map(|inner| Request::DryRun(Box::new(inner)));
    }
    dispatch(group, sub, rest, current)
}

/// `--dry-run` before `--` on a destructive command: the remaining words, which are parsed
/// as the real command and wrapped in `Request::DryRun`. `None` = no dry run requested.
/// Every other use is a usage error, so an intended dry run can never execute: the flag on a
/// command that does not support it, given twice or with a value, or (for a destructive
/// command, where it would become an operand such as a workspace name) after `--`.
fn strip_dry_run(
    group: &str,
    sub: &str,
    rest: &[String],
    destructive: bool,
) -> Result<Option<Vec<String>>, String> {
    const FLAG: &str = "--dry-run";
    let is_flag = |arg: &String| arg == FLAG || arg.starts_with("--dry-run=");
    let end = rest
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(rest.len());
    let (options, tail) = rest.split_at(end);
    let found = options.iter().filter(|arg| is_flag(arg)).count();
    if found == 0 {
        if destructive && tail.iter().any(is_flag) {
            return Err(format!(
                "{FLAG} must come before --, e.g. crewdesk-hub {group} {sub} {FLAG} ..."
            ));
        }
        return Ok(None);
    }
    if !destructive {
        return Err(format!(
            "{FLAG} is not supported by {group} {sub}; it is accepted by pane close, tab close, \
             workspace close, worktree remove and server stop, e.g. crewdesk-hub pane close p1 {FLAG}"
        ));
    }
    if options.iter().any(|arg| arg.starts_with("--dry-run=")) {
        return Err(format!("{FLAG} takes no value"));
    }
    if found > 1 {
        return Err(format!("duplicate option: {FLAG}"));
    }
    Ok(Some(
        options
            .iter()
            .filter(|arg| !is_flag(arg))
            .chain(tail)
            .cloned()
            .collect(),
    ))
}

fn dispatch(
    group: &str,
    sub: &str,
    rest: &[String],
    current: Option<usize>,
) -> Result<Request, String> {
    match group {
        "workspace" | "pane" if sub == "report-metadata" => crate::metadata::parse(group, rest),
        "workspace" | "tab" => crate::workspace::parse(group, sub, rest, current),
        "worktree" => crate::worktree::parse(sub, rest),
        "events" => crate::events::parse(sub, rest),
        "peer" | "msg" => crate::inbox::cli::parse(group, sub, rest, current),
        "collab" | "task" => crate::collab::cli::parse(group, sub, rest, current),
        "guard" => crate::guard::cli::parse(sub, rest, current),
        // Pure here: the local CLI fills in its own directory (`agent_session::cli::localize`).
        "agent-session" => crate::agent_session::cli::parse(sub, rest, "")
            .map(Request::AgentSession)
            .map_err(|e| {
                if e.code == crate::agent_session::cli::HELP_CODE {
                    HELP.to_string()
                } else {
                    e.message
                }
            }),
        "pane" => pane_cmds::dispatch(sub, rest, current),
        "agent" => agent_cmds::dispatch(sub, rest),
        "api" => api(sub, rest),
        "session" => session(sub, rest),
        "server" => server(sub, rest),
        "profile" => {
            if sub != "list" {
                return Err(
                    "profile add/remove are local-only; remote supports profile list".into(),
                );
            }
            let a = scan(rest, &[flag("json")])?;
            none(&a, "profile list [--json]")?;
            Ok(Request::ProfileList)
        }
        "account" => {
            if sub != "list" {
                return Err(
                    "account add/remove are local-only; remote supports account list".into(),
                );
            }
            let a = scan(rest, &[flag("json")])?;
            none(&a, "account list [--json]")?;
            Ok(Request::AccountList)
        }
        other => Err(format!(
            "unknown command group '{other}'; expected one of: {}",
            API_COMMANDS.join(", ")
        )),
    }
}

pub(crate) fn is_help_flag(s: &str) -> bool {
    matches!(s, "--help" | "-h")
}

fn is_help_word(s: &str) -> bool {
    is_help_flag(s) || s == "help"
}

fn api(sub: &str, rest: &[String]) -> Result<Request, String> {
    match sub {
        "snapshot" => {
            check_count(&no_opts(rest)?, 0, 0, "api snapshot")?;
            Ok(Request::ApiSnapshot)
        }
        _ => Err(unknown_sub("api", sub, &["snapshot"])),
    }
}

fn session(sub: &str, rest: &[String]) -> Result<Request, String> {
    match sub {
        "list" => {
            let a = scan(rest, &[flag("json")])?;
            none(&a, "session list [--json]")?;
            Ok(Request::SessionList)
        }
        _ => Err(unknown_sub("session", sub, &["list"])),
    }
}

fn server(sub: &str, rest: &[String]) -> Result<Request, String> {
    match sub {
        "stop" => {
            check_count(&no_opts(rest)?, 0, 0, "server stop")?;
            Ok(Request::ServerStop)
        }
        _ => Err(unknown_sub("server", sub, &["stop"])),
    }
}
