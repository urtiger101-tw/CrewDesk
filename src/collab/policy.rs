//! Policy Engine: who may do what. Identity comes from the daemon, never from a name argument.
use super::schema::{HUMAN, SYSTEM_SENDER, Task};
use crate::api::ApiError;

/// The resolved caller of one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caller {
    /// No pane identity: the human's own shell or the desktop GUI.
    Human,
    /// A pane whose live reported agent name was verified by the daemon.
    Agent(String),
    /// A pane without a live named agent. May read, never act.
    Pane,
}

impl Caller {
    /// The verified agent id, or `forbidden`.
    pub fn agent(&self) -> Result<&str, ApiError> {
        match self {
            Self::Agent(name) => Ok(name),
            _ => Err(forbidden(
                "this call must come from a pane with a live reported agent",
            )),
        }
    }

    pub fn require_human(&self) -> Result<(), ApiError> {
        match self {
            Self::Human => Ok(()),
            _ => Err(forbidden(
                "human control is not accepted from an agent pane",
            )),
        }
    }

    /// Creating tasks is allowed for the human and for verified agents (A assigns B).
    pub fn creator(&self) -> Result<String, ApiError> {
        match self {
            Self::Human => Ok(HUMAN.into()),
            Self::Agent(name) => Ok(name.clone()),
            Self::Pane => Err(forbidden("unnamed panes cannot create tasks")),
        }
    }
}

pub fn forbidden(message: &str) -> ApiError {
    ApiError::new("forbidden", message)
}

/// Names that no agent may take.
pub fn reserved_agent_id(id: &str) -> bool {
    matches!(id, SYSTEM_SENDER | HUMAN)
}

/// Two scope sets conflict when any pattern is a path prefix of the other.
/// `src/collab/**` and `src/collab/store.rs` conflict; `docs/**` and `src/**` do not.
pub fn scopes_conflict(a: &[String], b: &[String]) -> bool {
    a.iter().any(|x| b.iter().any(|y| scope_overlap(x, y)))
}

fn scope_overlap(a: &str, b: &str) -> bool {
    let a = scope_root(a);
    let b = scope_root(b);
    a.is_empty() || b.is_empty() || a.starts_with(&b) || b.starts_with(&a)
}

/// Whole path segments before the first wildcard segment, normalised: empty and `.`
/// segments dropped, ASCII-lowercased. `src/foo*` has the root `["src"]`.
fn scope_root(scope: &str) -> Vec<String> {
    scope
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .take_while(|s| !s.contains(['*', '?', '[']))
        .map(|s| s.to_ascii_lowercase())
        .collect()
}

/// A write scope must be a relative `/` path without `..`.
pub fn valid_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope.len() <= 256
        && !scope.starts_with('/')
        && !scope.contains(['\\', ':', '\0'])
        && scope.split('/').all(|p| p != "..")
}

/// Reject text that looks like a credential so it never reaches the store or events.
pub fn looks_secret(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "-----BEGIN",
    ];
    sk_key_like(text) || MARKERS.iter().any(|m| text.contains(m))
}

/// True when `sk-` starts a token (start of text, or after a non-alphanumeric char) and is
/// followed by at least 20 chars of `[A-Za-z0-9_-]`. Plain words like `task-store` or
/// `disk-usage` do not match.
pub(crate) fn sk_key_like(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices("sk-").any(|(i, _)| {
        (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes[i + 3..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-')
                .count()
                >= 20
    })
}

/// The active task set that `task` must not overlap.
pub fn conflicts_with_active<'a>(task: &Task, mut others: impl Iterator<Item = &'a Task>) -> bool {
    !task.spec.write_scopes.is_empty()
        && others.any(|o| {
            o.task_id != task.task_id
                && o.status.active()
                && scopes_conflict(&task.spec.write_scopes, &o.spec.write_scopes)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Write-scope overlap ignores case and redundant segments, but requires
        /// a whole path-component match (fd2afb0).
        #[test]
        fn prop_collab_scope_conflicts_follow_normalized_components(
            dir in "[a-z]{1,12}",
            child in "[a-z]{1,12}",
        ) {
            let covered = format!("src//{}/./**", dir.to_uppercase());
            let descendant = format!("src/{dir}/{child}.rs");
            let neighbor = format!("src/{dir}2/{child}.rs");
            prop_assert!(scope_overlap(&covered, &descendant));
            prop_assert!(scope_overlap(&descendant, &covered));
            prop_assert!(!scope_overlap(&covered, &neighbor));
        }

        /// The key-shaped marker must start a token and have enough key-shaped
        /// characters. Normal hyphenated words are accepted (fd2afb0).
        #[test]
        fn prop_collab_secret_marker_requires_token_and_length(
            word in "[a-z]{1,10}",
            short in "[a-z0-9_-]{0,19}",
            long in "[a-z0-9_-]{20,32}",
        ) {
            let embedded = format!("{word}sk-{long}");
            let short_token = format!("{word} sk-{short}.");
            let long_token = format!("{word} sk-{long}.");
            prop_assert!(!sk_key_like(&embedded));
            prop_assert!(!sk_key_like(&short_token));
            prop_assert!(sk_key_like(&long_token));
        }
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn scope_conflicts_are_prefix_based() {
        assert!(scopes_conflict(
            &s(&["src/collab/**"]),
            &s(&["src/collab/store.rs"])
        ));
        assert!(!scopes_conflict(&s(&["docs/**"]), &s(&["src/**"])));
        assert!(!scopes_conflict(&s(&["src/a"]), &s(&["src/ab"])));
        assert!(scopes_conflict(&s(&["**"]), &s(&["anything"])));
    }

    #[test]
    fn scope_conflicts_normalise_and_respect_partial_segments() {
        assert!(scopes_conflict(&s(&["src/foo*"]), &s(&["src/foobar.rs"])));
        assert!(scopes_conflict(&s(&["./src/**"]), &s(&["src/a.rs"])));
        assert!(scopes_conflict(&s(&["src//a"]), &s(&["src/a"])));
        assert!(scopes_conflict(&s(&["SRC/a"]), &s(&["src/a"])));
        assert!(!scopes_conflict(&s(&["src/a"]), &s(&["src/ab"])));
    }

    #[test]
    fn sk_marker_needs_key_shape() {
        for ok in ["task-store", "disk-usage", "risk-based", "sk-short"] {
            assert!(!looks_secret(ok), "{ok}");
        }
        let long = "a".repeat(24);
        assert!(looks_secret(&format!("sk-proj-{long}")));
        assert!(looks_secret(&format!("key=sk-ant-{long}")));
        // `-` is a token boundary, so an embedded key-shaped token is flagged (safe choice).
        assert!(looks_secret(&format!("task-sk-{long}")));
    }

    #[test]
    fn caller_rules() {
        assert!(Caller::Agent("a".into()).require_human().is_err());
        assert!(Caller::Pane.creator().is_err());
        assert!(Caller::Human.agent().is_err());
        assert!(reserved_agent_id("crewdesk"));
        assert!(looks_secret("token ghp_abc"));
        assert!(!valid_scope("../etc"));
        assert!(valid_scope("src/**"));
    }
}
