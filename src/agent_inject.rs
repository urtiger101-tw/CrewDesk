//! CrewDesk-owned, per-session agent integration.
//!
//! The hub materialises a versioned PATH shim directory and an integration bundle under
//! CrewDesk's own home, never under any provider's configuration:
//!
//! ```text
//! <home>/shims/<sha16>/{claude,codex,agy}.exe, .crewdesk-shims
//! <home>/integrations/<sha16>/inject.json          (read by the shim)
//!                            /claude-plugin/...    (claude --plugin-dir)
//!                            /agy-root/.agents/plugins/crewdesk/...   (agy --add-dir)
//!                            /skills/crewdesk/SKILL.md                (codex pointer)
//! <home>/integrations/active.json                  (what the doctor reports)
//! ```
//!
//! Pane spawn prepends the shim directory to the pane PATH and exports
//! `CREWDESK_INJECT_MANIFEST`. The shim adds the per-agent flags only for agent sessions
//! started inside a CrewDesk pane.
use crate::shim_core::{self, AgentRule, MANIFEST_VERSION, Manifest};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SKILL: &str = include_str!("../skills/crewdesk/SKILL.md");
const SHIM_SOURCE: &str = if cfg!(windows) {
    "crewdesk-shim.exe"
} else {
    "crewdesk-shim"
};
/// Set for codex children whose CrewDesk hooks are injected and trusted for the session.
/// The legacy `scripts/adapters/codex_hook.cmd` exits early when it sees this.
pub(crate) const CODEX_HOOKS_ACTIVE_ENV: &str = "CREWDESK_CODEX_HOOKS_ACTIVE";
/// Hub-side opt-out for the codex hooks and their session trust entries.
const CODEX_HOOK_TRUST_ENV: &str = "CREWDESK_CODEX_HOOK_TRUST";
const HOOK_TIMEOUT: u64 = 10;
const CODEX_HOOK_EVENTS: [(&str, &str); 3] = [
    ("SubagentStart", "subagent_start"),
    ("SubagentStop", "subagent_stop"),
    ("PreToolUse", "pre_tool_use"),
];
/// Environment the CrewDesk MCP server needs; codex filters MCP server environments.
const MCP_ENV_VARS: [&str; 6] = [
    "CREWDESK_PANE_ID",
    "CREWDESK_INJECT_MANIFEST",
    "CREWDESK_SOCKET",
    "CREWDESK_HOME",
    "CREWDESK",
    "CREW_SOCKET",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Injection {
    pub shim_dir: PathBuf,
    pub bundle: PathBuf,
    pub manifest: PathBuf,
}

/// Facts about the environment that change the generated arguments.
#[derive(Clone, Debug)]
pub(crate) struct Options {
    /// `%SystemDrive%`; codex keys session-flag hooks as `<drive>\<session-flags>\config.toml`.
    pub system_drive: String,
    /// Inject codex hooks together with their session-only trust entries. Off with
    /// `CREWDESK_CODEX_HOOK_TRUST=off` (then codex gets MCP only).
    pub codex_hook_trust: bool,
}

impl Options {
    fn detect() -> Options {
        let system_drive = std::env::var("SystemDrive")
            .ok()
            .filter(|d| d.len() == 2 && d.ends_with(':'))
            .unwrap_or_else(|| "C:".into());
        let codex_hook_trust = !std::env::var(CODEX_HOOK_TRUST_ENV).is_ok_and(|v| {
            matches!(
                v.to_ascii_lowercase().as_str(),
                "off" | "0" | "false" | "no"
            )
        });
        Options {
            system_drive,
            codex_hook_trust,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
struct Active {
    version: u32,
    crewdesk_version: String,
    hub: String,
    shim_dir: String,
    bundle: String,
    manifest: String,
    #[serde(default)]
    notes: BTreeMap<String, Vec<String>>,
}

fn sha16(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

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

fn toml_array(items: &[&str]) -> String {
    let inner: Vec<String> = items.iter().map(|s| toml_str(s)).collect();
    format!("[{}]", inner.join(","))
}

// ---------------------------------------------------------------- claude

fn claude_hook_command(hub: &Path) -> String {
    format!("\"{}\" integration subagent-hook claude", slash(hub))
}

pub(crate) fn claude_plugin_json() -> String {
    pretty(&json!({
        "name": "crewdesk",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "CrewDesk's own per-session hooks, MCP server and skill (injected by the CrewDesk pane shim).",
        "author": {"name": "CrewDesk"},
        "license": "MIT"
    }))
}

/// Claude runs plugin hook commands through Git Bash: forward slashes, quoted, no `cmd /c`.
pub(crate) fn claude_hooks_json(hub: &Path) -> String {
    let handler =
        json!([{"type": "command", "command": claude_hook_command(hub), "timeout": HOOK_TIMEOUT}]);
    pretty(&json!({
        "description": "CrewDesk subagent floats",
        "hooks": {
            "SubagentStart": [{"hooks": handler}],
            "SubagentStop": [{"hooks": handler}],
            "PreToolUse": [{"hooks": handler}],
            // Completion evidence for a foreground child (Agent/Task tool result).
            "PostToolUse": [{"matcher": "Agent|Task", "hooks": handler}]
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

fn claude_rule(bundle: &Path) -> AgentRule {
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

// ---------------------------------------------------------------- codex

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

fn codex_session_key(drive: &str, event_snake: &str) -> String {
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

fn codex_rule(hub: &Path, options: &Options) -> AgentRule {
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

// ---------------------------------------------------------------- agy

/// agy runs hook commands through `cmd /c`: a quoted native path.
fn agy_hook_command(hub: &Path) -> String {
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

fn agy_rule(bundle: &Path) -> AgentRule {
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

// ---------------------------------------------------------------- bundle

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn pretty(value: &serde_json::Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');
    text
}

pub(crate) fn manifest(hub: &Path, bundle: &Path, options: &Options) -> Manifest {
    Manifest {
        version: MANIFEST_VERSION,
        agents: BTreeMap::from([
            ("claude".to_string(), claude_rule(bundle)),
            ("codex".to_string(), codex_rule(hub, options)),
            ("agy".to_string(), agy_rule(bundle)),
        ]),
    }
}

fn notes(options: &Options) -> BTreeMap<String, Vec<String>> {
    let mut codex = vec![
        "MCP via -c mcp_servers.crewdesk; skill pointer in the MCP server instructions".to_string(),
    ];
    if options.codex_hook_trust {
        codex.push("hook_trust: session-flags (hooks via -c hooks.<Event>, trusted for this session only via -c hooks.state, codex 0.169 hash format; a changed format leaves them untrusted, not running)".into());
    } else {
        codex.push("hook_trust: off (CREWDESK_CODEX_HOOK_TRUST=off): no codex hooks injected; legacy ~/.codex hooks, if any, keep working".into());
    }
    BTreeMap::from([
        (
            "claude".to_string(),
            vec!["--plugin-dir: hooks, MCP server and skill crewdesk:crewdesk".to_string()],
        ),
        ("codex".to_string(), codex),
        (
            "agy".to_string(),
            vec!["--add-dir plugin root: PreToolUse/PostToolUse hooks, MCP server and skill (the root is added to workspacePaths)".to_string()],
        ),
    ])
}

/// Relative path -> contents, excluding the manifest (whose path depends on the bundle dir).
fn bundle_files(hub: &Path) -> Vec<(&'static str, String)> {
    let mcp_claude = mcp_json(&slash(hub));
    let mcp_agy = mcp_json(&hub.to_string_lossy());
    let agy_plugin = pretty(&json!({"name": "crewdesk", "version": env!("CARGO_PKG_VERSION")}));
    vec![
        (
            "claude-plugin/.claude-plugin/plugin.json",
            claude_plugin_json(),
        ),
        ("claude-plugin/hooks/hooks.json", claude_hooks_json(hub)),
        ("claude-plugin/.mcp.json", mcp_claude),
        ("claude-plugin/skills/crewdesk/SKILL.md", SKILL.to_string()),
        ("agy-root/.agents/plugins/crewdesk/plugin.json", agy_plugin),
        (
            "agy-root/.agents/plugins/crewdesk/hooks.json",
            agy_hooks_json(hub),
        ),
        ("agy-root/.agents/plugins/crewdesk/mcp_config.json", mcp_agy),
        (
            "agy-root/.agents/plugins/crewdesk/skills/crewdesk/SKILL.md",
            SKILL.to_string(),
        ),
        ("skills/crewdesk/SKILL.md", SKILL.to_string()),
    ]
}

/// Write the files read-only: agents read the bundle, nobody should edit it in place.
fn write_tree(root: &Path, files: &[(&str, String)]) -> Result<()> {
    for (relative, contents) in files {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, contents).with_context(|| format!("write {}", path.display()))?;
        let mut permissions = std::fs::metadata(&path)?.permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions)?;
    }
    Ok(())
}

/// Every expected file exists with exactly the expected bytes.
fn tree_matches(root: &Path, files: &[(&str, String)]) -> bool {
    files.iter().all(|(relative, contents)| {
        std::fs::read(root.join(relative)).is_ok_and(|bytes| bytes == contents.as_bytes())
    })
}

/// Clear read-only attributes, then delete. Errors (files in use) are ignored.
fn remove_tree(root: &Path) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(metadata) = entry.metadata() {
                let mut permissions = metadata.permissions();
                if permissions.readonly() {
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    let _ = std::fs::set_permissions(&path, permissions);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(root);
}

fn ensure_bundle(home: &Path, hub: &Path, options: &Options) -> Result<PathBuf> {
    let integrations = home.join("integrations");
    std::fs::create_dir_all(&integrations)?;
    let files = bundle_files(hub);
    let mut identity = format!(
        "v{}|{}|{}|{}\n",
        env!("CARGO_PKG_VERSION"),
        hub.display(),
        options.system_drive,
        options.codex_hook_trust
    );
    for (name, contents) in &files {
        identity.push_str(name);
        identity.push('\n');
        identity.push_str(contents);
    }
    let bundle = integrations.join(sha16(identity.as_bytes()));
    let manifest_text = serde_json::to_string_pretty(&manifest(hub, &bundle, options))?;
    let mut expected = files.clone();
    expected.push(("inject.json", manifest_text.clone()));
    if tree_matches(&bundle, &expected) {
        return Ok(bundle);
    }
    let staging = integrations.join(format!(
        ".tmp-{}-{}",
        bundle.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&staging);
    // The manifest names final paths, so it is built against the final bundle directory.
    write_tree(&staging, &expected)?;
    // A same-named directory with different content (edited or half-written) is set aside
    // first; running shims keep reading their manifest until the swap.
    if bundle.exists() {
        let aside = integrations.join(format!(
            ".tmp-stale-{}-{}",
            bundle.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        if std::fs::rename(&bundle, &aside).is_ok() {
            remove_tree(&aside);
        }
    }
    match std::fs::rename(&staging, &bundle) {
        Ok(()) => Ok(bundle),
        Err(_) if tree_matches(&bundle, &expected) => {
            let _ = std::fs::remove_dir_all(&staging);
            Ok(bundle)
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(error).with_context(|| format!("publish {}", bundle.display()))
        }
    }
}

fn shim_names() -> Vec<String> {
    shim_core::AGENTS
        .iter()
        .map(|a| {
            if cfg!(windows) {
                format!("{a}.exe")
            } else {
                (*a).to_string()
            }
        })
        .collect()
}

fn shim_dir_complete(dir: &Path) -> bool {
    shim_core::is_shim_dir(dir) && shim_names().iter().all(|n| dir.join(n).is_file())
}

/// Copy the shim once per content hash; siblings are hardlinks. Never overwrite in place.
fn ensure_shims(home: &Path, shim_src: &Path) -> Result<PathBuf> {
    let bytes = std::fs::read(shim_src)
        .with_context(|| format!("read shim source {}", shim_src.display()))?;
    let shims = home.join("shims");
    std::fs::create_dir_all(&shims)?;
    let dir = shims.join(sha16(&bytes));
    let intact = |dir: &Path| {
        shim_dir_complete(dir)
            && shim_names()
                .iter()
                .all(|n| std::fs::read(dir.join(n)).is_ok_and(|b| b == bytes))
    };
    if intact(&dir) {
        return Ok(dir);
    }
    let staging = shims.join(format!(
        ".tmp-{}-{}",
        dir.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let names = shim_names();
    let first = staging.join(&names[0]);
    std::fs::write(&first, &bytes)?;
    for name in &names[1..] {
        let target = staging.join(name);
        if std::fs::hard_link(&first, &target).is_err() {
            std::fs::copy(&first, &target)?;
        }
    }
    std::fs::write(
        staging.join(shim_core::MARKER),
        "CrewDesk pane PATH shims. Safe to delete when CrewDesk is not running.\n",
    )?;
    // A damaged same-named dir is set aside first. If it cannot move (a shim in it is
    // running), publish under a pid-suffixed name instead; GC removes the old one later.
    let mut target = dir.clone();
    if dir.exists() {
        let aside = shims.join(format!(
            ".tmp-stale-{}-{}",
            dir.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id()
        ));
        if std::fs::rename(&dir, &aside).is_ok() {
            remove_tree(&aside);
        } else {
            target = shims.join(format!(
                "{}-{}",
                dir.file_name().unwrap_or_default().to_string_lossy(),
                std::process::id()
            ));
            if intact(&target) {
                let _ = std::fs::remove_dir_all(&staging);
                return Ok(target);
            }
        }
    }
    match std::fs::rename(&staging, &target) {
        Ok(()) => Ok(target),
        Err(_) if intact(&target) => {
            let _ = std::fs::remove_dir_all(&staging);
            Ok(target)
        }
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(error).with_context(|| format!("publish {}", target.display()))
        }
    }
}

fn write_active(home: &Path, hub: &Path, injection: &Injection, options: &Options) -> Result<()> {
    let active = Active {
        version: 1,
        crewdesk_version: env!("CARGO_PKG_VERSION").into(),
        hub: hub.to_string_lossy().into_owned(),
        shim_dir: injection.shim_dir.to_string_lossy().into_owned(),
        bundle: injection.bundle.to_string_lossy().into_owned(),
        manifest: injection.manifest.to_string_lossy().into_owned(),
        notes: notes(options),
    };
    let path = home.join("integrations").join("active.json");
    let text = serde_json::to_string_pretty(&active)?;
    if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    let staging = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&staging, text)?;
    std::fs::rename(&staging, &path)?;
    Ok(())
}

/// Idempotent: materialise the shim dir and bundle for this hub. Writes only under `home`.
pub(crate) fn ensure(home: &Path, hub: &Path, shim_src: &Path) -> Result<Injection> {
    ensure_with(home, hub, shim_src, &Options::detect())
}

pub(crate) fn ensure_with(
    home: &Path,
    hub: &Path,
    shim_src: &Path,
    options: &Options,
) -> Result<Injection> {
    let shim_dir = ensure_shims(home, shim_src)?;
    let bundle = ensure_bundle(home, hub, options)?;
    let injection = Injection {
        manifest: bundle.join("inject.json"),
        shim_dir,
        bundle,
    };
    write_active(home, hub, &injection, options)?;
    Ok(injection)
}

/// Remove old shim and bundle directories; in-use files simply stay. Errors are ignored.
pub(crate) fn gc(home: &Path, keep: &Injection) {
    let sweep = |parent: PathBuf, keep: &Path, owned: &dyn Fn(&Path) -> bool| {
        let Ok(entries) = std::fs::read_dir(&parent) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || shim_core::same_dir(&path, keep) || !owned(&path) {
                continue;
            }
            if !shim_core::is_shim_dir(&path) {
                remove_tree(&path);
                continue;
            }
            // Executables first; the marker goes only once nothing else is left, so a dir
            // holding a locked (running) shim keeps being skipped by shim resolution.
            if let Ok(files) = std::fs::read_dir(&path) {
                for file in files.flatten() {
                    if file.file_name() != shim_core::MARKER {
                        let _ = std::fs::remove_file(file.path());
                    }
                }
            }
            let only_marker = std::fs::read_dir(&path)
                .map(|rest| rest.flatten().all(|e| e.file_name() == shim_core::MARKER))
                .unwrap_or(false);
            if only_marker {
                let _ = std::fs::remove_file(path.join(shim_core::MARKER));
                let _ = std::fs::remove_dir(&path);
            }
        }
    };
    let is_tmp = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(".tmp-"))
    };
    sweep(home.join("shims"), &keep.shim_dir, &|p| {
        shim_core::is_shim_dir(p) || is_tmp(p)
    });
    sweep(home.join("integrations"), &keep.bundle, &|p| {
        p.join("inject.json").is_file() || is_tmp(p)
    });
}

// ---------------------------------------------------------------- process-wide state

static CURRENT: OnceLock<Option<Injection>> = OnceLock::new();

/// Materialise once per hub process, outside the server state lock. Never fails a spawn.
pub(crate) fn prepare() {
    if cfg!(test) {
        return;
    }
    CURRENT.get_or_init(|| {
        match locate().and_then(|(home, hub, src)| {
            let injection = ensure(&home, &hub, &src)?;
            gc(&home, &injection);
            Ok(injection)
        }) {
            Ok(injection) => {
                crate::log!(
                    "agent injection: shims {} manifest {}",
                    injection.shim_dir.display(),
                    injection.manifest.display()
                );
                Some(injection)
            }
            Err(error) => {
                crate::log!("agent injection disabled: {error:#}");
                None
            }
        }
    });
}

/// `integration inject-prepare`: materialise now and report errors (no GC).
pub(crate) fn prepare_now() -> Result<Injection> {
    let (home, hub, src) = locate()?;
    ensure(&home, &hub, &src)
}

/// The prepared injection, if any. Cheap; safe under the state lock.
pub(crate) fn current() -> Option<Injection> {
    CURRENT.get().cloned().flatten()
}

fn locate() -> Result<(PathBuf, PathBuf, PathBuf)> {
    let home = crate::brand::paths()
        .map_err(|e| anyhow::anyhow!(e.message))?
        .home
        .clone();
    // Agents receive these paths as arguments: no verbatim-path prefix.
    let home = crate::process_path::for_child(&home).map_err(|e| anyhow::anyhow!(e.message))?;
    let hub = crate::brand::cli_executable()?;
    let hub = crate::process_path::for_child(&hub).map_err(|e| anyhow::anyhow!(e.message))?;
    let src = hub
        .parent()
        .map(|dir| dir.join(SHIM_SOURCE))
        .context("hub has no directory")?;
    anyhow::ensure!(src.is_file(), "missing packaged {}", src.display());
    Ok((home, hub, src))
}

// ---------------------------------------------------------------- doctor

#[derive(Serialize, Debug)]
pub(crate) struct AgentStatus {
    pub agent: String,
    pub injected: bool,
    /// codex only: whether CrewDesk hooks with session trust entries are injected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_trust: Option<&'static str>,
    pub prepend_args: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Serialize, Debug)]
pub(crate) struct PaneStatus {
    pub in_pane: bool,
    pub manifest_env: Option<String>,
    pub shim_dir_on_path: bool,
    pub inside_injected_session: bool,
    pub no_inject: bool,
}

#[derive(Serialize, Debug)]
pub(crate) struct InjectionStatus {
    pub enabled: bool,
    pub home: String,
    pub hub: Option<String>,
    pub shim_dir: Option<String>,
    pub bundle: Option<String>,
    pub manifest: Option<String>,
    pub agents: Vec<AgentStatus>,
    pub pane: PaneStatus,
    pub diagnostics: Vec<String>,
    pub third_party_config_written: bool,
}

fn pane_status(shim_dir: Option<&Path>) -> PaneStatus {
    let path = std::env::var_os("PATH").unwrap_or_default();
    PaneStatus {
        in_pane: std::env::var_os(shim_core::PANE_ENV).is_some(),
        manifest_env: std::env::var(shim_core::MANIFEST_ENV).ok(),
        shim_dir_on_path: shim_dir
            .is_some_and(|dir| std::env::split_paths(&path).any(|p| shim_core::same_dir(&p, dir))),
        inside_injected_session: std::env::var_os(shim_core::INJECTED_ENV).is_some(),
        no_inject: std::env::var_os(shim_core::NO_INJECT_ENV).is_some(),
    }
}

/// Read-only: what the hub last materialised under `home`.
pub(crate) fn status(home: &Path) -> InjectionStatus {
    let mut diagnostics = Vec::new();
    let active: Option<Active> =
        match std::fs::read_to_string(home.join("integrations").join("active.json")) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| diagnostics.push(format!("active.json invalid: {e}")))
                .ok(),
            Err(_) => {
                diagnostics.push(
                    "no injection materialised yet (the hub creates it when it spawns a pane)"
                        .into(),
                );
                None
            }
        };
    let mut agents = Vec::new();
    let mut enabled = false;
    if let Some(active) = &active {
        let shim_ok = shim_dir_complete(Path::new(&active.shim_dir));
        if !shim_ok {
            diagnostics.push(format!("shim dir incomplete: {}", active.shim_dir));
        }
        let manifest = std::fs::read_to_string(&active.manifest)
            .ok()
            .and_then(|t| Manifest::parse(&t));
        if manifest.is_none() {
            diagnostics.push(format!("manifest missing or invalid: {}", active.manifest));
        }
        enabled = shim_ok && manifest.is_some();
        for agent in shim_core::AGENTS {
            let rule = manifest.as_ref().and_then(|m| m.agents.get(agent));
            agents.push(AgentStatus {
                agent: agent.into(),
                injected: rule.is_some_and(|r| !r.prepend_args.is_empty()),
                hook_trust: (agent == "codex").then(|| {
                    if rule.is_some_and(|r| r.env.contains_key(CODEX_HOOKS_ACTIVE_ENV)) {
                        "session-flags"
                    } else {
                        "off"
                    }
                }),
                prepend_args: rule.map(|r| r.prepend_args.clone()).unwrap_or_default(),
                notes: active.notes.get(agent).cloned().unwrap_or_default(),
            });
        }
    }
    InjectionStatus {
        enabled,
        home: home.to_string_lossy().into_owned(),
        hub: active.as_ref().map(|a| a.hub.clone()),
        shim_dir: active.as_ref().map(|a| a.shim_dir.clone()),
        bundle: active.as_ref().map(|a| a.bundle.clone()),
        manifest: active.as_ref().map(|a| a.manifest.clone()),
        pane: pane_status(active.as_ref().map(|a| Path::new(&a.shim_dir))),
        agents,
        diagnostics,
        third_party_config_written: false,
    }
}

#[cfg(test)]
mod tests;
