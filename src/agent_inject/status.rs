//! Read-only doctor view of what the hub last materialised.
use super::shims::shim_dir_complete;
use super::{Active, CODEX_HOOKS_ACTIVE_ENV};
use crate::shim_core::{self, Manifest};
use serde::Serialize;
use std::path::Path;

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
