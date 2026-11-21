//! Codex session-flag hooks, trust entries and shim rule.
use super::{HOOK_TIMEOUT, Options, words};
use crate::shim_core::AgentRule;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// Set for codex children whose CrewDesk hooks are injected and trusted for the session.
/// The legacy `scripts/adapters/codex_hook.cmd` exits early when it sees this.
pub(crate) const CODEX_HOOKS_ACTIVE_ENV: &str = "CREWDESK_CODEX_HOOKS_ACTIVE";
/// Hub-side opt-out for the codex hooks and their session trust entries.
pub(super) const CODEX_HOOK_TRUST_ENV: &str = "CREWDESK_CODEX_HOOK_TRUST";
pub(super) const CODEX_HOOK_EVENTS: [(&str, &str); 3] = [
    ("SubagentStart", "subagent_start"),
    ("SubagentStop", "subagent_stop"),
    ("PreToolUse", "pre_tool_use"),
];
/// Environment the CrewDesk MCP server needs; codex filters MCP server environments.
pub(super) const MCP_ENV_VARS: [&str; 6] = [
    "CREWDESK_PANE_ID",
    "CREWDESK_INJECT_MANIFEST",
    "CREWDESK_SOCKET",
    "CREWDESK_HOME",
    "CREWDESK",
    "CREW_SOCKET",
];

/// TOML string: literal when possible (Windows paths stay readable), basic otherwise.
pub(crate) fn toml_str(value: &str) -> String {
    if !value.contains('\'') && !value.chars().any(char::is_control) {
        return format!("'{value}'");
    }
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(super) fn toml_array(items: &[&str]) -> String {
    let inner: Vec<String> = items.iter().map(|s| toml_str(s)).collect();
    format!("[{}]", inner.join(","))
}

/// Codex runs hook commands through PowerShell on Windows: `& '<exe>' args` (verified).
pub(crate) fn codex_hook_command(hub: &Path) -> String {
    format!(
        "& '{}' integration subagent-hook codex",
        hub.to_string_lossy().replace('\'', "''")
    )
}

/// Codex's hook trust hash (codex 0.169): sha256 over the compact, key-sorted JSON of the
/// event name and its handler list. Verified against hashes codex itself recorded.
pub(crate) fn codex_trust_hash(event_snake: &str, command: &str, timeout: u64) -> String {
    let body = json!({
        "event_name": event_snake,
        "hooks": [{"async": false, "command": command, "timeout": timeout, "type": "command"}]
    });
    let text = serde_json::to_string(&body).unwrap_or_default();
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
}

pub(super) fn codex_session_key(drive: &str, event_snake: &str) -> String {
    format!("{drive}\\<session-flags>\\config.toml:{event_snake}:0:0")
}

pub(crate) fn codex_args(hub: &Path, options: &Options) -> Vec<String> {
    let hub_text = hub.to_string_lossy();
    let mut args = Vec::new();
    let mut c = |value: String| {
        args.push("-c".to_string());
        args.push(value);
    };
    c(format!(
        "mcp_servers.crewdesk.command={}",
        toml_str(&hub_text)
    ));
    c(format!(
        "mcp_servers.crewdesk.args={}",
        toml_array(&["mcp", "serve"])
    ));
    c(format!(
        "mcp_servers.crewdesk.env_vars={}",
        toml_array(&MCP_ENV_VARS)
    ));
    if !options.codex_hook_trust {
        return args;
    }
    let command = codex_hook_command(hub);
    for (event, _) in CODEX_HOOK_EVENTS {
        c(format!(
            "hooks.{event}=[{{hooks=[{{type=\"command\",command={},timeout={HOOK_TIMEOUT}}}]}}]",
            toml_str(&command)
        ));
    }
    // Trust only these exact session hooks. A table value deep-merges with the user's own
    // hooks.state, so their trust records are kept; nothing is persisted.
    let mut drives = vec!["C:".to_string()];
    if !options.system_drive.eq_ignore_ascii_case("C:") {
        drives.push(options.system_drive.to_ascii_uppercase());
    }
    let mut entries = Vec::new();
    for drive in &drives {
        for (_, snake) in CODEX_HOOK_EVENTS {
            entries.push(format!(
                "{}={{trusted_hash={}}}",
                toml_str(&codex_session_key(drive, snake)),
                toml_str(&codex_trust_hash(snake, &command, HOOK_TIMEOUT))
            ));
        }
    }
    c(format!("hooks.state={{{}}}", entries.join(",")));
    // No `developer_instructions`: it would replace the user's profile/project value. The
    // skill pointer travels in the CrewDesk MCP server's initialize instructions instead.
    args
}

pub(super) fn codex_rule(hub: &Path, options: &Options) -> AgentRule {
    AgentRule {
        prepend_args: codex_args(hub, options),
        // Only when trusted hooks are injected does the legacy adapter stand down.
        env: if options.codex_hook_trust {
            BTreeMap::from([(CODEX_HOOKS_ACTIVE_ENV.to_string(), "1".to_string())])
        } else {
            BTreeMap::new()
        },
        // Everything except no subcommand, exec|e, resume, fork and review.
        passthrough_subcommands: words(&[
            "agents",
            "login",
            "logout",
            "mcp",
            "mcp-server",
            "plugin",
            "app-server",
            "remote-control",
            "app",
            "completion",
            "update",
            "doctor",
            "sandbox",
            "debug",
            "apply",
            "a",
            "queue",
            "archive",
            "delete",
            "migrate-rollouts",
            "migrate-nfs-db",
            "unarchive",
            "cloud",
            "exec-server",
            "features",
            "help",
            "responses-api-proxy",
        ]),
        passthrough_flags: words(&["--version", "-V", "--help", "-h"]),
        value_flags: words(&[
            "-c",
            "--config",
            "--enable",
            "--disable",
            "-m",
            "--model",
            "-p",
            "--profile",
            "-s",
            "--sandbox",
            "-a",
            "--ask-for-approval",
            "-C",
            "--cd",
            "-i",
            "--image",
            "--add-dir",
            "--remote",
            "--local-provider",
        ]),
    }
}
