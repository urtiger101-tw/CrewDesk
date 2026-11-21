//! Antigravity (agy) plugin bundle contents and shim rule.
use super::{HOOK_TIMEOUT, pretty, words};
use crate::shim_core::AgentRule;
use serde_json::json;
use std::path::Path;

/// agy runs hook commands through `cmd /c`: a quoted native path.
pub(super) fn agy_hook_command(hub: &Path) -> String {
    format!(
        "\"{}\" integration subagent-hook agy",
        hub.to_string_lossy()
    )
}

/// agy plugin hooks.json is a named map of event lists (verified with agy 1.5.9).
pub(crate) fn agy_hooks_json(hub: &Path) -> String {
    let handler =
        json!({"type": "command", "command": agy_hook_command(hub), "timeout": HOOK_TIMEOUT});
    pretty(&json!({
        "crewdesk": {
            "PreToolUse": [{"matcher": "*", "hooks": [handler]}],
            "PostToolUse": [{"matcher": "*", "hooks": [handler]}]
        }
    }))
}

pub(crate) fn agy_args(bundle: &Path) -> Option<Vec<String>> {
    let root = bundle.join("agy-root");
    let root = crate::process_path::for_child(&root).unwrap_or(root);
    Some(vec![
        "--add-dir".into(),
        root.to_string_lossy().into_owned(),
    ])
}

pub(super) fn agy_rule(bundle: &Path) -> AgentRule {
    AgentRule {
        prepend_args: agy_args(bundle).unwrap_or_default(),
        passthrough_subcommands: words(&[
            "acp",
            "agent",
            "agents",
            "changelog",
            "help",
            "install",
            "mcp",
            "mic-serve",
            "models",
            "plugin",
            "plugins",
            "remote-control",
            "update",
        ]),
        passthrough_flags: words(&["--help", "-h", "-help", "--version", "-version"]),
        value_flags: words(&[
            "--add-dir",
            "--agent",
            "--conversation",
            "--effort",
            "--input-format",
            "--json-schema",
            "--log-file",
            "--mode",
            "--model",
            "--output-format",
            "--print-timeout",
            "--project",
            "--settings",
        ]),
        ..Default::default()
    }
}
