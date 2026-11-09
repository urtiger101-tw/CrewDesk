//! Tests for `sidebar.rs`.
use super::super::canvas::{Hit, Pointer, hit_at};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use acme_core::Scene;

const SIDEBAR: [f32; 4] = [10.0, 64.0, 280.0, 680.0];
const SIDEBAR_BOTTOM: f32 = 64.0 + 680.0;

/// Draws with a fresh canvas and returns the scene and the registered hits.
fn run(zh: bool, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(zh));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh,
        hits: Vec::new(),
    };
    draw(&mut canvas);
    let hits = std::mem::take(&mut canvas.hits);
    (scene, hits)
}

fn actions(hits: &[Hit]) -> Vec<UiAction> {
    hits.iter().map(|h| h.action.clone()).collect()
}

/// Rect of the first hit registered with `action`.
fn rect_of(hits: &[Hit], action: &UiAction) -> [f32; 4] {
    hits.iter()
        .find(|h| &h.action == action)
        .map(|h| h.rect)
        .expect("action is registered")
}

fn center([x, y, w, h]: [f32; 4]) -> (f32, f32) {
    (x + w / 2.0, y + h / 2.0)
}

fn recent(id: &str, pending: bool) -> RecentModel {
    RecentModel {
        id: id.into(),
        title: format!("title {id}"),
        detail: "agent · project".into(),
        pending,
    }
}

fn group(key: &str, items: Vec<RecentModel>, expanded: bool) -> RecentGroup {
    RecentGroup {
        key: key.into(),
        expanded,
        items,
    }
}

fn pane(pane_id: u64, tab_id: u64, state: PaneState, focused: bool) -> PaneNode {
    PaneNode {
        pane_id,
        tab_id,
        title: format!("agent {pane_id}"),
        state,
        focused,
    }
}

fn tab(tab_id: u64, panes: Vec<PaneNode>, expanded: bool) -> TabNode {
    TabNode {
        tab_id,
        title: format!("tab {tab_id}"),
        state: Some(PaneState::Working),
        active: true,
        expanded,
        panes,
    }
}

fn workspace(workspace_id: u64, tabs: Vec<TabNode>, expanded: bool) -> WorkspaceNode {
    WorkspaceNode {
        workspace_id,
        name: format!("ws {workspace_id}"),
        active: workspace_id == 1,
        expanded,
        tabs,
    }
}

fn with_tree(tree: Vec<WorkspaceNode>) -> ChromeModel {
    ChromeModel {
        tree,
        ..Default::default()
    }
}

#[test]
fn workspace_row_registers_its_toggle_and_lower_sections() {
    let model = with_tree(vec![workspace(1, vec![tab(10, vec![], false)], true)]);
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::ToggleNode(NodeKey::Workspace(1))));
    for mode in ["even-horizontal", "even-vertical", "tiled"] {
        assert!(
            got.contains(&UiAction::Layout(mode)),
            "missing layout {mode}"
        );
    }
    assert!(got.contains(&UiAction::RefreshSessions));
    assert!(scene.validate().is_ok());
}

#[test]
fn tab_row_switches_while_its_chevron_toggles() {
    let model = with_tree(vec![workspace(
        1,
        vec![tab(10, vec![pane(5, 10, PaneState::Idle, false)], true)],
        true,
    )]);
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let row = rect_of(&hits, &UiAction::SwitchTab(10));
    let chevron = rect_of(&hits, &UiAction::ToggleNode(NodeKey::Tab(10)));
    assert_eq!(
        hit_at(&hits, center(chevron)).unwrap().action,
        UiAction::ToggleNode(NodeKey::Tab(10))
    );
    let right_edge = (row[0] + row[2] - 5.0, row[1] + row[3] / 2.0);
    assert_eq!(
        hit_at(&hits, right_edge).unwrap().action,
        UiAction::SwitchTab(10)
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn tab_without_panes_has_no_chevron() {
    let model = with_tree(vec![workspace(1, vec![tab(10, vec![], true)], true)]);
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::SwitchTab(10)));
    assert!(!got.contains(&UiAction::ToggleNode(NodeKey::Tab(10))));
}

#[test]
fn pane_row_focuses_and_close_button_sits_on_top() {
    let model = with_tree(vec![workspace(
        1,
        vec![tab(10, vec![pane(5, 10, PaneState::Blocked, true)], true)],
        true,
    )]);
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let focus = UiAction::FocusAgent {
        tab_id: 10,
        pane_id: 5,
    };
    let focus_rect = rect_of(&hits, &focus);
    let close_rect = rect_of(&hits, &UiAction::ClosePane(5));
    assert_eq!(
        hit_at(&hits, center(close_rect)).unwrap().action,
        UiAction::ClosePane(5),
        "close button is topmost"
    );
    let title_point = (focus_rect[0] + 20.0, focus_rect[1] + focus_rect[3] / 2.0);
    assert_eq!(hit_at(&hits, title_point).unwrap().action, focus);
    assert!(
        close_rect[0] >= focus_rect[0]
            && close_rect[0] + close_rect[2] <= focus_rect[0] + focus_rect[2]
            && close_rect[1] >= focus_rect[1]
            && close_rect[1] + close_rect[3] <= focus_rect[1] + focus_rect[3],
        "close button lies inside the pane row"
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn collapsed_workspace_hides_its_tabs_and_panes() {
    let model = with_tree(vec![workspace(
        1,
        vec![tab(10, vec![pane(5, 10, PaneState::Idle, false)], true)],
        false,
    )]);
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::ToggleNode(NodeKey::Workspace(1))));
    assert!(
        !got.contains(&UiAction::SwitchTab(10)),
        "tab of collapsed workspace"
    );
    assert!(
        !got.contains(&UiAction::ClosePane(5)),
        "pane of collapsed workspace"
    );
}

#[test]
fn collapsed_tab_hides_its_panes_but_keeps_its_row() {
    let model = with_tree(vec![workspace(
        1,
        vec![tab(10, vec![pane(5, 10, PaneState::Idle, false)], false)],
        true,
    )]);
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::SwitchTab(10)));
    assert!(got.contains(&UiAction::ToggleNode(NodeKey::Tab(10))));
    assert!(!got.iter().any(|a| matches!(a, UiAction::FocusAgent { .. })));
    assert!(!got.contains(&UiAction::ClosePane(5)));
}

#[test]
fn empty_tree_registers_no_tree_hits() {
    let (scene, hits) = run(true, |c| {
        sidebar(c, SIDEBAR, &ChromeModel::default());
    });
    let got = actions(&hits);
    assert!(!got.iter().any(|a| matches!(
        a,
        UiAction::ToggleNode(_) | UiAction::SwitchTab(_) | UiAction::ClosePane(_)
    )));
    assert!(got.contains(&UiAction::RefreshSessions));
    assert!(scene.validate().is_ok());
}

#[test]
fn recent_group_toggle_hides_items_when_collapsed() {
    let groups = vec![group(
        "crew",
        vec![recent("a", false), recent("b", false)],
        true,
    )];
    let model = ChromeModel {
        recent_groups: groups,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::ToggleNode(NodeKey::RecentGroup("crew".into()))));
    assert!(got.contains(&UiAction::Resume("a".into())));

    let collapsed = ChromeModel {
        recent_groups: vec![group("crew", vec![recent("a", false)], false)],
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &collapsed);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::ToggleNode(NodeKey::RecentGroup("crew".into()))));
    assert!(
        !got.contains(&UiAction::Resume("a".into())),
        "item of collapsed group"
    );
}

#[test]
fn pending_recent_item_is_not_clickable() {
    let model = ChromeModel {
        recent_groups: vec![group(
            "crew",
            vec![recent("p", true), recent("ok", false)],
            true,
        )],
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(
        !got.contains(&UiAction::Resume("p".into())),
        "pending row is not clickable"
    );
    assert!(got.contains(&UiAction::Resume("ok".into())));
}

#[test]
fn scrolled_out_recent_rows_register_nothing() {
    let items: Vec<RecentModel> = (0..12).map(|i| recent(&format!("r{i}"), false)).collect();
    let model = ChromeModel {
        recent_groups: vec![group("crew", items, true)],
        recent_scroll: 10_000.0,
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(
        !got.iter().any(|a| matches!(a, UiAction::Resume(_))),
        "every item scrolled out"
    );
    assert!(!got.contains(&UiAction::ToggleNode(NodeKey::RecentGroup("crew".into()))));
    assert!(scene.validate().is_ok());
}

#[test]
fn recent_rows_below_the_list_register_nothing() {
    let items: Vec<RecentModel> = (0..40).map(|i| recent(&format!("r{i}"), false)).collect();
    let model = ChromeModel {
        recent_groups: vec![group("crew", items, true)],
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::Resume("r0".into())));
    assert!(
        !got.contains(&UiAction::Resume("r39".into())),
        "row below the clip"
    );
    assert!(
        hits.iter()
            .all(|h| h.rect[1] + h.rect[3] <= SIDEBAR_BOTTOM + 0.01)
    );
}

#[test]
fn long_tree_is_clipped_above_the_lower_sections() {
    let tabs: Vec<TabNode> = (0..30).map(|i| tab(100 + i, vec![], true)).collect();
    let model = with_tree(vec![workspace(1, tabs, true)]);
    let mut metrics = SidebarMetrics::default();
    let (scene, hits) = run(false, |c| {
        metrics = sidebar(c, SIDEBAR, &model);
    });
    let tree_bottom = metrics.tree[1] + metrics.tree[3];
    let got = actions(&hits);
    assert!(got.contains(&UiAction::SwitchTab(100)));
    assert!(
        !got.contains(&UiAction::SwitchTab(129)),
        "tab below the tree area"
    );
    assert!(
        hits.iter()
            .filter(|h| matches!(h.action, UiAction::SwitchTab(_)))
            .all(|h| h.rect[1] + h.rect[3] <= tree_bottom + 0.01)
    );
    assert!(
        got.contains(&UiAction::Layout("tiled")),
        "layout stays reachable"
    );
    assert!(
        got.contains(&UiAction::RefreshSessions),
        "recent header stays reachable"
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn workspaces_are_flat_and_only_the_selected_tree_is_drawn() {
    let model = with_tree(vec![
        workspace(1, vec![tab(10, vec![], true)], true),
        workspace(2, vec![tab(20, vec![], true)], true),
    ]);
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let first = rect_of(&hits, &UiAction::SelectWorkspace(1));
    let second = rect_of(&hits, &UiAction::SelectWorkspace(2));
    assert_eq!(first[0], second[0]);
    assert_eq!(second[1] - first[1], WORKSPACE_H + ROW_GAP);
    let tab = rect_of(&hits, &UiAction::SwitchTab(10));
    assert!(
        tab[1] >= second[1] + second[3],
        "tree follows the flat workspace list"
    );
    assert!(
        !actions(&hits).contains(&UiAction::SwitchTab(20)),
        "inactive workspace stays flat even if previously expanded"
    );
    assert_eq!(
        hit_at(&hits, center(first)).unwrap().action,
        UiAction::SelectWorkspace(1)
    );
    let toggle = rect_of(&hits, &UiAction::ToggleNode(NodeKey::Workspace(1)));
    assert_eq!(
        hit_at(&hits, center(toggle)).unwrap().action,
        UiAction::ToggleNode(NodeKey::Workspace(1))
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn state_groups_keep_blocked_and_unknown_agents_selectable_in_order() {
    let states = [
        PaneState::Idle,
        PaneState::Working,
        PaneState::Blocked,
        PaneState::Done,
        PaneState::Unknown,
    ];
    let model = ChromeModel {
        agents: states
            .into_iter()
            .enumerate()
            .map(|(i, state)| AgentModel {
                pane_id: i as u64,
                tab_id: 10,
                title: format!("task {i}"),
                state,
                agent: Some("codex".into()),
                project: "CrewDesk".into(),
                observed_secs: 123,
            })
            .collect(),
        recent_collapsed: true,
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let y = |pane_id| {
        let action = UiAction::FocusAgent {
            tab_id: 10,
            pane_id,
        };
        let row = rect_of(&hits, &action);
        assert_eq!(hit_at(&hits, center(row)).unwrap().action, action);
        row[1]
    };
    assert!(y(3) < y(1) && y(1) < y(2) && y(2) < y(0) && y(0) < y(4));
    assert!(scene.commands().iter().any(|cmd| matches!(cmd, acme_core::DrawCommand::Text(text) if text.color == super::super::theme::to_color(theme::theme().colors.warning))), "Blocked uses attention ink");
    assert!(scene.validate().is_ok());
}

#[test]
fn scrolling_agents_reaches_the_last_row_without_moving_bottom_entries() {
    let model = ChromeModel {
        agents: (0..30)
            .map(|pane_id| AgentModel {
                pane_id,
                tab_id: 10,
                state: PaneState::Working,
                title: format!("task {pane_id}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut metrics = SidebarMetrics::default();
    let (_, initial) = run(false, |c| {
        metrics = sidebar(c, SIDEBAR, &model);
    });
    assert!(metrics.agent_max() > 0.0);
    let scrolled = ChromeModel {
        agent_scroll: metrics.agent_max(),
        ..model
    };
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &scrolled);
    });
    assert!(actions(&hits).contains(&UiAction::FocusAgent {
        tab_id: 10,
        pane_id: 29
    }));
    assert!(!actions(&hits).contains(&UiAction::FocusAgent {
        tab_id: 10,
        pane_id: 0
    }));
    for action in [
        UiAction::Layout("tiled"),
        UiAction::ToggleSnap,
        UiAction::OpenSettings,
        UiAction::OpenMachines,
    ] {
        assert_eq!(rect_of(&initial, &action), rect_of(&hits, &action));
        assert_eq!(
            hit_at(&hits, center(rect_of(&hits, &action)))
                .unwrap()
                .action,
            action
        );
    }
    assert!(scene.validate().is_ok());
}

#[test]
fn collapsing_recent_keeps_its_toggle_and_refresh_but_hides_groups() {
    let model = ChromeModel {
        recent_collapsed: true,
        recent_groups: vec![group("crew", vec![recent("a", false)], true)],
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    assert!(actions(&hits).contains(&UiAction::ToggleRecent));
    assert!(actions(&hits).contains(&UiAction::RefreshSessions));
    assert!(!actions(&hits).contains(&UiAction::Resume("a".into())));
    assert!(!actions(&hits).contains(&UiAction::ToggleNode(NodeKey::RecentGroup("crew".into()))));
    assert!(scene.validate().is_ok());
}

#[test]
fn bottom_entries_fit_smallest_window_and_do_not_overlap_list_hits() {
    for height in [0.0, 80.0, 140.0, 328.0, 688.0, 968.0] {
        let rect = [10.0, 64.0, 280.0, height];
        let model = ChromeModel {
            tree: vec![workspace(
                1,
                vec![tab(10, vec![pane(5, 10, PaneState::Blocked, true)], true)],
                true,
            )],
            agents: vec![AgentModel {
                pane_id: 5,
                tab_id: 10,
                state: PaneState::Blocked,
                ..Default::default()
            }],
            recent_groups: vec![group("crew", vec![recent("a", false)], true)],
            ..Default::default()
        };
        let (scene, hits) = run(false, |c| {
            sidebar(c, rect, &model);
        });
        assert!(scene.validate().is_ok(), "height {height}");
        for hit in &hits {
            assert!(
                fits(hit.rect, rect),
                "invisible hit at height {height}: {hit:?}"
            );
        }
        if height >= 328.0 {
            let layout = rect_of(&hits, &UiAction::Layout("tiled"));
            for action in [
                UiAction::ToggleSnap,
                UiAction::OpenSettings,
                UiAction::OpenMachines,
            ] {
                let button = rect_of(&hits, &action);
                assert_eq!(hit_at(&hits, center(button)).unwrap().action, action);
            }
            assert!(
                hits.iter()
                    .filter(|h| matches!(
                        h.action,
                        UiAction::SelectWorkspace(_)
                            | UiAction::SwitchTab(_)
                            | UiAction::FocusAgent { .. }
                            | UiAction::Resume(_)
                            | UiAction::ToggleRecent
                            | UiAction::RefreshSessions
                    ))
                    .all(|h| h.rect[1] + h.rect[3] <= layout[1]),
                "lists overlap footer at {height}"
            );
        }
    }
}

#[test]
fn scrolling_the_tree_reaches_its_last_rows_and_reports_metrics() {
    let tabs: Vec<TabNode> = (0..30).map(|i| tab(100 + i, vec![], true)).collect();
    let model = with_tree(vec![workspace(1, tabs, true)]);
    let mut metrics = SidebarMetrics::default();
    run(false, |c| metrics = sidebar(c, SIDEBAR, &model));
    assert!(
        metrics.tree_content > metrics.tree[3],
        "long tree overflows"
    );
    assert!(metrics.tree_max() > 0.0);
    let scrolled = ChromeModel {
        tree_scroll: metrics.tree_max(),
        ..model
    };
    let (scene, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &scrolled);
    });
    let got = actions(&hits);
    assert!(
        got.contains(&UiAction::SwitchTab(129)),
        "last tab reachable"
    );
    assert!(
        !got.contains(&UiAction::SwitchTab(100)),
        "first tab scrolled out"
    );
    assert!(got.contains(&UiAction::Layout("tiled")), "layout stays put");
    assert!(scene.validate().is_ok());
}
