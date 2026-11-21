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
mod agy;
mod bundle;
mod claude;
mod codex;
mod shims;
mod status;

use crate::shim_core::{self, MANIFEST_VERSION, Manifest};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use agy::agy_rule;
use bundle::{ensure_bundle, remove_tree};
use claude::claude_rule;
use codex::{CODEX_HOOK_TRUST_ENV, codex_rule};
use shims::ensure_shims;

pub(crate) use codex::{CODEX_HOOKS_ACTIVE_ENV, toml_str};
pub(crate) use status::{InjectionStatus, status};

const SHIM_SOURCE: &str = if cfg!(windows) {
    "crewdesk-shim.exe"
} else {
    "crewdesk-shim"
};
const HOOK_TIMEOUT: u64 = 10;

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

#[cfg(test)]
mod tests;
