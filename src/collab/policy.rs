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
    a.is_empty() || b.is_empty() || prefix_of(a, b) || prefix_of(b, a)
}

fn scope_root(scope: &str) -> &str {
    let cut = scope.find(['*', '?', '[']).unwrap_or(scope.len());
    scope[..cut].trim_end_matches('/')
}

fn prefix_of(short: &str, long: &str) -> bool {
    long == short
        || long
            .strip_prefix(short)
            .is_some_and(|rest| rest.starts_with('/'))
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
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "-----BEGIN",
    ];
    MARKERS.iter().any(|m| text.contains(m))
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
