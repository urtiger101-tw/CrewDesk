//! The controls cache: one build per change of its inputs, and no stale model.
use super::{cached_controls, controls};
use crate::server::desktop::*;

#[test]
fn an_unchanged_configuration_reuses_the_built_controls() {
    let (mut state, _, _) = crate::server::arrangements::tests::mock_pane_state();
    let first = cached_controls(&mut state).unwrap();
    // Output, focus and dirty marks are not inputs.
    state.desktop.pane_changed(9, (10, 40), false, false);
    state.mark_dirty();
    assert!(Arc::ptr_eq(&first, &cached_controls(&mut state).unwrap()));
}

#[test]
fn every_controls_input_invalidates_the_cached_model() {
    let (mut state, _, _) = crate::server::arrangements::tests::mock_pane_state();
    type Change = fn(&mut crate::server::State);
    let changes: [(&str, Change); 9] = [
        ("toolbar", |state| state.cfg.toolbar = !state.cfg.toolbar),
        ("toolbar_fkeys", |state| {
            state.cfg.toolbar_fkeys = !state.cfg.toolbar_fkeys
        }),
        ("prefix", |state| state.cfg.prefix = "C-a".into()),
        ("theme glyphs", |state| {
            state.cfg.theme.ascii_glyphs = "true".into()
        }),
        ("theme preset", |state| {
            state.cfg.theme.preset = "mono".into()
        }),
        ("toolbar_buttons", |state| {
            state
                .cfg
                .toolbar_buttons
                .push(crate::config::ToolbarButton {
                    label: "build".into(),
                    command: "new-window".into(),
                })
        }),
        ("binding added", |state| {
            state.bindings.insert("F9".into(), "kill-pane".into());
        }),
        ("binding changed", |state| {
            state.bindings.insert("F9".into(), "next-pane".into());
        }),
        ("binding removed", |state| {
            state.bindings.remove("F9");
        }),
    ];
    let mut cached = cached_controls(&mut state).unwrap();
    for (name, change) in changes {
        change(&mut state);
        let next = cached_controls(&mut state).unwrap();
        assert!(!Arc::ptr_eq(&cached, &next), "{name} kept the old model");
        assert_eq!(*next.model(), controls(&state).unwrap().0, "{name}");
        assert_eq!(
            next.wire_bytes,
            serde_json::to_vec(&ServerMsg::Grid(Box::new(GridServerMessage::Controls(
                next.model().clone()
            ))))
            .unwrap()
            .len(),
            "{name}"
        );
        cached = next;
    }
}

#[test]
fn hub_captures_share_one_controls_model() {
    let (state, _, _) = crate::server::arrangements::tests::mock_pane_state();
    let shared = Arc::new(Mutex::new(state));
    let id = shared
        .lock()
        .unwrap()
        .desktop
        .insert_test_client(&["controls"]);
    let capture = || {
        crate::server::desktop::capture::capture(&shared, id, None)
            .unwrap()
            .controls
            .unwrap()
    };
    let first = capture();
    assert!(Arc::ptr_eq(&first, &capture()));
}
