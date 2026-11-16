//! Logic shared by the `crewdesk-shim` binary and the hub library.
//!
//! This file is compiled twice: as `crate::shim_core` inside the library (where the hub
//! writes the manifest and the tests exercise it) and via `#[path]` inside
//! `src/shim_main.rs`. It must therefore depend only on std and serde.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Marker file present in every CrewDesk shim directory. Resolution skips such directories.
pub const MARKER: &str = ".crewdesk-shims";
pub const MANIFEST_ENV: &str = "CREWDESK_INJECT_MANIFEST";
pub const INJECTED_ENV: &str = "CREWDESK_INJECTED";
pub const NO_INJECT_ENV: &str = "CREWDESK_NO_INJECT";
pub const PANE_ENV: &str = "CREWDESK_PANE_ID";
pub const DRY_RUN_ENV: &str = "CREWDESK_SHIM_DRY_RUN";
pub const MANIFEST_VERSION: u32 = 1;
/// The agent CLIs that get a shim.
pub const AGENTS: [&str; 3] = ["claude", "codex", "agy"];

/// `inject.json`: what the shim may add, per agent. Written by the hub, read by the shim.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    pub version: u32,
    #[serde(default)]
    pub agents: BTreeMap<String, AgentRule>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct AgentRule {
    /// Arguments placed before the user's arguments. Empty means passthrough.
    #[serde(default)]
    pub prepend_args: Vec<String>,
    /// Extra environment for the injected child (never for passthrough).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// A first positional word in this list is a management subcommand: passthrough.
    #[serde(default)]
    pub passthrough_subcommands: Vec<String>,
    /// Any of these flags before the first positional word: passthrough.
    #[serde(default)]
    pub passthrough_flags: Vec<String>,
    /// Flags whose value is the next word, so that value is not taken as a subcommand.
    #[serde(default)]
    pub value_flags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Inject,
    Passthrough(&'static str),
}

impl Manifest {
    pub fn parse(text: &str) -> Option<Manifest> {
        let manifest: Manifest = serde_json::from_str(text).ok()?;
        (manifest.version == MANIFEST_VERSION).then_some(manifest)
    }
}

/// Decide from the user's arguments alone whether this invocation is an agent session.
pub fn classify(rule: &AgentRule, args: &[String]) -> Decision {
    if rule.prepend_args.is_empty() {
        return Decision::Passthrough("no injection configured for this agent");
    }
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "--" {
            break;
        }
        if arg.len() > 1 && arg.starts_with('-') {
            let name = arg.split('=').next().unwrap_or(arg);
            if rule.passthrough_flags.iter().any(|flag| flag == name) {
                return Decision::Passthrough("management flag");
            }
            if !arg.contains('=') && rule.value_flags.iter().any(|flag| flag == arg) {
                index += 1;
            }
            index += 1;
            continue;
        }
        if rule.passthrough_subcommands.iter().any(|word| word == arg) {
            return Decision::Passthrough("management subcommand");
        }
        break;
    }
    Decision::Inject
}

fn lower(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

/// Case-insensitive comparison of canonical paths, falling back to the literal path.
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    lower(&canonical(a)) == lower(&canonical(b)) || lower(a) == lower(b)
}

pub fn is_shim_dir(dir: &Path) -> bool {
    dir.join(MARKER).is_file()
}

/// Extensions the shim can launch, in PATHEXT order.
fn launchable(pathext: &str) -> Vec<String> {
    let mut out: Vec<String> = pathext
        .split(';')
        .map(|ext| ext.trim().to_ascii_lowercase())
        .filter(|ext| matches!(ext.as_str(), ".exe" | ".com" | ".cmd" | ".bat"))
        .collect();
    if out.is_empty() {
        out = vec![".com".into(), ".exe".into(), ".bat".into(), ".cmd".into()];
    }
    out.dedup();
    out
}

/// Find the real `name` over PATH x PATHEXT, skipping `own_dir` and every CrewDesk shim dir.
pub fn resolve_real(
    name: &str,
    own_dir: Option<&Path>,
    path: &OsStr,
    pathext: &str,
) -> Option<PathBuf> {
    let extensions = launchable(pathext);
    for dir in std::env::split_paths(path) {
        if dir.as_os_str().is_empty() || !dir.is_dir() {
            continue;
        }
        if own_dir.is_some_and(|own| same_dir(&dir, own)) || is_shim_dir(&dir) {
            continue;
        }
        for ext in &extensions {
            let candidate = dir.join(format!("{name}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn is_batch(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

/// The script of an npm `cmd-shim` wrapper:
/// `... "%_prog%"  "%dp0%\node_modules\pkg\cli.js" %*`. Returns the absolute script path.
pub fn npm_script(text: &str, cmd_dir: &Path) -> Option<PathBuf> {
    let line = text
        .lines()
        .rev()
        .find(|line| line.contains("\"%_prog%\""))?;
    let after = &line[line.find("\"%_prog%\"")? + "\"%_prog%\"".len()..];
    let start = after.find("\"%dp0%\\")? + "\"%dp0%\\".len();
    let rest = &after[start..];
    let relative = &rest[..rest.find('"')?];
    if relative.is_empty() || relative.contains('%') || relative.contains("..") {
        return None;
    }
    Some(cmd_dir.join(relative))
}

/// node.exe for an npm wrapper: beside the wrapper first, then PATH (shim dirs skipped).
pub fn npm_node(cmd_dir: &Path, path: &OsStr) -> Option<PathBuf> {
    let local = cmd_dir.join("node.exe");
    if local.is_file() {
        return Some(local);
    }
    resolve_real("node", None, path, ".EXE")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| a.to_string()).collect()
    }

    fn rule() -> AgentRule {
        AgentRule {
            prepend_args: s(&["--plugin-dir", "X"]),
            passthrough_subcommands: s(&["mcp", "update"]),
            passthrough_flags: s(&["--version", "-v", "--help", "-h"]),
            value_flags: s(&["--model"]),
            ..Default::default()
        }
    }

    #[test]
    fn classification_basics() {
        let r = rule();
        assert_eq!(classify(&r, &[]), Decision::Inject);
        assert_eq!(classify(&r, &s(&["fix the bug"])), Decision::Inject);
        assert_eq!(classify(&r, &s(&["-p", "hi"])), Decision::Inject);
        assert!(matches!(
            classify(&r, &s(&["mcp", "list"])),
            Decision::Passthrough(_)
        ));
        assert!(matches!(
            classify(&r, &s(&["--version"])),
            Decision::Passthrough(_)
        ));
        assert!(matches!(
            classify(&r, &s(&["--help=x"])),
            Decision::Passthrough(_)
        ));
        // A flag value is not a subcommand; a subcommand after a value flag still is.
        assert_eq!(classify(&r, &s(&["--model", "mcp"])), Decision::Inject);
        assert!(matches!(
            classify(&r, &s(&["--model", "x", "update"])),
            Decision::Passthrough(_)
        ));
        // Only the first positional word decides; `--` ends the scan.
        assert_eq!(classify(&r, &s(&["hello", "mcp"])), Decision::Inject);
        assert_eq!(classify(&r, &s(&["--", "--version"])), Decision::Inject);
        let empty = AgentRule::default();
        assert!(matches!(classify(&empty, &[]), Decision::Passthrough(_)));
    }

    #[test]
    fn manifest_version_is_checked() {
        let m = Manifest {
            version: MANIFEST_VERSION,
            agents: BTreeMap::from([("claude".to_string(), rule())]),
        };
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(Manifest::parse(&text), Some(m));
        assert_eq!(Manifest::parse(r#"{"version":99,"agents":{}}"#), None);
        assert_eq!(Manifest::parse("not json"), None);
    }

    #[test]
    fn npm_wrapper_is_parsed() {
        let text = "@ECHO off\r\nGOTO start\r\n:start\r\nSETLOCAL\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n)\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n";
        let dir = Path::new("C:\\npm");
        assert_eq!(
            npm_script(text, dir),
            Some(dir.join("node_modules\\@anthropic-ai\\claude-code\\cli.js"))
        );
        assert_eq!(npm_script("@echo off\r\nfoo.exe %*\r\n", dir), None);
        assert_eq!(
            npm_script("\"%_prog%\" \"%dp0%\\..\\evil.js\" %*", dir),
            None
        );
    }

    #[test]
    fn resolution_skips_own_and_marker_dirs() {
        let root = std::env::temp_dir().join(format!("crewdesk-shim-core-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let own = root.join("Own Dir");
        let marked = root.join("marked");
        let real = root.join("real");
        let later = root.join("later");
        for dir in [&own, &marked, &real, &later] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(own.join("claude.exe"), b"shim").unwrap();
        std::fs::write(marked.join("claude.exe"), b"shim").unwrap();
        std::fs::write(marked.join(MARKER), b"").unwrap();
        std::fs::write(real.join("claude.cmd"), b"@echo off").unwrap();
        std::fs::write(later.join("claude.exe"), b"real").unwrap();
        let path = std::env::join_paths([&own, &marked, &real, &later]).unwrap();
        // Case-insensitive own-dir match, PATHEXT order (.EXE before .CMD within a dir).
        let own_upper = PathBuf::from(own.to_string_lossy().to_uppercase());
        let found = resolve_real("claude", Some(&own_upper), &path, ".COM;.EXE;.BAT;.CMD");
        assert_eq!(found, Some(real.join("claude.cmd")));
        std::fs::write(real.join("claude.exe"), b"real").unwrap();
        let found = resolve_real("claude", Some(&own), &path, ".COM;.EXE;.BAT;.CMD");
        assert_eq!(found, Some(real.join("claude.exe")));
        // Unlaunchable extensions are ignored; nothing found => None.
        assert_eq!(resolve_real("codex", Some(&own), &path, ".JS;.EXE"), None);
        let only_shims = std::env::join_paths([&own, &marked]).unwrap();
        assert_eq!(
            resolve_real("claude", Some(&own), &only_shims, ".EXE"),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
