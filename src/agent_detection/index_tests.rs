//! The process snapshot is indexed once per detection tick, however many panes there are.
use super::*;
use std::sync::{Arc, Mutex};

#[test]
fn a_tick_indexes_the_process_snapshot_once_for_all_panes() {
    let (mut state, _, _) = crate::server::mock_pane_state();
    state.cfg.agent_detection = true;
    assert_eq!(state.panes.len(), 3);
    let shared = Arc::new(Mutex::new(state));
    let builds = || INDEX_BUILDS.with(std::cell::Cell::get);
    let before = builds();
    refresh(&shared);
    refresh(&shared);
    assert_eq!(builds() - before, 2);
}
