//! Tests for `sidebar.rs`.
use super::super::canvas::{Canvas, Hit, Pointer, UiAction, hit_at};
use super::super::chrome::{CONTROL_H, ROW_GAP, SECTION_GAP, SIDEBAR_PAD, WORKSPACE_H, fits};
use super::super::model::{
    AgentModel, ChromeModel, NodeKey, PaneNode, RecentGroup, RecentModel, SidebarMode, TabNode,
    WorkspaceNode,
};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::agents::{agent_row, ordered_agents, state_text};
use super::rail::{RAIL_BTN, RailFit, rail_fit, rail_more_tooltip_text, rail_tooltip_text};
use super::*;
use crate::desktop_protocol::PaneState;
use acme_core::{DrawCommand, Scene};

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
        tab_id: None,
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
fn crewdesk_session_row_switches_to_its_live_tab() {
    let mut tab = recent("crewdesk-tab-42", false);
    tab.tab_id = Some(42);
    let model = ChromeModel {
        recent_groups: vec![group("crewdesk", vec![tab], true)],
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let got = actions(&hits);
    assert!(got.contains(&UiAction::SwitchTab(42)));
    assert!(!got.iter().any(|a| matches!(a, UiAction::Resume(_))));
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
                subagents_running: 0,
                focused: false,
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
    // Blocked leads, then Done, Working and Idle (with Unknown).
    assert!(y(2) < y(3) && y(3) < y(1) && y(1) < y(0) && y(0) < y(4));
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

#[test]
fn compact_720x440_sidebar_places_settings_and_add_machine_side_by_side() {
    const COMPACT_SIDEBAR: [f32; 4] = [10.0, 40.0, 280.0, 352.0];
    for zh in [false, true] {
        let (scene, hits) = run(zh, |c| {
            sidebar(c, COMPACT_SIDEBAR, &ChromeModel::default());
        });
        assert!(scene.validate().is_ok());
        let settings = rect_of(&hits, &UiAction::OpenSettings);
        let add_machine = rect_of(&hits, &UiAction::OpenMachines);
        assert_eq!(
            settings[1], add_machine[1],
            "Settings and Add machine are on the same vertical line (side-by-side)"
        );
        assert_eq!(settings[3], CONTROL_H);
        assert_eq!(add_machine[3], CONTROL_H);
        assert!(
            settings[0] < add_machine[0],
            "Settings is on the left, Add machine is on the right"
        );
        assert!(
            settings[0] + settings[2] <= add_machine[0],
            "Buttons do not overlap horizontally"
        );
        assert!(
            add_machine[0] + add_machine[2] <= COMPACT_SIDEBAR[0] + COMPACT_SIDEBAR[2],
            "Footer buttons fit within sidebar width"
        );
        assert!(
            settings[1] + settings[3] <= COMPACT_SIDEBAR[1] + COMPACT_SIDEBAR[3],
            "Footer buttons fit within sidebar height"
        );
        assert_eq!(
            hit_at(&hits, center(settings)).unwrap().action,
            UiAction::OpenSettings
        );
        assert_eq!(
            hit_at(&hits, center(add_machine)).unwrap().action,
            UiAction::OpenMachines
        );
    }
}

#[test]
fn recent_empty_state_shows_bilingual_guidance_and_no_clickable_items() {
    const COMPACT_SIDEBAR: [f32; 4] = [10.0, 40.0, 280.0, 352.0];
    let (en_scene, en_hits) = run(false, |c| {
        sidebar(c, COMPACT_SIDEBAR, &ChromeModel::default());
    });
    assert!(en_scene.validate().is_ok());
    assert!(
        !en_hits
            .iter()
            .any(|h| matches!(h.action, UiAction::Resume(_))),
        "No resume action when recent list is empty"
    );
    assert!(actions(&en_hits).contains(&UiAction::ToggleRecent));
    assert!(actions(&en_hits).contains(&UiAction::RefreshSessions));
    let en_recent_header = rect_of(&en_hits, &UiAction::ToggleRecent);
    let en_has_guidance = en_scene.commands().iter().any(|cmd| {
        matches!(
            cmd,
            acme_core::DrawCommand::Text(t) if t.origin.y.get() > en_recent_header[1] + en_recent_header[3]
        )
    });
    assert!(
        en_has_guidance,
        "English empty-state guidance drawn in recent list"
    );

    let (zh_scene, zh_hits) = run(true, |c| {
        sidebar(c, COMPACT_SIDEBAR, &ChromeModel::default());
    });
    assert!(zh_scene.validate().is_ok());
    assert!(
        !zh_hits
            .iter()
            .any(|h| matches!(h.action, UiAction::Resume(_))),
        "No resume action in zh-TW when recent list is empty"
    );
    let zh_recent_header = rect_of(&zh_hits, &UiAction::ToggleRecent);
    let zh_has_guidance = zh_scene.commands().iter().any(|cmd| {
        matches!(
            cmd,
            acme_core::DrawCommand::Text(t) if t.origin.y.get() > zh_recent_header[1] + zh_recent_header[3]
        )
    });
    assert!(
        zh_has_guidance,
        "zh-TW empty-state guidance drawn in recent list"
    );
}

#[test]
fn compact_720x440_sidebar_populated_lists_scroll_and_clip_cleanly() {
    const COMPACT_SIDEBAR: [f32; 4] = [10.0, 40.0, 280.0, 352.0];
    let workspaces = (1..=5)
        .map(|ws_id| {
            workspace(
                ws_id,
                vec![tab(
                    ws_id * 10,
                    vec![pane(ws_id, ws_id * 10, PaneState::Working, false)],
                    true,
                )],
                ws_id == 1,
            )
        })
        .collect();
    let agents = (0..8)
        .map(|pane_id| AgentModel {
            pane_id,
            tab_id: 10,
            title: format!("agent-task-{pane_id}"),
            state: PaneState::Working,
            agent: Some("claude".into()),
            project: "CrewDesk".into(),
            observed_secs: 60,
            subagents_running: 0,
            focused: false,
        })
        .collect();
    let recent_groups = vec![
        group(
            "crew",
            (0..5)
                .map(|i| recent(&format!("item-{i}"), false))
                .collect(),
            true,
        ),
        group(
            "other",
            (5..10)
                .map(|i| recent(&format!("item-{i}"), false))
                .collect(),
            true,
        ),
    ];
    let model = ChromeModel {
        tree: workspaces,
        agents,
        recent_groups,
        ..Default::default()
    };
    let mut metrics = SidebarMetrics::default();
    let (_, initial_hits) = run(false, |c| {
        metrics = sidebar(c, COMPACT_SIDEBAR, &model);
    });
    assert!(metrics.tree_max() > 0.0, "Tree overflows compact sidebar");
    assert!(metrics.agent_max() > 0.0, "Agents overflow compact sidebar");
    assert!(
        metrics.recent_max() > 0.0,
        "Recent overflows compact sidebar"
    );

    // Scroll agents to max offset
    let scrolled_agents = ChromeModel {
        agent_scroll: metrics.agent_max(),
        ..model.clone()
    };
    let (_, agent_hits) = run(false, |c| {
        sidebar(c, COMPACT_SIDEBAR, &scrolled_agents);
    });
    assert!(
        actions(&agent_hits).contains(&UiAction::FocusAgent {
            tab_id: 10,
            pane_id: 7,
        }),
        "Last agent reachable after scrolling"
    );

    // Ensure footer stays pinned and unaffected by scrolling
    let layout = rect_of(&initial_hits, &UiAction::Layout("tiled"));
    for hits in [&initial_hits, &agent_hits] {
        for hit in hits {
            if matches!(
                hit.action,
                UiAction::SelectWorkspace(_)
                    | UiAction::SwitchTab(_)
                    | UiAction::FocusAgent { .. }
                    | UiAction::Resume(_)
                    | UiAction::ToggleRecent
                    | UiAction::RefreshSessions
            ) {
                assert!(
                    hit.rect[1] + hit.rect[3] <= layout[1] + 0.01,
                    "List item must never overlap footer buttons: hit={:?}, layout_top={}",
                    hit.rect,
                    layout[1]
                );
            }
        }
    }
}

#[test]
fn compact_720x440_sidebar_agent_capacity_and_four_row_limitation() {
    const COMPACT_SIDEBAR: [f32; 4] = [10.0, 40.0, 280.0, 352.0];
    let model = ChromeModel {
        tree: vec![workspace(1, vec![tab(10, vec![], true)], true)],
        agents: (0..4)
            .map(|id| AgentModel {
                pane_id: id,
                tab_id: 10,
                title: format!("agent-{id}"),
                state: PaneState::Working,
                agent: Some("codex".into()),
                project: "CrewDesk".into(),
                observed_secs: 30,
                subagents_running: 0,
                focused: false,
            })
            .collect(),
        recent_groups: vec![group("crew", vec![recent("r1", false)], true)],
        ..Default::default()
    };
    let mut metrics = SidebarMetrics::default();
    let (_, hits) = run(false, |c| {
        metrics = sidebar(c, COMPACT_SIDEBAR, &model);
    });
    let got = actions(&hits);
    let visible_agent_rows = (0..4)
        .filter(|&id| {
            got.contains(&UiAction::FocusAgent {
                tab_id: 10,
                pane_id: id,
            })
        })
        .count();

    // In a 3-section layout within 720x440 (352px height), 4 agent rows (202px alone)
    // cannot be visible simultaneously alongside tree and recent sections.
    assert!(
        visible_agent_rows < 4,
        "Confirmed limitation: 3-section layout in 720x440 fits only 1-2 visible agent rows simultaneously (got {visible_agent_rows})"
    );
    assert!(
        metrics.agent_max() > 0.0,
        "Agent scroll is required to reach all 4 rows"
    );

    // Scrolled to max: the 4th agent row is accessible
    let scrolled = ChromeModel {
        agent_scroll: metrics.agent_max(),
        ..model
    };
    let (_, scrolled_hits) = run(false, |c| {
        sidebar(c, COMPACT_SIDEBAR, &scrolled);
    });
    assert!(actions(&scrolled_hits).contains(&UiAction::FocusAgent {
        tab_id: 10,
        pane_id: 3,
    }));
}

#[test]
fn working_parent_with_running_subagents_reports_count() {
    let agent = AgentModel {
        state: PaneState::Working,
        subagents_running: 1,
        ..Default::default()
    };
    assert_eq!(state_text(false, &agent), "● Working · 1 sub");
    assert_eq!(state_text(true, &agent), "● 工作中 · 1 子代理");
    let plain = AgentModel {
        state: PaneState::Working,
        ..Default::default()
    };
    assert_eq!(state_text(false, &plain), "● Working");
}

fn rail_agent(pane: u64, name: Option<&str>, state: PaneState) -> AgentModel {
    AgentModel {
        pane_id: pane,
        tab_id: 10 + pane,
        agent: name.map(Into::into),
        state,
        ..Default::default()
    }
}

const RAIL: [f32; 4] = [10.0, 40.0, 52.0, 600.0];

fn rail_model() -> ChromeModel {
    ChromeModel {
        sidebar_mode: SidebarMode::Rail,
        agents: vec![
            rail_agent(1, Some("claude"), PaneState::Working),
            rail_agent(2, Some("codex"), PaneState::Done),
            rail_agent(3, None, PaneState::Idle),
            rail_agent(4, Some("gemini"), PaneState::Blocked),
        ],
        ..Default::default()
    }
}

/// Heights at which `text` is drawn, found by the shapes of its glyphs.
fn text_origins(scene: &Scene, spec: TextSpec, zh: bool, text: &str) -> Vec<f32> {
    let (reference, _) = run(zh, |c| {
        c.label(
            [0.0, 0.0, 260.0, 16.0],
            text,
            spec,
            c.theme.colors.foreground,
        );
    });
    let glyphs = |scene: &Scene| {
        scene
            .commands()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCommand::Text(t) => Some((
                    t.glyphs
                        .iter()
                        .map(|g| (g.width.to_bits(), g.height.to_bits()))
                        .collect::<Vec<_>>(),
                    t.origin.y.get(),
                )),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let wanted = glyphs(&reference).remove(0).0;
    glyphs(scene)
        .into_iter()
        .filter(|(shape, _)| *shape == wanted)
        .map(|(_, y)| y)
        .collect()
}

#[test]
fn blocked_agents_lead_the_sidebar_under_their_own_heading() {
    for zh in [false, true] {
        let heading = if zh { "需要你  1" } else { "Needs you  1" };
        let mut model = rail_model();
        model.sidebar_mode = SidebarMode::Expanded;
        let area = [10.0, 40.0, 280.0, 900.0];
        let (scene, hits) = run(zh, |c| {
            sidebar(c, area, &model);
        });
        let header = TextSpec::ui(HEADER_SIZE).bold();
        let ys = text_origins(&scene, header, zh, heading);
        assert_eq!(ys.len(), 1, "zh={zh}");
        let first = hits
            .iter()
            .find(|h| matches!(h.action, UiAction::FocusAgent { .. }))
            .unwrap();
        assert_eq!(first.action, focus(4), "the blocked agent comes first");
        assert!(ys[0] < first.rect[1], "under its heading");
        // With nobody waiting the group takes no room.
        model.agents.retain(|a| a.state != PaneState::Blocked);
        let (scene, _) = run(zh, |c| {
            sidebar(c, area, &model);
        });
        let empty = if zh { "需要你  0" } else { "Needs you  0" };
        assert!(text_origins(&scene, header, zh, empty).is_empty());
    }
}

#[test]
fn tree_pane_chips_speak_the_interface_language() {
    for (state, zh_word, en_word) in [
        (PaneState::Blocked, "需要你", "blocked"),
        (PaneState::Working, "進行中", "working"),
        (PaneState::Idle, "閒置", "idle"),
    ] {
        let model = with_tree(vec![workspace(
            1,
            vec![tab(10, vec![pane(5, 10, state, false)], true)],
            true,
        )]);
        let chip = TextSpec::ui(TINY_SIZE + 1.0);
        for (zh, word) in [(false, en_word), (true, zh_word)] {
            let (scene, _) = run(zh, |c| {
                sidebar(c, SIDEBAR, &model);
            });
            assert_eq!(text_origins(&scene, chip, zh, word).len(), 1, "{word}");
        }
    }
}

fn focus(pane: u64) -> UiAction {
    UiAction::FocusAgent {
        tab_id: 10 + pane,
        pane_id: pane,
    }
}

fn contains_rect(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0]
        && inner[1] >= outer[1]
        && inner[0] + inner[2] <= outer[0] + outer[2]
        && inner[1] + inner[3] <= outer[1] + outer[3]
}

#[test]
fn rail_orders_agents_like_the_sidebar_and_hit_tests_each_icon() {
    let model = rail_model();
    let (scene, hits) = run(false, |c| rail(c, RAIL, &model));
    assert!(scene.validate().is_ok());
    // Needs you (Blocked), then Done, Working and Idle.
    let order: Vec<u64> = ordered_agents(&model).iter().map(|a| a.pane_id).collect();
    assert_eq!(order, [4, 2, 1, 3]);
    let focus_hits: Vec<&Hit> = hits
        .iter()
        .filter(|h| matches!(h.action, UiAction::FocusAgent { .. }))
        .collect();
    assert_eq!(focus_hits.len(), 4);
    for (hit, pane) in focus_hits.iter().zip(order) {
        assert_eq!(hit.action, focus(pane));
        assert_eq!(hit.rect[2], RAIL_BTN);
        assert_eq!(hit.rect[3], RAIL_BTN);
        assert_eq!(
            hit_at(&hits, center(hit.rect)).unwrap().action,
            focus(pane),
            "click lands on its own agent"
        );
        assert!(contains_rect(RAIL, hit.rect), "inside the rail panel");
    }
    let expand = rect_of(&hits, &UiAction::SetSidebar(SidebarMode::Expanded));
    let settings = rect_of(&hits, &UiAction::OpenSettings);
    assert_eq!(expand[1], RAIL[1] + SIDEBAR_PAD);
    assert_eq!(settings[1] + settings[3], RAIL[1] + RAIL[3] - SIDEBAR_PAD);
    assert_eq!(
        hit_at(&hits, center(expand)).unwrap().action,
        UiAction::SetSidebar(SidebarMode::Expanded)
    );
    assert_eq!(
        hit_at(&hits, center(settings)).unwrap().action,
        UiAction::OpenSettings
    );
    assert!(
        !actions(&hits).iter().any(|a| matches!(
            a,
            UiAction::Layout(_) | UiAction::Resume(_) | UiAction::OpenMachines
        )),
        "no layouts, recent or machines in the rail"
    );
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Overflow uses one available rail slot and counts every hidden agent
    /// (417f6b3).
    #[test]
    fn prop_sidebar_rail_overflow_fits_inside_its_height(
        height in 0u16..650,
        agents in 0usize..55,
    ) {
        let height = f32::from(height);
        let fit = rail_fit(height, agents);
        let slots = fit.shown + usize::from(fit.more != 0);
        if slots > 0 {
            prop_assert!(slots as f32 * (RAIL_BTN + ROW_GAP) - ROW_GAP <= height);
            prop_assert_eq!(fit.shown + fit.more, agents);
        } else if agents > 0 {
            prop_assert!(height < RAIL_BTN);
        }
        if fit.more > 0 {
            prop_assert!((slots + 1) as f32 * (RAIL_BTN + ROW_GAP) - ROW_GAP > height);
        }
    }
}

#[test]
fn rail_overflow_shows_what_fits_plus_a_more_chip() {
    // Pure fit: slots of 28 + gap 6.
    assert_eq!(rail_fit(0.0, 0), RailFit { shown: 0, more: 0 });
    assert_eq!(
        rail_fit(0.0, 2),
        RailFit { shown: 0, more: 0 },
        "no slot, no chip"
    );
    assert_eq!(rail_fit(28.0, 1), RailFit { shown: 1, more: 0 });
    assert_eq!(rail_fit(28.0, 2), RailFit { shown: 0, more: 2 });
    assert_eq!(rail_fit(34.0 * 3.0 - 6.0, 3), RailFit { shown: 3, more: 0 });
    assert_eq!(rail_fit(34.0 * 3.0 - 6.0, 5), RailFit { shown: 2, more: 3 });

    let mut model = rail_model();
    model.agents = (1..=30)
        .map(|i| rail_agent(i, Some("claude"), PaneState::Working))
        .collect();
    let (scene, hits) = run(false, |c| rail(c, [10.0, 40.0, 52.0, 300.0], &model));
    assert!(scene.validate().is_ok());
    let shown = actions(&hits)
        .iter()
        .filter(|a| matches!(a, UiAction::FocusAgent { .. }))
        .count();
    let list_h = 300.0 - 2.0 * SIDEBAR_PAD - 2.0 * (RAIL_BTN + SECTION_GAP);
    let expected = rail_fit(list_h, 30);
    assert_eq!(shown, expected.shown);
    assert_eq!(shown + expected.more, 30);
    assert!(expected.more > 0 && shown > 0);
    // The chip is a ghost button that expands the sidebar; it sits below the last icon
    // and above Settings.
    let chips: Vec<&Hit> = hits
        .iter()
        .filter(|h| h.action == UiAction::SetSidebar(SidebarMode::Expanded))
        .collect();
    assert_eq!(chips.len(), 2, "» and +N");
    let chip = chips[1].rect;
    let settings = rect_of(&hits, &UiAction::OpenSettings);
    assert!(chip[1] + chip[3] <= settings[1]);
}

#[test]
fn rail_tooltip_text_names_agent_and_state() {
    let mut model = rail_model();
    model.agents[0].subagents_running = 2;
    assert_eq!(
        rail_tooltip_text(false, &focus(1), &model).as_deref(),
        Some("claude · ● Working · 2 sub")
    );
    assert_eq!(
        rail_tooltip_text(true, &focus(2), &model).as_deref(),
        Some("codex · ✓ 完成")
    );
    assert_eq!(
        rail_tooltip_text(false, &focus(3), &model).as_deref(),
        Some("Terminal · ○ Idle")
    );
    assert_eq!(
        rail_tooltip_text(true, &focus(3), &model).as_deref(),
        Some("終端機 · ○ 閒置")
    );
    assert_eq!(
        rail_tooltip_text(false, &UiAction::OpenSettings, &model).as_deref(),
        Some("Settings")
    );
    assert_eq!(
        rail_tooltip_text(true, &UiAction::SetSidebar(SidebarMode::Expanded), &model).as_deref(),
        Some("展開側邊欄  Ctrl+Shift+B")
    );
    assert_eq!(rail_tooltip_text(false, &focus(99), &model), None);
}

#[test]
fn rail_tooltip_draws_only_under_the_pointer_and_registers_no_hit() {
    let model = rail_model();
    let first = {
        let (_, hits) = run(false, |c| rail(c, RAIL, &model));
        rect_of(&hits, &focus(2))
    };
    let mut commands = Vec::new();
    for pos in [None, Some(center(first))] {
        let mut scene = Scene::new();
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        let theme = theme::theme();
        let mut canvas = Canvas {
            scene: &mut scene,
            painter: &mut painter,
            theme: &theme,
            pointer: Pointer {
                pos,
                pressed: false,
            },
            zh: false,
            hits: Vec::new(),
        };
        rail(&mut canvas, RAIL, &model);
        let hits = canvas.hits.len();
        rail_tooltip(&mut canvas, [0.0, 0.0, 800.0, 600.0], 0..hits, &model);
        assert_eq!(canvas.hits.len(), hits, "tooltip registers no hit");
        commands.push(scene.commands().len());
    }
    assert!(commands[1] > commands[0], "tooltip painted on hover only");
}

#[test]
fn expanded_sidebar_header_has_collapse_to_rail_button() {
    let model = ChromeModel::default();
    let (_, hits) = run(false, |c| {
        sidebar(c, SIDEBAR, &model);
    });
    let r = rect_of(&hits, &UiAction::SetSidebar(SidebarMode::Rail));
    assert!(r[0] + r[2] <= SIDEBAR[0] + SIDEBAR[2] - SIDEBAR_PAD + 0.01);
    assert!(r[1] < SIDEBAR[1] + 2.0 * SIDEBAR_PAD, "in the header row");
    assert_eq!(
        hit_at(&hits, center(r)).unwrap().action,
        UiAction::SetSidebar(SidebarMode::Rail)
    );
}

fn color_dbg(color: acme_theme::ThemeColor) -> String {
    format!("{:?}", theme::to_color(color))
}

fn rail_scene_hits(rect: [f32; 4], model: &ChromeModel) -> Vec<Hit> {
    run(false, |c| rail(c, rect, model)).1
}

#[test]
fn rail_hits_stay_disjoint_and_inside_at_every_height_and_width() {
    let mut model = rail_model();
    model
        .agents
        .extend((10..20).map(|i| rail_agent(i, Some("claude"), PaneState::Working)));
    for w in [0.0, 10.0, 27.0, 40.0, 51.0, 52.0] {
        let mut h = 0.0;
        while h <= 160.0 {
            let rect = [10.0, 40.0, w, h];
            let hits = rail_scene_hits(rect, &model);
            for (i, a) in hits.iter().enumerate() {
                assert!(
                    contains_rect(rect, a.rect),
                    "{w}x{h}: {:?} outside",
                    a.action
                );
                for b in &hits[i + 1..] {
                    let overlap = a.rect[0] < b.rect[0] + b.rect[2]
                        && b.rect[0] < a.rect[0] + a.rect[2]
                        && a.rect[1] < b.rect[1] + b.rect[3]
                        && b.rect[1] < a.rect[1] + a.rect[3];
                    assert!(!overlap, "{w}x{h}: {:?} overlaps {:?}", a.action, b.action);
                }
            }
            h += 1.0;
        }
    }
}

#[test]
fn rail_chip_needs_a_slot_and_settings_needs_room() {
    let model = rail_model();
    // Settings needs ROW_GAP below the expand button; no slot also means no chip.
    let hits = rail_scene_hits([10.0, 40.0, 52.0, 80.0], &model);
    assert!(!actions(&hits).contains(&UiAction::OpenSettings));
    assert_eq!(hits.len(), 1, "only the expand button");
    let hits = rail_scene_hits([10.0, 40.0, 52.0, 86.0], &model);
    assert!(actions(&hits).contains(&UiAction::OpenSettings));
    let hits = rail_scene_hits([10.0, 40.0, 52.0, 24.0 + 28.0], &model);
    assert_eq!(
        actions(&hits),
        [UiAction::SetSidebar(SidebarMode::Expanded)]
    );
}

#[test]
fn rail_overflow_promotes_focused_and_blocked_and_tints_chip() {
    let mut model = rail_model();
    model.agents = (1..=30)
        .map(|i| rail_agent(i, Some("claude"), PaneState::Working))
        .collect();
    model.agents[27].state = PaneState::Blocked;
    model.agents[28].focused = true;
    let rect = [10.0, 40.0, 52.0, 300.0];
    let (scene, hits) = run(false, |c| rail(c, rect, &model));
    let panes: Vec<u64> = hits
        .iter()
        .filter_map(|h| match h.action {
            UiAction::FocusAgent { pane_id, .. } => Some(pane_id),
            _ => None,
        })
        .collect();
    assert!(panes.contains(&29), "focused agent promoted: {panes:?}");
    assert!(panes.contains(&28), "blocked agent promoted: {panes:?}");
    assert_eq!(
        panes[..2],
        [28, 1],
        "otherwise sidebar order: blocked, then the rest"
    );
    let tint = color_dbg(theme::theme().colors.warning.with_alpha(0.16));
    assert!(
        !format!("{:?}", scene.commands()).contains(&tint),
        "no hidden blocked, no tint"
    );
    // Two blocked beyond the slots: the chip is tinted.
    for i in 0..6 {
        model.agents[20 + i].state = PaneState::Blocked;
    }
    let (scene, _) = run(false, |c| rail(c, rect, &model));
    assert!(format!("{:?}", scene.commands()).contains(&tint));
}

#[test]
fn rail_and_list_highlight_the_focused_agent() {
    let mut model = rail_model();
    let secondary = color_dbg(theme::theme().colors.secondary);
    let (plain, _) = run(false, |c| rail(c, RAIL, &model));
    assert!(!format!("{:?}", plain.commands()).contains(&secondary));
    model.agents[0].focused = true;
    let (lit, _) = run(false, |c| rail(c, RAIL, &model));
    assert!(format!("{:?}", lit.commands()).contains(&secondary));
    let agent = model.agents[0].clone();
    let draw = |agent: &AgentModel| {
        run(false, |c| {
            agent_row(c, SIDEBAR, [20.0, 100.0, 250.0, AGENT_ROW_H], agent)
        })
        .0
    };
    assert!(format!("{:?}", draw(&agent).commands()).contains(&secondary));
    let mut unfocused = agent;
    unfocused.focused = false;
    assert!(!format!("{:?}", draw(&unfocused).commands()).contains(&secondary));
}

#[test]
fn rail_tooltips_disambiguate_shared_letters_and_chip() {
    let mut model = rail_model();
    model
        .agents
        .push(rail_agent(5, Some("codex"), PaneState::Idle));
    model
        .agents
        .push(rail_agent(6, Some("cursor"), PaneState::Idle));
    model.agents[1].title = "fix bug".into();
    model.agents[4].project = "proj".into();
    assert_eq!(
        rail_tooltip_text(false, &focus(2), &model).as_deref(),
        Some("codex · ✓ Done · fix bug")
    );
    assert_eq!(
        rail_tooltip_text(false, &focus(5), &model).as_deref(),
        Some("codex · ○ Idle · proj")
    );
    assert_eq!(
        rail_tooltip_text(false, &focus(1), &model).as_deref(),
        Some("claude · ● Working"),
        "unique letter: unchanged"
    );
    assert_eq!(rail_more_tooltip_text(false, 3), "3 more agents");
    assert_eq!(rail_more_tooltip_text(true, 3), "另外 3 個代理");
}
