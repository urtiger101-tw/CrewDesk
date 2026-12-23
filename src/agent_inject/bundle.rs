//! The versioned integration bundle: contents, atomic publish and cleanup.
use super::agy::agy_hooks_json;
use super::claude::{claude_hooks_json, claude_plugin_json, claude_recent_hooks_json, mcp_json};
use super::{Options, manifest, pretty};
use anyhow::{Context, Result};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) const SKILL: &str = include_str!("../../skills/crewdesk/SKILL.md");

pub(super) fn sha16(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Relative path -> contents, excluding the manifest (whose path depends on the bundle dir).
pub(super) fn bundle_files(hub: &Path) -> Vec<(&'static str, String)> {
    let mcp_claude = mcp_json(&slash(hub));
    let mcp_agy = mcp_json(&hub.to_string_lossy());
    let agy_plugin = pretty(&json!({"name": "crewdesk", "version": env!("CARGO_PKG_VERSION")}));
    vec![
        (
            "claude-plugin/.claude-plugin/plugin.json",
            claude_plugin_json(),
        ),
        ("claude-plugin/hooks/hooks.json", claude_hooks_json(hub)),
        (
            "claude-plugin/hooks/recent.json",
            claude_recent_hooks_json(hub),
        ),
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
pub(super) fn write_tree(root: &Path, files: &[(&str, String)]) -> Result<()> {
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
pub(super) fn tree_matches(root: &Path, files: &[(&str, String)]) -> bool {
    files.iter().all(|(relative, contents)| {
        std::fs::read(root.join(relative)).is_ok_and(|bytes| bytes == contents.as_bytes())
    })
}

/// Clear read-only attributes, then delete. Errors (files in use) are ignored.
pub(super) fn remove_tree(root: &Path) {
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

pub(super) fn ensure_bundle(home: &Path, hub: &Path, options: &Options) -> Result<PathBuf> {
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
