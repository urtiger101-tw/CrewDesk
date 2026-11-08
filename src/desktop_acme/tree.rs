//! Builds the sidebar tree (workspace ▸ tab ▸ pane) and the project-grouped recent list
//! from daemon state. Pure functions so grouping and collapse rules are unit tested.
use super::model::{NodeKey, PaneNode, RecentGroup, RecentModel, TabNode, WorkspaceNode};
use crate::desktop_model::{AgentRow, RecentRow};
use crate::desktop_protocol::GridFrame;
use std::collections::{BTreeSet, HashSet};

/// Most recent sessions shown across all groups.
pub const RECENT_LIMIT: usize = 24;

/// Workspace ▸ tab ▸ pane. Panes are listed only under the tab they belong to; the
/// daemon reports panes for the active tab only, so other tabs have no children.
pub fn workspaces(
    frame: Option<&GridFrame>,
    agents: &[AgentRow],
    collapsed: &BTreeSet<NodeKey>,
) -> Vec<WorkspaceNode> {
    let Some(f) = frame else {
        return Vec::new();
    };
    f.workspaces
        .iter()
        .map(|w| WorkspaceNode {
            workspace_id: w.workspace_id,
            name: w.name.clone(),
            active: f.active_workspace == Some(w.workspace_id),
            expanded: !collapsed.contains(&NodeKey::Workspace(w.workspace_id)),
            tabs: f
                .tabs
                .iter()
                .filter(|t| t.workspace_id == w.workspace_id)
                .map(|t| TabNode {
                    tab_id: t.tab_id,
                    title: t.title.clone(),
                    state: t.state,
                    active: f.active_tab == Some(t.tab_id),
                    expanded: !collapsed.contains(&NodeKey::Tab(t.tab_id)),
                    panes: agents
                        .iter()
                        .filter(|a| a.tab_id == t.tab_id)
                        .map(|a| PaneNode {
                            pane_id: a.pane_id,
                            tab_id: a.tab_id,
                            title: a.title.clone(),
                            state: a.state,
                            focused: f.active_pane == Some(a.pane_id),
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect()
}

/// Group key for sessions without a project. It cannot collide with a real project
/// name (project names never start with a control character) and does not change with
/// the language, so a collapsed group stays collapsed.
pub const NO_PROJECT: &str = "\u{1}no-project";

/// Group label for a session without a project.
pub fn no_project(zh: bool) -> &'static str {
    if zh {
        "（無專案）"
    } else {
        "(no project)"
    }
}

/// What a group header shows for `key`.
pub fn group_label(key: &str, zh: bool) -> &str {
    if key == NO_PROJECT {
        no_project(zh)
    } else {
        key
    }
}

/// Recent sessions grouped by project, groups in order of their newest session.
pub fn recent_groups(
    recent: &[RecentRow],
    pending: &HashSet<String>,
    collapsed: &BTreeSet<NodeKey>,
) -> Vec<RecentGroup> {
    let mut groups: Vec<RecentGroup> = Vec::new();
    for r in recent.iter().take(RECENT_LIMIT) {
        let key = if r.project.trim().is_empty() {
            NO_PROJECT.to_owned()
        } else {
            r.project.clone()
        };
        let item = RecentModel {
            id: r.id.clone(),
            title: r.title.clone(),
            detail: r.agent.clone(),
            pending: pending.contains(&r.id) || r.resume_unavailable.is_some(),
        };
        match groups.iter_mut().find(|g| g.key == key) {
            Some(group) => group.items.push(item),
            None => groups.push(RecentGroup {
                expanded: !collapsed.contains(&NodeKey::RecentGroup(key.clone())),
                key,
                items: vec![item],
            }),
        }
    }
    groups
}

/// Flip one node between expanded and collapsed.
pub fn toggle(collapsed: &mut BTreeSet<NodeKey>, key: NodeKey) {
    if !collapsed.remove(&key) {
        collapsed.insert(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_protocol::{PaneState, TabMeta, WorkspaceMeta};

    fn row(id: &str, project: &str) -> RecentRow {
        RecentRow {
            id: id.into(),
            title: format!("t {id}"),
            agent: "claude".into(),
            project: project.into(),
            activity: String::new(),
            activity_at: None,
            activity_source: crate::desktop_sessions::ActivitySource::RecordTimestamp,
            message_count: None,
            resume_unavailable: None,
            stale: false,
            generic_title: false,
        }
    }

    #[test]
    fn recent_sessions_group_by_project_in_recency_order() {
        let rows = [
            row("a", "crew"),
            row("b", "acme"),
            row("c", "crew"),
            row("d", ""),
        ];
        let pending: HashSet<String> = ["c".to_owned()].into();
        let groups = recent_groups(&rows, &pending, &BTreeSet::new());
        let keys: Vec<_> = groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, ["crew", "acme", NO_PROJECT]);
        assert_eq!(group_label(NO_PROJECT, false), "(no project)");
        assert_eq!(group_label(NO_PROJECT, true), "（無專案）");
        assert_eq!(group_label("crew", true), "crew");
        assert_eq!(groups[0].items.len(), 2);
        assert!(groups[0].items[1].pending);
        assert!(groups.iter().all(|g| g.expanded));

        let mut collapsed = BTreeSet::new();
        toggle(&mut collapsed, NodeKey::RecentGroup("crew".into()));
        let groups = recent_groups(&rows, &pending, &collapsed);
        assert!(!groups[0].expanded);
        toggle(&mut collapsed, NodeKey::RecentGroup("crew".into()));
        assert!(collapsed.is_empty());
    }

    #[test]
    fn workspace_tree_nests_tabs_and_active_tab_panes() {
        let mut frame = super::super::snapshot::sample_frame();
        frame.workspaces = vec![
            WorkspaceMeta {
                workspace_id: 1,
                name: "main".into(),
            },
            WorkspaceMeta {
                workspace_id: 2,
                name: "side".into(),
            },
        ];
        frame.tabs = vec![
            TabMeta {
                tab_id: 10,
                workspace_id: 1,
                title: "build".into(),
                state: Some(PaneState::Working),
            },
            TabMeta {
                tab_id: 11,
                workspace_id: 1,
                title: "docs".into(),
                state: None,
            },
            TabMeta {
                tab_id: 20,
                workspace_id: 2,
                title: "other".into(),
                state: None,
            },
        ];
        frame.active_workspace = Some(1);
        frame.active_tab = Some(10);
        frame.active_pane = Some(5);
        let agents = [
            AgentRow {
                pane_id: 5,
                title: "claude".into(),
                state: PaneState::Blocked,
                tab_id: 10,
            },
            AgentRow {
                pane_id: 6,
                title: "agy".into(),
                state: PaneState::Idle,
                tab_id: 10,
            },
        ];
        let mut collapsed = BTreeSet::new();
        collapsed.insert(NodeKey::Workspace(2));
        let tree = workspaces(Some(&frame), &agents, &collapsed);
        assert_eq!(tree.len(), 2);
        assert!(tree[0].active && tree[0].expanded);
        assert!(!tree[1].expanded);
        assert_eq!(tree[0].tabs.len(), 2);
        assert!(tree[0].tabs[0].active);
        assert_eq!(tree[0].tabs[0].panes.len(), 2);
        assert!(tree[0].tabs[0].panes[0].focused);
        assert!(tree[0].tabs[1].panes.is_empty());
        assert_eq!(tree[1].tabs[0].tab_id, 20);
        assert!(workspaces(None, &agents, &collapsed).is_empty());
    }
}
