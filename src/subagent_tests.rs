use super::*;

fn key(pane: usize, child: &str) -> ChildKey {
    ChildKey {
        pane,
        source: "claude:s1".into(),
        child: child.into(),
    }
}

fn start() -> Event {
    Event::Start {
        agent: Some("claude".into()),
        label: Some("Explore".into()),
    }
}

fn output(id: &str, text: &str) -> Event {
    Event::Output {
        event_id: id.into(),
        text: text.into(),
    }
}

fn complete() -> Event {
    Event::Complete {
        outcome: Outcome::Completed,
    }
}

fn children(store: &Store) -> Vec<ChildView> {
    store.snapshot("e", 1024 * 1024).children
}

#[test]
fn concurrent_children_stay_distinct_and_complete_closes_only_its_own_view() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&key(1, "b"), start()).unwrap();
    store.apply(&key(2, "a"), start()).unwrap();
    store.apply(&key(1, "a"), output("1", "from a")).unwrap();
    store.apply(&key(1, "b"), output("1", "from b")).unwrap();
    let views = children(&store);
    assert_eq!(views.len(), 3);
    assert_eq!(views[0].content, "from a");
    assert_eq!(views[1].content, "from b");
    assert_eq!(views[2].content, "");

    assert_eq!(
        store.apply(&key(1, "a"), complete()).unwrap(),
        Applied::Closed
    );
    let left: Vec<_> = children(&store)
        .into_iter()
        .map(|v| (v.pane_id, v.child))
        .collect();
    assert_eq!(left, [(1, "b".to_owned()), (2, "a".to_owned())]);
}

#[test]
fn source_is_part_of_identity() {
    let mut store = Store::default();
    let other = ChildKey {
        source: "codex:t1".into(),
        ..key(1, "a")
    };
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&other, start()).unwrap();
    store.apply(&other, complete()).unwrap();
    assert_eq!(children(&store)[0].source, "claude:s1");
}

#[test]
fn duplicate_events_are_idempotent_and_do_not_bump_revision() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&key(1, "a"), output("e1", "line")).unwrap();
    let revision = store.revision();
    assert_eq!(
        store.apply(&key(1, "a"), start()).unwrap(),
        Applied::Duplicate
    );
    assert_eq!(
        store.apply(&key(1, "a"), output("e1", "line")).unwrap(),
        Applied::Duplicate
    );
    assert_eq!(store.revision(), revision);
    assert_eq!(children(&store)[0].content, "line");

    store.apply(&key(1, "a"), complete()).unwrap();
    let revision = store.revision();
    assert_eq!(
        store.apply(&key(1, "a"), complete()).unwrap(),
        Applied::Duplicate
    );
    assert_eq!(store.revision(), revision);
}

#[test]
fn events_after_complete_never_reopen_the_view() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&key(1, "a"), complete()).unwrap();
    for event in [
        start(),
        output("late", "late"),
        Event::State {
            state: ChildState::Error,
            message: None,
        },
    ] {
        assert_eq!(
            store.apply(&key(1, "a"), event).unwrap(),
            Applied::Duplicate
        );
    }
    assert!(children(&store).is_empty());
}

#[test]
fn complete_arriving_before_start_blocks_a_late_start() {
    let mut store = Store::default();
    assert_eq!(
        store.apply(&key(1, "a"), complete()).unwrap(),
        Applied::Duplicate
    );
    store.apply(&key(1, "a"), start()).unwrap();
    assert!(children(&store).is_empty());
}

#[test]
fn output_without_a_seen_start_is_shown_as_unknown_not_running() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), output("1", "orphan")).unwrap();
    assert_eq!(children(&store)[0].state, ChildState::Unknown);
    store.apply(&key(1, "a"), start()).unwrap();
    let view = &children(&store)[0];
    assert_eq!(view.state, ChildState::Running);
    assert_eq!(view.label, "Explore");
    assert_eq!(view.content, "orphan");
}

#[test]
fn unknown_and_error_stay_visible_until_an_explicit_complete() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    for state in [ChildState::Unknown, ChildState::Error] {
        store
            .apply(
                &key(1, "a"),
                Event::State {
                    state,
                    message: Some("tool failed".into()),
                },
            )
            .unwrap();
        assert_eq!(children(&store)[0].state, state);
    }
    store
        .apply(
            &key(1, "a"),
            Event::Complete {
                outcome: Outcome::Failed,
            },
        )
        .unwrap();
    assert!(children(&store).is_empty());
}

#[test]
fn content_is_bounded_and_keeps_the_newest_text_on_a_char_boundary() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    for i in 0..(MAX_CONTENT_BYTES / 40) {
        store
            .apply(
                &key(1, "a"),
                output(&format!("e{i}"), &format!("{i:05}{}", "界".repeat(40))),
            )
            .unwrap();
    }
    let view = &children(&store)[0];
    assert!(view.truncated);
    assert!(view.content.len() <= MAX_CONTENT_BYTES);
    assert!(view.content.ends_with(&format!(
        "{:05}{}",
        MAX_CONTENT_BYTES / 40 - 1,
        "界".repeat(40)
    )));
}

#[test]
fn child_limits_are_refused_without_disturbing_live_children() {
    let mut store = Store::default();
    for i in 0..MAX_CHILDREN_PER_PANE {
        store.apply(&key(1, &format!("c{i}")), start()).unwrap();
    }
    let error = store.apply(&key(1, "extra"), start()).unwrap_err();
    assert_eq!(error.code, "limit_exceeded");
    assert_eq!(children(&store).len(), MAX_CHILDREN_PER_PANE);
    store.apply(&key(2, "other"), start()).unwrap();
}

#[test]
fn clean_content_removes_terminal_control_and_direction_overrides() {
    assert_eq!(
        clean_content(
            "\u{1b}[31mred\u{1b}[0m\r\n\u{1b}]0;title\u{7}next\tx\u{202e}y\u{8}\u{1b}]8;;u\u{1b}\\z\n\n"
        ),
        "red\nnext xyz"
    );
}

#[test]
fn snapshot_budget_shrinks_content_and_flags_it() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    store
        .apply(&key(1, "a"), output("1", &"x".repeat(2000)))
        .unwrap();
    let small = store.snapshot("e", SNAPSHOT_METADATA_BYTES + 200);
    assert_eq!(small.children[0].content.len(), 100);
    assert!(small.children[0].truncated);
    assert!(small.validate());
}

#[test]
fn snapshot_validation_rejects_out_of_bounds_children() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    let mut snapshot = store.snapshot("e", 1024 * 1024);
    assert!(snapshot.validate());
    snapshot.children[0].content = "x".repeat(MAX_CONTENT_BYTES + 1);
    assert!(!snapshot.validate());
    snapshot.children[0].content.clear();
    snapshot.children[0].child = "bad id".into();
    assert!(!snapshot.validate());
}

#[test]
fn pane_removal_drops_only_that_panes_children() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&key(2, "a"), start()).unwrap();
    let revision = store.revision();
    store.pane_removed(1);
    assert_eq!(children(&store).len(), 1);
    assert!(store.revision() > revision);
}

mod daemon {
    use super::*;
    use crate::api::Reply;
    use std::sync::{Arc, Mutex};

    fn shared() -> Shared {
        Arc::new(Mutex::new(crate::server::test_state()))
    }

    fn event(shared: &Shared, key: &ChildKey, event: Event) -> serde_json::Value {
        let mut state = shared.lock().unwrap();
        let Reply::Json(value) = apply_event(&mut state, key, event).unwrap() else {
            panic!("expected JSON");
        };
        value
    }

    fn journal(shared: &Shared) -> String {
        let request = crate::events::Request::Read {
            after: 0,
            limit: 100,
            epoch: None,
            timeout_ms: 0,
            kinds: Vec::new(),
            pane: None,
        };
        let Reply::Json(value) = crate::events::handle(shared, request).unwrap() else {
            panic!("expected JSON");
        };
        value.to_string()
    }

    #[test]
    fn a_background_hook_cannot_revive_a_stopped_or_finished_child() {
        let shared = shared();
        let applied = |at: u64, event: Event| {
            let mut state = shared.lock().unwrap();
            let Reply::Json(value) = apply_stamped(&mut state, &key(1, "a"), event, at).unwrap()
            else {
                panic!("expected JSON");
            };
            value["applied"].as_str().unwrap().to_owned()
        };
        let views = || {
            let state = shared.lock().unwrap();
            state.subagents.snapshot("e", 1024 * 1024).children
        };
        applied(10, start());
        assert_eq!(applied(5_000_000, Event::StopReported), "changed");
        // Stamped before the stop, or just after it, and delivered behind it.
        for (id, at) in [("pre:t1", 4_000_000), ("pre:t2", 5_000_100)] {
            assert_eq!(applied(at, output(id, "Read")), "duplicate");
        }
        assert!(views()[0].stop_reported);
        // A child that really continued.
        assert_eq!(applied(7_000_000, output("pre:t3", "Read")), "changed");
        assert!(!views()[0].stop_reported);
        // The parent's end stops the child at the hub's own time.
        shared.lock().unwrap().subagents.parent_ended(1);
        assert_eq!(applied(8_000_000, output("pre:t4", "Read")), "duplicate");
        assert!(views()[0].stop_reported);
        // Completion is final.
        assert_eq!(applied(9_000_000, complete()), "closed");
        assert_eq!(applied(9_100_000, output("pre:t5", "Read")), "duplicate");
        assert!(views().is_empty());
    }

    #[test]
    fn events_require_a_live_parent_pane() {
        let shared = shared();
        let error = handle(
            &shared,
            Request::Event {
                key: key(9, "a"),
                event: start(),
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "pane_not_found");
    }

    #[test]
    fn invalid_identifiers_are_rejected_at_the_daemon_boundary() {
        let shared = shared();
        let error = handle(
            &shared,
            Request::Event {
                key: ChildKey {
                    child: "has space".into(),
                    ..key(1, "a")
                },
                event: start(),
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "invalid_argument");
    }

    #[test]
    fn lifecycle_is_reported_and_child_text_never_reaches_the_journal() {
        let shared = shared();
        assert_eq!(event(&shared, &key(1, "a"), start())["applied"], "changed");
        assert_eq!(
            event(&shared, &key(1, "a"), output("1", "SECRET-CHILD-TEXT"))["applied"],
            "changed"
        );
        assert_eq!(
            event(&shared, &key(1, "a"), output("1", "SECRET-CHILD-TEXT"))["applied"],
            "duplicate"
        );
        assert_eq!(
            event(&shared, &key(1, "a"), complete())["applied"],
            "closed"
        );
        let recorded = journal(&shared);
        assert!(recorded.contains("subagent.closed"));
        assert!(!recorded.contains("SECRET-CHILD-TEXT"));
        let state = shared.lock().unwrap();
        assert!(state.subagents.snapshot("e", 1 << 20).children.is_empty());
    }

    #[test]
    fn list_filters_by_pane_and_carries_the_epoch() {
        let shared = shared();
        event(&shared, &key(1, "a"), start());
        let Reply::Json(all) = handle(&shared, Request::List { pane: None }).unwrap() else {
            panic!("expected JSON");
        };
        assert_eq!(all["children"].as_array().unwrap().len(), 1);
        assert!(!all["daemon_epoch"].as_str().unwrap().is_empty());
        let Reply::Json(none) = handle(&shared, Request::List { pane: Some(7) }).unwrap() else {
            panic!("expected JSON");
        };
        assert!(none["children"].as_array().unwrap().is_empty());
    }
}

#[test]
fn a_stop_attempt_keeps_the_card_and_later_activity_resumes_it() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    assert_eq!(
        store.apply(&key(1, "a"), Event::StopReported).unwrap(),
        Applied::Changed
    );
    let view = &children(&store)[0];
    assert_eq!(view.state, ChildState::Unknown);
    assert!(view.stop_reported);
    assert_eq!(
        store.apply(&key(1, "a"), Event::StopReported).unwrap(),
        Applied::Duplicate
    );

    assert_eq!(
        store
            .apply(&key(1, "a"), output("after-stop", "Read: a.rs"))
            .unwrap(),
        Applied::Changed,
        "a sibling hook continued the child"
    );
    let view = &children(&store)[0];
    assert_eq!(view.state, ChildState::Running);
    assert!(!view.stop_reported);
    assert_eq!(view.message, None);
    assert_eq!(view.content, "Read: a.rs");

    store.apply(&key(1, "a"), Event::StopReported).unwrap();
    assert_eq!(
        store.apply(&key(1, "a"), complete()).unwrap(),
        Applied::Closed,
        "confirmed completion still closes exactly this child"
    );
    assert!(children(&store).is_empty());
}

fn codex_start() -> Event {
    Event::Start {
        agent: Some("codex".into()),
        label: None,
    }
}

#[test]
fn expire_idle_marks_a_silent_codex_child_stale_and_any_event_revives_it() {
    let ttl = Duration::from_secs(180);
    let mut store = Store::default();
    store.apply(&key(1, "x"), codex_start()).unwrap();
    assert!(!store.expire_idle(Instant::now(), ttl), "not idle yet");
    let later = Instant::now() + ttl + Duration::from_secs(1);
    let revision = store.revision();
    assert!(store.expire_idle(later, ttl));
    assert!(store.revision() > revision);
    let view = &children(&store)[0];
    assert!(view.stop_reported);
    assert_eq!(view.state, ChildState::Unknown);
    assert!(
        view.message
            .as_deref()
            .unwrap()
            .starts_with(STALE_MESSAGE_PREFIX)
    );
    assert!(!store.expire_idle(later, ttl), "already stale: no change");
    // A replayed (duplicate) start is still an event and revives the child.
    assert_eq!(
        store.apply(&key(1, "x"), codex_start()).unwrap(),
        Applied::Changed
    );
    let view = &children(&store)[0];
    assert!(!view.stop_reported);
    assert_eq!(view.state, ChildState::Running);
    assert_eq!(view.message, None);
    // Output revives too.
    assert!(store.expire_idle(later, ttl));
    store.apply(&key(1, "x"), output("o1", "Read: a")).unwrap();
    assert!(!children(&store)[0].stop_reported);
}

#[test]
fn expire_idle_leaves_claude_children_and_confirmed_stops_alone() {
    let ttl = Duration::from_secs(180);
    let later = Instant::now() + ttl * 2;
    let mut store = Store::default();
    store.apply(&key(1, "claude"), start()).unwrap();
    store.apply(&key(1, "cx"), codex_start()).unwrap();
    store.apply(&key(1, "cx"), Event::StopReported).unwrap();
    let message = children(&store)
        .iter()
        .find(|c| c.child == "cx")
        .unwrap()
        .message
        .clone();
    assert!(!store.expire_idle(later, ttl));
    let views = children(&store);
    let claude = views.iter().find(|c| c.child == "claude").unwrap();
    assert!(!claude.stop_reported);
    assert_eq!(claude.state, ChildState::Running);
    assert_eq!(
        views.iter().find(|c| c.child == "cx").unwrap().message,
        message
    );
}

#[test]
fn a_replayed_output_does_not_undo_a_stop_report() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), output("e1", "x")).unwrap();
    store.apply(&key(1, "a"), Event::StopReported).unwrap();
    store.apply(&key(1, "a"), output("e1", "x")).unwrap();
    assert!(children(&store)[0].stop_reported);
}

#[test]
fn unconfirmed_stops_give_way_at_the_limit_and_can_return() {
    let mut store = Store::default();
    for i in 0..MAX_CHILDREN_PER_PANE {
        store.apply(&key(1, &format!("c{i}")), start()).unwrap();
    }
    store.apply(&key(1, "c3"), Event::StopReported).unwrap();
    store.apply(&key(1, "new"), start()).unwrap();
    let live = children(&store);
    assert_eq!(live.len(), MAX_CHILDREN_PER_PANE);
    assert!(!live.iter().any(|v| v.child == "c3"));
    assert!(live.iter().any(|v| v.child == "new"));
    assert_eq!(
        store.apply(&key(1, "c4"), Event::StopReported).unwrap(),
        Applied::Changed
    );
    store
        .apply(&key(1, "c3"), output("back", "resumed"))
        .unwrap();
    assert!(children(&store).iter().any(|v| v.child == "c3"));
}

#[test]
fn an_ended_parent_stops_its_unfinished_children_from_counting_as_running() {
    let mut store = Store::default();
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&key(1, "b"), start()).unwrap();
    store.apply(&key(2, "a"), start()).unwrap();
    let revision = store.revision();
    assert!(store.parent_ended(1));
    assert!(store.revision() > revision);
    let snapshot = store.snapshot("e", 1024 * 1024);
    assert_eq!(running_children(&snapshot, 1), 0);
    assert_eq!(running_children(&snapshot, 2), 1);
    let views = snapshot.children;
    let a = views
        .iter()
        .find(|v| v.pane_id == 1 && v.child == "a")
        .unwrap();
    assert!(a.stop_reported);
    assert_eq!(a.state, ChildState::Unknown);
    // Still shown, and repeating changes nothing.
    assert_eq!(views.iter().filter(|v| v.pane_id == 1).count(), 2);
    assert!(!store.parent_ended(1));
    // Later activity proves the child still runs.
    store
        .apply(&key(1, "a"), output("o1", "still here"))
        .unwrap();
    assert_eq!(running_children(&store.snapshot("e", 1024 * 1024), 1), 1);
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Stop messages about unseen helpers leave the pane's visible children
    /// and its snapshot revision alone (cbb9245).
    #[test]
    fn prop_subagent_unseen_stops_leave_running_children_alone(
        running in 1usize..8,
        pane in 1usize..50,
        unknown in prop::collection::vec("[a-z]{1,8}", 1..10),
    ) {
        let mut store = Store::default();
        for i in 0..running {
            store.apply(&key(pane, &format!("active{i}")), start()).unwrap();
        }
        let revision = store.revision();
        for name in unknown {
            let unseen = key(pane, &format!("helper-{name}"));
            prop_assert_eq!(store.apply(&unseen, Event::StopReported).unwrap(), Applied::Duplicate);
        }
        prop_assert_eq!(children(&store).len(), running);
        prop_assert_eq!(store.revision(), revision);
    }

    /// A stale Codex child comes back on new output without losing it
    /// (97f806e, 57dce57).
    #[test]
    fn prop_subagent_output_revives_stale_codex_children(
        pane in 1usize..50,
        ttl_seconds in 2u64..120,
        text in "[a-z界]{1,80}",
    ) {
        let mut store = Store::default();
        let child = key(pane, "worker");
        store.apply(&child, codex_start()).unwrap();
        let ttl = Duration::from_secs(ttl_seconds);
        let later = Instant::now() + ttl + Duration::from_secs(1);
        prop_assert!(store.expire_idle(later, ttl));
        prop_assert!(children(&store)[0].stop_reported);
        prop_assert_eq!(store.apply(&child, output("unique-output", &text)).unwrap(), Applied::Changed);
        let visible = children(&store);
        prop_assert_eq!(visible[0].state, ChildState::Running);
        prop_assert!(!visible[0].stop_reported);
        prop_assert_eq!(&visible[0].content, &text);
    }
}

#[test]
fn a_stop_for_an_unseen_child_creates_no_view() {
    let mut store = Store::default();
    assert_eq!(
        store.apply(&key(1, "helper"), Event::StopReported).unwrap(),
        Applied::Duplicate
    );
    assert!(children(&store).is_empty());
    store.apply(&key(1, "a"), start()).unwrap();
    store.apply(&key(1, "a"), Event::StopReported).unwrap();
    assert!(children(&store)[0].stop_reported);
}

fn stale_codex_store() -> (Store, ChildKey) {
    let ttl = Duration::from_secs(180);
    let mut store = Store::default();
    let child = key(1, "x");
    store.apply(&child, codex_start()).unwrap();
    store.apply(&child, output("o1", "first")).unwrap();
    assert!(store.expire_idle(Instant::now() + ttl + Duration::from_secs(1), ttl));
    assert!(children(&store)[0].stop_reported);
    (store, child)
}

#[test]
fn a_stop_that_revives_a_stale_child_still_reports_the_stop() {
    let (mut store, child) = stale_codex_store();
    assert_eq!(
        store.apply(&child, Event::StopReported).unwrap(),
        Applied::Changed
    );
    let view = &children(&store)[0];
    assert!(view.stop_reported);
    assert_eq!(view.state, ChildState::Unknown);
    assert_eq!(view.message.as_deref(), Some(STOP_REPORTED_MESSAGE));
}

#[test]
fn output_that_revives_a_stale_child_is_appended() {
    let (mut store, child) = stale_codex_store();
    assert_eq!(
        store.apply(&child, output("o2", "second")).unwrap(),
        Applied::Changed
    );
    let view = &children(&store)[0];
    assert!(!view.stop_reported);
    assert_eq!(view.state, ChildState::Running);
    assert_eq!(view.content, "first\nsecond");
}

#[test]
fn complete_for_a_stale_child_closes_it() {
    let (mut store, child) = stale_codex_store();
    assert_eq!(store.apply(&child, complete()).unwrap(), Applied::Closed);
    assert!(children(&store).is_empty());
    assert_eq!(
        store.apply(&child, output("o3", "late")).unwrap(),
        Applied::Duplicate
    );
}
