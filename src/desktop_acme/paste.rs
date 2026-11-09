//! Clipboard routing for agent composers verified on this machine.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) use crate::clipboard::ClipboardKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePasteKey {
    CtrlV,
    AltV,
}

impl NativePasteKey {
    pub fn shortcut(self) -> &'static str {
        match self {
            Self::CtrlV => "Ctrl+V",
            Self::AltV => "Alt+V",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PasteOverride {
    Raw,
    Path,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteRoute {
    Text,
    Path,
    Raw(NativePasteKey),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteProfile {
    pub agent: &'static str,
    pub display_name: &'static str,
    pub native_key: Option<NativePasteKey>,
    pub image_route: PasteRoute,
    pub file_route: PasteRoute,
}

// Live browser-image probes: docs/team/codex-round10/profile-research.md.
// Unverified agents deliberately use the existing path fallback.
const PROFILES: &[PasteProfile] = &[
    PasteProfile {
        agent: "claude",
        display_name: "Claude",
        native_key: Some(NativePasteKey::AltV),
        image_route: PasteRoute::Raw(NativePasteKey::AltV),
        file_route: PasteRoute::Path,
    },
    PasteProfile {
        agent: "codex",
        display_name: "Codex",
        native_key: Some(NativePasteKey::CtrlV),
        image_route: PasteRoute::Raw(NativePasteKey::CtrlV),
        file_route: PasteRoute::Path,
    },
    PasteProfile {
        agent: "agy",
        display_name: "Antigravity",
        native_key: Some(NativePasteKey::CtrlV),
        image_route: PasteRoute::Raw(NativePasteKey::CtrlV),
        file_route: PasteRoute::Path,
    },
    PasteProfile {
        agent: "opencode",
        display_name: "OpenCode",
        native_key: Some(NativePasteKey::CtrlV),
        image_route: PasteRoute::Raw(NativePasteKey::CtrlV),
        file_route: PasteRoute::Path,
    },
    PasteProfile {
        agent: "qwen",
        display_name: "Qwen",
        native_key: Some(NativePasteKey::AltV),
        image_route: PasteRoute::Raw(NativePasteKey::AltV),
        file_route: PasteRoute::Path,
    },
    PasteProfile {
        agent: "copilot",
        display_name: "Copilot",
        native_key: Some(NativePasteKey::CtrlV),
        image_route: PasteRoute::Raw(NativePasteKey::CtrlV),
        file_route: PasteRoute::Path,
    },
    PasteProfile {
        agent: "sigma",
        display_name: "Sigma",
        native_key: None,
        image_route: PasteRoute::Path,
        file_route: PasteRoute::Path,
    },
];

pub fn profile(agent: Option<&str>) -> Option<&'static PasteProfile> {
    let agent = agent?;
    PROFILES.iter().find(|profile| profile.agent == agent)
}

/// Text always keeps bracketed paste. A raw override needs a verified native key.
pub fn route(
    kind: ClipboardKind,
    agent: Option<&str>,
    overrides: &BTreeMap<String, PasteOverride>,
) -> PasteRoute {
    if kind == ClipboardKind::Text {
        return PasteRoute::Text;
    }
    let Some(profile) = profile(agent) else {
        return PasteRoute::Path;
    };
    match overrides.get(profile.agent) {
        Some(PasteOverride::Raw) => profile.native_key.map_or(PasteRoute::Path, PasteRoute::Raw),
        Some(PasteOverride::Path) => PasteRoute::Path,
        None => match kind {
            ClipboardKind::Image => profile.image_route,
            ClipboardKind::Files => profile.file_route,
            ClipboardKind::Text => PasteRoute::Text,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_lookup_contains_only_live_verified_agent_keys() {
        for (agent, display_name, native_key) in [
            ("claude", "Claude", Some(NativePasteKey::AltV)),
            ("codex", "Codex", Some(NativePasteKey::CtrlV)),
            ("agy", "Antigravity", Some(NativePasteKey::CtrlV)),
            ("opencode", "OpenCode", Some(NativePasteKey::CtrlV)),
            ("qwen", "Qwen", Some(NativePasteKey::AltV)),
            ("copilot", "Copilot", Some(NativePasteKey::CtrlV)),
            ("sigma", "Sigma", None),
        ] {
            let found = profile(Some(agent)).expect("verified profile");
            assert_eq!(found.display_name, display_name);
            assert_eq!(found.native_key, native_key);
        }
        for agent in [None, Some("gemini"), Some("unknown")] {
            assert_eq!(profile(agent), None, "agent {agent:?}");
        }
        assert_eq!(NativePasteKey::CtrlV.shortcut(), "Ctrl+V");
        assert_eq!(NativePasteKey::AltV.shortcut(), "Alt+V");
    }

    #[test]
    fn every_clipboard_kind_uses_each_profile_or_the_path_fallback() {
        let overrides = BTreeMap::new();
        for agent in [
            None,
            Some("claude"),
            Some("codex"),
            Some("agy"),
            Some("opencode"),
            Some("qwen"),
            Some("copilot"),
            Some("gemini"),
            Some("sigma"),
            Some("unknown"),
        ] {
            assert_eq!(
                route(ClipboardKind::Text, agent, &overrides),
                PasteRoute::Text,
                "text for {agent:?}"
            );
            assert_eq!(
                route(ClipboardKind::Files, agent, &overrides),
                PasteRoute::Path,
                "files for {agent:?}"
            );
            let expected = match agent {
                Some("claude" | "qwen") => PasteRoute::Raw(NativePasteKey::AltV),
                Some("codex" | "agy" | "opencode" | "copilot") => {
                    PasteRoute::Raw(NativePasteKey::CtrlV)
                }
                _ => PasteRoute::Path,
            };
            assert_eq!(
                route(ClipboardKind::Image, agent, &overrides),
                expected,
                "image for {agent:?}"
            );
        }
    }

    #[test]
    fn overrides_take_precedence_for_non_text_data_only() {
        for profile in PROFILES {
            for (setting, expected) in [
                (
                    PasteOverride::Raw,
                    profile.native_key.map_or(PasteRoute::Path, PasteRoute::Raw),
                ),
                (PasteOverride::Path, PasteRoute::Path),
            ] {
                let overrides = BTreeMap::from([(profile.agent.to_owned(), setting)]);
                for kind in [ClipboardKind::Image, ClipboardKind::Files] {
                    assert_eq!(route(kind, Some(profile.agent), &overrides), expected);
                }
                assert_eq!(
                    route(ClipboardKind::Text, Some(profile.agent), &overrides),
                    PasteRoute::Text
                );
            }
        }
    }

    #[test]
    fn raw_override_without_a_verified_key_keeps_path_fallback() {
        let overrides = BTreeMap::from([
            ("gemini".to_owned(), PasteOverride::Raw),
            ("sigma".to_owned(), PasteOverride::Raw),
            ("unknown".to_owned(), PasteOverride::Raw),
        ]);
        for agent in [None, Some("gemini"), Some("sigma"), Some("unknown")] {
            for kind in [ClipboardKind::Image, ClipboardKind::Files] {
                assert_eq!(route(kind, agent, &overrides), PasteRoute::Path);
            }
            assert_eq!(
                route(ClipboardKind::Text, agent, &overrides),
                PasteRoute::Text
            );
        }
        assert_eq!(
            route(ClipboardKind::Image, Some("codex"), &overrides),
            PasteRoute::Raw(NativePasteKey::CtrlV)
        );
    }
}
