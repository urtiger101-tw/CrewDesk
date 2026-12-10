use super::super::canvas::{Hit, Pointer, hit_at};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use crate::subagent::Snapshot;
use acme_core::Scene;
use std::sync::Arc;

fn child(pane: u64, id: &str) -> ChildView {
    ChildView {
        pane_id: pane,
        source: "claude:s".into(),
        child: id.into(),
        agent: Some("claude".into()),
        label: "Explore".into(),
        state: ChildState::Running,
        message: None,
        content: format!("content of {id}"),
        truncated: false,
        stop_reported: false,
    }
}

fn gui(epoch: &str, revision: u64, children: Vec<ChildView>) -> GuiState {
    GuiState {
        active_hub: "local".into(),
        connection: ConnectionState::Connected,
        subagents: Some(Arc::new(Snapshot {
            daemon_epoch: epoch.into(),
            revision,
            children,
        })),
        ..Default::default()
    }
}

fn ids(floats: &Floats) -> Vec<(String, bool)> {
    floats
        .views
        .iter()
        .map(|v| (v.child.child.clone(), v.orphaned))
        .collect()
}

#[test]
fn snapshot_removal_within_an_epoch_closes_only_that_card() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "a"), child(1, "b")]));
    floats.sync(&gui("e1", 2, vec![child(1, "b")]));
    assert_eq!(ids(&floats), [("b".to_owned(), false)]);
}

#[test]
fn connection_loss_keeps_every_card() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "a")]));
    let mut lost = gui("e1", 1, vec![child(1, "a")]);
    lost.connection = ConnectionState::Disconnected;
    floats.sync(&lost);
    let mut gone = GuiState {
        active_hub: "local".into(),
        ..Default::default()
    };
    gone.connection = ConnectionState::Unavailable;
    floats.sync(&gone);
    assert_eq!(ids(&floats), [("a".to_owned(), false)]);
    let (en, _, _) = status(&floats.views[0], false);
    assert_eq!(en, "connection lost");
}

#[test]
fn a_new_daemon_epoch_orphans_cards_instead_of_closing_them() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "a")]));
    floats.sync(&gui("e2", 0, vec![]));
    assert_eq!(ids(&floats), [("a".to_owned(), true)]);
    assert_eq!(status(&floats.views[0], true).0, "outcome unknown");
}

#[test]
fn only_orphans_can_be_dismissed() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "live")]));
    let key = floats.views[0].key();
    floats.dismiss("local", &key);
    assert_eq!(floats.views.len(), 1, "a live child waits for its event");
    floats.sync(&gui("e2", 0, vec![]));
    floats.dismiss("other", &key);
    assert_eq!(floats.views.len(), 1, "another hub's dismissal is inert");
    floats.dismiss("local", &key);
    assert!(floats.views.is_empty());
}

#[test]
fn a_child_reappearing_in_the_new_epoch_replaces_its_orphan() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "a")]));
    floats.sync(&gui("e2", 1, vec![child(1, "a")]));
    assert_eq!(ids(&floats), [("a".to_owned(), false)]);
}

#[test]
fn hubs_do_not_disturb_each_other() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "a")]));
    let mut other = gui("x1", 1, vec![child(1, "b")]);
    other.active_hub = "lan".into();
    floats.sync(&other);
    assert_eq!(floats.views.len(), 2);
    other.subagents = Some(Arc::new(Snapshot {
        daemon_epoch: "x1".into(),
        revision: 2,
        children: vec![],
    }));
    floats.sync(&other);
    assert_eq!(ids(&floats), [("a".to_owned(), false)]);
}

#[test]
fn orphans_are_bounded() {
    let mut floats = Floats::default();
    for epoch in 0..(MAX_ORPHANS + 5) {
        floats.sync(&gui(
            &format!("e{epoch}"),
            1,
            vec![child(1, &format!("c{epoch}"))],
        ));
    }
    assert!(floats.views.len() <= MAX_ORPHANS + 1);
}

#[test]
fn stack_stays_inside_the_pane_and_below_its_header() {
    let anchor = [100.0, 50.0, 800.0, 600.0];
    let layout = stack(anchor, 3);
    assert_eq!(layout.cards.len(), 3);
    assert_eq!(layout.hidden, 0);
    for rect in &layout.cards {
        assert!(rect[1] >= anchor[1] + TOP);
        assert!(rect[0] + rect[2] <= anchor[0] + anchor[2]);
        assert!(rect[1] + rect[3] <= anchor[1] + anchor[3]);
    }
    assert!(layout.cards[0][1] + layout.cards[0][3] <= layout.cards[1][1]);
}

#[test]
fn stack_reports_children_that_do_not_fit_and_compacts_tiny_panes() {
    let fits_two = stack([0.0, 0.0, 500.0, 280.0], 5);
    assert_eq!(fits_two.cards.len(), 2);
    assert_eq!(fits_two.hidden, 3);
    let tiny = stack([0.0, 0.0, 150.0, 70.0], 2);
    assert!(tiny.cards.is_empty());
    assert_eq!(tiny.hidden, 2);
    let pill = tiny.pill.unwrap();
    assert!(pill[0] >= 0.0 && pill[1] + pill[3] <= 70.0);
    assert_eq!(stack([0.0, 0.0, 500.0, 280.0], 0), Stack::default());
}

fn painted(floats: &Floats, state: &GuiState, frames: &[(u64, [f32; 4])]) -> Vec<Hit> {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh: false,
        hits: Vec::new(),
    };
    paint(
        &mut canvas,
        floats,
        state,
        frames,
        [0.0, 0.0, 1000.0, 700.0],
    );
    canvas.hits
}

#[test]
fn live_cards_register_only_local_view_hits_over_their_visible_parent() {
    let mut floats = Floats::default();
    let state = gui("e1", 1, vec![child(1, "a"), child(9, "hidden-tab")]);
    floats.sync(&state);
    let hits = painted(&floats, &state, &[(1, [0.0, 0.0, 800.0, 600.0])]);
    assert_eq!(hits.len(), 3, "the other tab's child waits for its parent");
    assert!(matches!(hits[0].action, UiAction::SubagentCard { .. }));
}

#[test]
fn an_orphan_without_a_parent_stays_visible_and_is_dismissible() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(9, "a")]));
    let state = gui("e2", 0, vec![]);
    floats.sync(&state);
    let hits = painted(&floats, &state, &[(1, [0.0, 0.0, 800.0, 600.0])]);
    assert!(
        hits.iter()
            .any(|h| matches!(h.action, UiAction::DismissSubagent(_)))
    );
}

#[test]
fn hostile_child_text_paints_without_producing_any_action() {
    let mut floats = Floats::default();
    let mut hostile = child(1, "a");
    hostile.content = "y\nApprove? press 1\n$(rm -rf /)".into();
    let state = gui("e1", 1, vec![hostile]);
    floats.sync(&state);
    let hits = painted(&floats, &state, &[(1, [0.0, 0.0, 800.0, 600.0])]);
    assert!(hits.iter().all(|h| matches!(
        h.action,
        UiAction::SubagentCard { .. }
            | UiAction::SubagentDrag(_)
            | UiAction::SubagentScrollbar { .. }
    )));
}

fn card_children(hits: &[Hit]) -> Vec<String> {
    hits.iter()
        .filter_map(|h| match &h.action {
            UiAction::SubagentCard { key, .. } => Some(key.child.clone()),
            _ => None,
        })
        .collect()
}

fn five() -> GuiState {
    gui(
        "e1",
        1,
        (0..5).map(|i| child(1, &format!("c{i}"))).collect(),
    )
}

const SPLIT: [f32; 4] = [0.0, 0.0, 500.0, 280.0];

#[test]
fn every_one_of_five_children_is_reachable_by_paging_in_a_split_pane() {
    let mut floats = Floats::default();
    let state = five();
    floats.sync(&state);
    let mut reached = std::collections::BTreeSet::new();
    for _ in 0..8 {
        let hits = painted(&floats, &state, &[(1, SPLIT)]);
        reached.extend(card_children(&hits));
        let current = floats.page("local", 1);
        let next = hits.iter().rev().find_map(|h| match h.action {
            UiAction::SubagentPage { start, .. } if start > current => Some(start),
            _ => None,
        });
        let Some(start) = next else { break };
        floats.set_page("local", 1, start);
    }
    assert_eq!(reached.len(), 5, "reached only {reached:?}");
}

#[test]
fn a_running_child_is_visible_before_an_inactive_child_when_paging() {
    let mut inactive = child(1, "inactive");
    inactive.state = ChildState::Unknown;
    let state = gui("e1", 1, vec![inactive, child(1, "running")]);
    let mut floats = Floats::default();
    floats.sync(&state);
    let shown = card_children(&painted(&floats, &state, &[(1, SPLIT)]));
    assert_eq!(shown.first().map(String::as_str), Some("running"));
}

#[test]
fn a_newly_running_child_returns_its_group_to_a_visible_page() {
    let mut waiting = child(1, "waiting");
    waiting.state = ChildState::Unknown;
    let initial = gui(
        "e1",
        1,
        [
            vec![waiting.clone()],
            (0..4).map(|i| child(1, &format!("c{i}"))).collect(),
        ]
        .concat(),
    );
    let mut floats = Floats::default();
    floats.sync(&initial);
    floats.set_page("local", 1, 3);

    waiting.state = ChildState::Running;
    let updated = gui(
        "e1",
        2,
        [
            vec![waiting],
            (0..4).map(|i| child(1, &format!("c{i}"))).collect(),
        ]
        .concat(),
    );
    floats.sync(&updated);
    let shown = card_children(&painted(&floats, &updated, &[(1, SPLIT)]));
    assert!(
        shown.contains(&"waiting".to_owned()),
        "new activity must be on screen"
    );
}

#[test]
fn a_newly_running_child_after_other_running_children_is_visible() {
    let mut waiting = child(1, "waiting");
    waiting.state = ChildState::Unknown;
    let mut children: Vec<_> = (0..4).map(|i| child(1, &format!("c{i}"))).collect();
    children.push(waiting.clone());
    let initial = gui("e1", 1, children);
    let mut floats = Floats::default();
    floats.sync(&initial);

    waiting.state = ChildState::Running;
    let mut children: Vec<_> = (0..4).map(|i| child(1, &format!("c{i}"))).collect();
    children.push(waiting);
    let updated = gui("e1", 2, children);
    floats.sync(&updated);
    let shown = card_children(&painted(&floats, &updated, &[(1, SPLIT)]));
    assert!(shown.contains(&"waiting".to_owned()));
}

#[test]
fn completing_a_paged_child_closes_only_it_and_keeps_the_page_valid() {
    let mut floats = Floats::default();
    floats.sync(&five());
    floats.set_page("local", 1, 3);
    let state = gui(
        "e1",
        2,
        vec![child(1, "c0"), child(1, "c1"), child(1, "c2")],
    );
    floats.sync(&state);
    let shown = card_children(&painted(&floats, &state, &[(1, SPLIT)]));
    assert_eq!(shown, ["c1", "c2"], "the page is clamped to what remains");
}

#[test]
fn a_tiny_pane_expands_to_the_pane_area_and_back() {
    let mut floats = Floats::default();
    let state = five();
    floats.sync(&state);
    let tiny = [(1, [0.0, 0.0, 150.0, 70.0])];
    let hits = painted(&floats, &state, &tiny);
    assert!(card_children(&hits).is_empty());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].action, UiAction::SubagentExpand(1));
    floats.toggle_expanded("local", 1);
    let hits = painted(&floats, &state, &tiny);
    assert_eq!(
        card_children(&hits).len(),
        5,
        "the 1000x700 area fits all five"
    );
    assert!(hits.iter().any(|h| h.action == UiAction::SubagentExpand(1)));
    floats.toggle_expanded("local", 1);
    assert!(card_children(&painted(&floats, &state, &tiny)).is_empty());
}

#[test]
fn navigation_controls_win_over_the_card_under_them() {
    let mut floats = Floats::default();
    let state = five();
    floats.sync(&state);
    let hits = painted(&floats, &state, &[(1, SPLIT)]);
    let control = hits
        .iter()
        .find(|h| matches!(h.action, UiAction::SubagentPage { .. }))
        .expect("paging control");
    let point = (
        control.rect[0] + control.rect[2] / 2.0,
        control.rect[1] + control.rect[3] / 2.0,
    );
    assert_eq!(hit_at(&hits, point).unwrap().action, control.action);
}

#[test]
fn the_wheel_reaches_the_oldest_retained_line_and_returns_to_the_newest() {
    let mut floats = Floats::default();
    let mut long = child(1, "a");
    long.content = (0..20)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    floats.sync(&gui("e1", 1, vec![long]));
    let key = floats.views[0].key();
    assert!(floats.scroll_content("local", &key, 4, 80, 100));
    assert_eq!(floats.views[0].scroll, 16);
    assert!(!floats.scroll_content("local", &key, 4, 80, 3));
    assert!(floats.scroll_content("local", &key, 4, 80, -100));
    assert_eq!(floats.views[0].scroll, 0);
}

#[test]
fn activity_replaces_opaque_ids_in_the_title_and_long_lines_wrap() {
    let mut view = child(1, "a353d85bd2f0d7926");
    view.label = view.child.clone();
    view.content = "Read: README.md\nBash: 執行測試並修復錯誤\n".into();
    assert_eq!(card_title(&view), "Bash: 執行測試並修復錯誤");
    let lines = content_lines("Read: src/很長的檔案名稱.rs", 12);
    assert!(lines.len() > 1);
    assert_eq!(lines.concat(), "Read: src/很長的檔案名稱.rs");
    assert!(
        lines
            .iter()
            .all(|line| unicode_width::UnicodeWidthStr::width(line.as_str()) <= 12)
    );
    view.content.clear();
    assert_eq!(card_title(&view), "Subagent");
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// A dragged card stays inside even when the available area shrinks below
    /// its usual size (10fef80).
    #[test]
    fn prop_subagent_card_is_contained_after_move_and_resize(
        left in -100i16..180,
        top in -100i16..180,
        width in 25u16..700,
        height in 25u16..650,
        dx in -2000i16..2000,
        dy in -2000i16..2000,
    ) {
        let mut floats = Floats::default();
        floats.sync(&gui("epoch", 1, vec![child(1, "active")]));
        let key = floats.views[0].key();
        floats.move_card("local", &key, (f32::from(dx), f32::from(dy)));
        let [x, y, w, h] = [f32::from(left), f32::from(top), f32::from(width), f32::from(height)];
        let rect = placed_rect(&floats.views[0], [x, y, CARD_W, CARD_H], [x, y, w, h]);
        prop_assert!(rect[0] >= x && rect[0] + rect[2] <= x + w);
        prop_assert!(rect[1] >= y && rect[1] + rect[3] <= y + h);
        prop_assert_eq!((rect[2], rect[3]), (CARD_W.min(w), CARD_H.min(h)));
    }
}

#[test]
fn moving_a_card_is_bounded_by_the_workspace_after_resize() {
    let mut floats = Floats::default();
    floats.sync(&gui("e1", 1, vec![child(1, "a")]));
    let key = floats.views[0].key();
    floats.move_card("local", &key, (5000.0, -200.0));
    let area = [100.0, 40.0, 500.0, 300.0];
    let rect = placed_rect(&floats.views[0], [0.0, 0.0, CARD_W, CARD_H], area);
    assert_eq!(rect, [240.0, 40.0, CARD_W, CARD_H]);
    let tiny = [100.0, 40.0, 200.0, 100.0];
    assert_eq!(placed_rect(&floats.views[0], rect, tiny), tiny);
}

#[test]
fn identical_children_from_two_sources_read_differently() {
    let mut a = child(1, "worker");
    let mut b = child(1, "worker");
    a.source = "team-a".into();
    b.source = "team-b".into();
    assert_ne!(identity_line(&a), identity_line(&b));
    assert!(identity_line(&a).contains("team-a"));
}

#[test]
fn long_ids_sharing_a_prefix_or_suffix_stay_apart() {
    let shown = |id: &str| middle(id);
    assert_ne!(
        shown("claude:11111111-aaaa-bbbb-cccc-000000000001"),
        shown("codex:22222222-aaaa-bbbb-cccc-000000000001"),
    );
    assert_ne!(
        shown("claude:11111111-aaaa-bbbb-cccc-000000000001"),
        shown("claude:11111111-aaaa-bbbb-cccc-000000000002"),
    );
    assert!(
        shown("claude:11111111-aaaa-bbbb-cccc-000000000001")
            .chars()
            .count()
            <= IDENT_CHARS
    );
}

#[test]
fn a_stale_codex_card_is_labelled_stale_and_dismissible() {
    let mut floats = Floats::default();
    let mut stale = child(1, "a");
    stale.agent = Some("codex".into());
    stale.stop_reported = true;
    stale.state = ChildState::Unknown;
    stale.message = Some(format!("{STALE_MESSAGE_PREFIX}3 min; assumed finished"));
    let state = gui("e1", 1, vec![stale]);
    floats.sync(&state);
    assert!(floats.views[0].dismissible());
    assert_eq!(status(&floats.views[0], true).0, "stale");
    let hits = painted(&floats, &state, &[(1, SPLIT)]);
    assert!(
        hits.iter()
            .any(|hit| matches!(hit.action, UiAction::DismissSubagent(_)))
    );
}

#[test]
fn a_reported_stop_remains_visible_until_dismissed_or_new_activity() {
    let mut floats = Floats::default();
    let mut stopped = child(1, "a");
    stopped.stop_reported = true;
    stopped.state = ChildState::Unknown;
    let state = gui("e1", 1, vec![stopped.clone()]);
    floats.sync(&state);
    let hits = painted(&floats, &state, &[(1, SPLIT)]);
    assert_eq!(card_children(&hits), ["a"]);
    assert!(
        hits.iter()
            .any(|hit| matches!(hit.action, UiAction::DismissSubagent(_)))
    );
    assert_eq!(
        floats.views.len(),
        1,
        "the lifecycle remains available for resumed activity"
    );
    let key = floats.views[0].key();
    floats.dismiss("local", &key);
    assert!(card_children(&painted(&floats, &state, &[(1, SPLIT)])).is_empty());

    floats.sync(&gui("e1", 2, vec![stopped.clone()]));
    assert!(floats.views[0].hidden, "an unchanged child stays put away");

    let mut resumed = stopped;
    resumed.stop_reported = false;
    resumed.state = ChildState::Running;
    resumed.content = "more".into();
    let state = gui("e1", 3, vec![resumed]);
    floats.sync(&state);
    assert_eq!(
        card_children(&painted(&floats, &state, &[(1, SPLIT)])),
        ["a"]
    );
}

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Only reported stops fold after the timer, with no restart when another
    /// snapshot arrives. Active siblings stay visible (fa45e97, 1b12dad).
    #[test]
    fn prop_subagent_cards_preserve_a_stopped_card_until_its_deadline(
        pane in 1u64..20,
        id in "[a-z]{1,10}",
        elapsed in 0u64..16,
        snapshots in 1u64..9,
    ) {
        let mut floats = Floats::default();
        let mut stopped = child(pane, &format!("stopped-{id}"));
        stopped.state = ChildState::Unknown;
        stopped.stop_reported = true;
        let running = child(pane, "running");
        floats.sync(&gui("e", 1, vec![stopped.clone(), running.clone()]));
        let since = floats.views.iter().find(|v| v.child.stop_reported).unwrap().stopped_at.unwrap();
        for n in 0..snapshots {
            floats.sync(&gui("e", n + 2, vec![stopped.clone(), running.clone()]));
        }
        let due = elapsed >= 8;
        prop_assert_eq!(floats.auto_hide(since + Duration::from_secs(elapsed)), due);
        let stopped_view = floats.views.iter().find(|v| v.child.stop_reported).unwrap();
        prop_assert_eq!(stopped_view.hidden, due);
        prop_assert!(floats.views.iter().any(|v| v.child.child == "running" && !v.hidden));
    }
}

#[test]
fn a_reported_stop_folds_itself_away_and_activity_brings_it_back() {
    let mut floats = Floats::default();
    let stopped = |rev| {
        let mut c = child(1, "a");
        c.stop_reported = true;
        c.state = ChildState::Unknown;
        gui("e1", rev, vec![c, child(1, "b")])
    };
    floats.sync(&gui("e1", 1, vec![child(1, "a"), child(1, "b")]));
    assert!(!floats.auto_hide_pending(), "running children never fold");
    floats.sync(&stopped(2));
    assert!(floats.auto_hide_pending());
    let start = Instant::now();
    assert!(
        !floats.auto_hide(start),
        "still readable right after the stop"
    );
    // Another snapshot (b's output) must not restart a's countdown.
    floats.sync(&stopped(3));
    assert!(floats.auto_hide(start + AUTO_HIDE_AFTER + Duration::from_millis(10)));
    let shown: Vec<_> = floats
        .views
        .iter()
        .filter(|v| !v.hidden)
        .map(|v| v.child.child.as_str())
        .collect();
    assert_eq!(shown, ["b"], "only the stopped card folds");
    assert!(!floats.auto_hide_pending());

    // New activity from the child proves it continued: the card returns, live again.
    floats.sync(&gui("e1", 4, vec![child(1, "a"), child(1, "b")]));
    assert!(floats.views.iter().all(|v| !v.hidden));
    assert!(!floats.auto_hide_pending());
}

#[test]
fn a_running_child_offers_no_way_to_close_it() {
    let mut floats = Floats::default();
    let state = gui("e1", 1, vec![child(1, "a")]);
    floats.sync(&state);
    let hits = painted(&floats, &state, &[(1, SPLIT)]);
    assert!(
        !hits
            .iter()
            .any(|h| matches!(h.action, UiAction::DismissSubagent(_)))
    );
}

#[test]
fn kind_badge_per_agent() {
    assert_eq!(kind_badge(Some("claude")), "CL");
    assert_eq!(kind_badge(Some("Codex")), "CX");
    assert_eq!(kind_badge(Some("agy")), "AG");
    assert_eq!(kind_badge(Some("antigravity")), "AG");
    assert_eq!(kind_badge(Some("other")), "SA");
    assert_eq!(kind_badge(None), "SA");
}

#[test]
fn done_or_idle_parent_with_running_child_is_working() {
    use crate::desktop_protocol::PaneState;
    let snap = Snapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        children: vec![child(1, "a")],
    };
    let n = crate::subagent::running_children(&snap, 1);
    assert_eq!(n, 1);
    assert_eq!(crate::subagent::running_children(&snap, 2), 0);
    for base in [PaneState::Done, PaneState::Idle] {
        assert_eq!(
            super::super::model::effective_state(base, n),
            PaneState::Working
        );
        assert_eq!(super::super::model::effective_state(base, 0), base);
    }
    assert_eq!(
        super::super::model::effective_state(PaneState::Blocked, n),
        PaneState::Blocked
    );
}

#[test]
fn stop_reported_and_non_running_children_are_not_counted() {
    let mut stopped = child(1, "a");
    stopped.stop_reported = true;
    let mut errored = child(1, "b");
    errored.state = ChildState::Error;
    let snap = Snapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        children: vec![stopped, errored, child(1, "c")],
    };
    assert_eq!(crate::subagent::running_children(&snap, 1), 1);
}
