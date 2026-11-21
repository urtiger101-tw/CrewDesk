//! The per-hash PATH shim directory.
use super::bundle::remove_tree;
use super::bundle::sha16;
use crate::shim_core;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub(super) fn shim_names() -> Vec<String> {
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

pub(super) fn shim_dir_complete(dir: &Path) -> bool {
    shim_core::is_shim_dir(dir) && shim_names().iter().all(|n| dir.join(n).is_file())
}

/// Copy the shim once per content hash; siblings are hardlinks. Never overwrite in place.
pub(super) fn ensure_shims(home: &Path, shim_src: &Path) -> Result<PathBuf> {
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
