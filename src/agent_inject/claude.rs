//! Claude Code plugin bundle contents and shim rule.
use super::bundle::slash;
use super::{HOOK_TIMEOUT, pretty, words};
use crate::shim_core::AgentRule;
use serde_json::json;
use std::path::Path;

pub(super) fn claude_hook_command(hub: &Path) -> String {
    format!("\"{}\" integration subagent-hook claude", slash(hub))
}

pub(crate) fn claude_plugin_json() -> String {
    pretty(&json!({
        "name": "crewdesk",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "CrewDesk's own per-session hooks, MCP server and skill (injected by the CrewDesk pane shim).",
        "author": {"name": "CrewDesk"},
        "license": "MIT",
        // Loaded in addition to hooks/hooks.json.
        "hooks": "./hooks/recent.json"
    }))
}

fn hook_handler(hub: &Path) -> serde_json::Value {
    json!([{"type": "command", "command": claude_hook_command(hub), "timeout": HOOK_TIMEOUT}])
}

/// For the hooks that run around every tool call, which Claude must not wait for. Their
/// events can then arrive in any order, and `timeout` no longer applies to them.
fn background_hook_handler(hub: &Path) -> serde_json::Value {
    let mut handler = hook_handler(hub);
    handler[0]["async"] = json!(true);
    handler
}

/// Claude runs plugin hook commands through Git Bash: forward slashes, quoted, no `cmd /c`.
/// The handler prints nothing and exits 0, so it never decides or adds anything.
/// The hooks left synchronous run a few times a turn, and a lost or late one of them could
/// leave the pane or a subagent view in the wrong state for good.
pub(crate) fn claude_hooks_json(hub: &Path) -> String {
    let handler = hook_handler(hub);
    let background = background_hook_handler(hub);
    pretty(&json!({
        "description": "CrewDesk agent status and subagent floats",
        "hooks": {
            "SessionStart": [{"hooks": handler}],
            "SessionEnd": [{"hooks": handler}],
            "UserPromptSubmit": [{"hooks": handler}],
            "PermissionRequest": [{"hooks": handler}],
            "Stop": [{"hooks": handler}],
            "SubagentStart": [{"hooks": handler}],
            "SubagentStop": [{"hooks": handler}],
            "PreToolUse": [{"hooks": background}],
            // Every tool: ends a wait, and is completion evidence for a foreground child.
            "PostToolUse": [{"hooks": background}],
            "PostToolUseFailure": [{"hooks": background}]
        }
    }))
}

/// Events newer than the rest, in their own file so that a CLI which rejects one of them
/// still has a chance to load `hooks.json`.
pub(crate) fn claude_recent_hooks_json(hub: &Path) -> String {
    let handler = hook_handler(hub);
    let background = background_hook_handler(hub);
    pretty(&json!({
        "hooks": {
            "PostToolBatch": [{"hooks": background}],
            "StopFailure": [{"hooks": handler}],
            "Interrupt": [{"hooks": handler}],
            "PostCompact": [{"matcher": "manual", "hooks": handler}]
        }
    }))
}

pub(crate) fn mcp_json(hub_command: &str) -> String {
    pretty(
        &json!({"mcpServers": {"crewdesk": {"type": "stdio", "command": hub_command, "args": ["mcp", "serve"]}}}),
    )
}

pub(crate) fn claude_args(bundle: &Path) -> Vec<String> {
    vec![
        "--plugin-dir".into(),
        crate::process_path::for_child(&bundle.join("claude-plugin"))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| bundle.join("claude-plugin").to_string_lossy().into_owned()),
    ]
}

pub(super) fn claude_rule(bundle: &Path) -> AgentRule {
    AgentRule {
        prepend_args: claude_args(bundle),
        passthrough_subcommands: words(&[
            "mcp",
            "plugin",
            "plugins",
            "config",
            "update",
            "doctor",
            "install",
            "setup-token",
            "auth",
            "agents",
            "migrate-installer",
        ]),
        passthrough_flags: words(&["--version", "-v", "--help", "-h"]),
        value_flags: words(&[
            "--model",
            "--settings",
            "--plugin-dir",
            "--mcp-config",
            "--append-system-prompt",
            "--system-prompt",
            "--permission-mode",
            "--session-id",
            "--add-dir",
            "--allowedTools",
            "--allowed-tools",
            "--disallowedTools",
            "--disallowed-tools",
            "--output-format",
            "--input-format",
            "--agents",
            "--agent",
            "--fallback-model",
            "--setting-sources",
            "--max-turns",
            "--betas",
        ]),
        ..Default::default()
    }
}
