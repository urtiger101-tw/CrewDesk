use super::move_tests::{fixture, raw_request};
use super::{tab_id_str, workspace_id_str};
use crate::api::lock;
use proptest::prelude::*;
use serde_json::json;

struct Workspace {
    id: usize,
    tabs: Vec<usize>,
    selected: usize,
}

#[derive(Clone, Debug)]
enum Edit {
    MoveWorkspace(usize, usize),
    MoveTab(usize, usize, usize),
    TransferTab(usize, usize, usize, usize),
    FocusPane(usize, usize),
    ExitPane(usize, usize),
}

fn edits() -> impl Strategy<Value = Edit> {
    let index = || 0usize..64;
    prop_oneof![
        (index(), index()).prop_map(|(s, slot)| Edit::MoveWorkspace(s, slot)),
        (index(), index(), index()).prop_map(|(s, t, slot)| Edit::MoveTab(s, t, slot)),
        (index(), index(), index(), index())
            .prop_map(|(s, t, dest, slot)| Edit::TransferTab(s, t, dest, slot)),
        (index(), index()).prop_map(|(s, t)| Edit::FocusPane(s, t)),
        (index(), index()).prop_map(|(s, t)| Edit::ExitPane(s, t)),
    ]
}

// Model an original-list slot by its stable anchor, independent of index adjustment.
fn move_before<T>(list: &mut Vec<T>, source: usize, slot: usize, id: impl Fn(&T) -> usize) {
    let anchor = list.get(slot).map(&id);
    if anchor == Some(id(&list[source])) {
        return;
    }
    let value = list.remove(source);
    let destination = anchor
        .and_then(|key| list.iter().position(|item| id(item) == key))
        .unwrap_or(list.len());
    list.insert(destination, value);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..crate::property_tests::config() })]

    #[test]
    fn prop_invariant_workspace_edits_preserve_order_focus_and_pane_identity(
        steps in prop::collection::vec(edits(), 1..=40),
    ) {
        let shared = fixture();
        // Give each manual tab a unique name so any cross-workspace move is admissible.
        for window in lock(&shared).sessions.iter_mut().flat_map(|s| &mut s.windows) {
            window.name = tab_id_str(window.id);
        }
        let mut model: Vec<_> = (1..=3)
            .map(|id| Workspace { id, tabs: (1..=3).map(|i| id * 10 + i).collect(), selected: id * 10 + 2 })
            .collect();
        for edit in steps {
            let count = model.len();
            if count == 0 {
                break;
            }
            match edit {
                Edit::MoveWorkspace(s, slot) => {
                    let s = s % count;
                    let slot = slot % (count + 2);
                    let result = raw_request(&shared, json!({"WorkspaceMove": {
                        "workspace": workspace_id_str(model[s].id), "insert_index": slot,
                    }}));
                    prop_assert_eq!(result.is_ok(), slot <= count);
                    if result.is_ok() {
                        move_before(&mut model, s, slot, |item| item.id);
                    }
                }
                Edit::MoveTab(s, t, slot) | Edit::TransferTab(s, t, _, slot) => {
                    let s = s % count;
                    let source = &model[s];
                    let t = t % source.tabs.len();
                    let tab = source.tabs[t];
                    let destination = match edit {
                        Edit::TransferTab(_, _, dest, _) => dest % count,
                        _ => s,
                    };
                    let slots = model[destination].tabs.len() + 1;
                    let slot = slot % (slots + 1);
                    let reply = if matches!(edit, Edit::TransferTab(..)) {
                        raw_request(&shared, json!({"TabTransfer": {
                            "tab": tab_id_str(tab), "workspace": workspace_id_str(source.id),
                            "to_workspace": workspace_id_str(model[destination].id), "insert_index": slot,
                        }}))
                    } else {
                        raw_request(&shared, json!({"TabMove": {
                            "tab": tab_id_str(tab), "workspace": workspace_id_str(source.id), "insert_index": slot,
                        }}))
                    };
                    prop_assert_eq!(reply.is_ok(), slot < slots, "{:?}: {:?}", edit, reply);
                    if reply.is_ok() {
                        if s == destination {
                            move_before(&mut model[s].tabs, t, slot, |id| *id);
                        } else {
                            model[destination].tabs.insert(slot, tab);
                            remove_tab(&mut model, s, t);
                        }
                    }
                }
                Edit::FocusPane(s, t) | Edit::ExitPane(s, t) => {
                    let s = s % count;
                    let t = t % model[s].tabs.len();
                    let tab = model[s].tabs[t];
                    if matches!(edit, Edit::FocusPane(..)) {
                        prop_assert!(lock(&shared).focus_pane(tab * 10));
                        model[s].selected = tab;
                    } else {
                        // The fixture has layout leaves only, so no child process is killed.
                        lock(&shared).pane_exited(tab * 10);
                        remove_tab(&mut model, s, t);
                    }
                }
            }

            let state = lock(&shared);
            prop_assert_eq!(state.sessions.len(), model.len());
            prop_assert_eq!((state.next_workspace_id, state.next_tab_id), (3, 33));
            for (si, (actual, expected)) in state.sessions.iter().zip(&model).enumerate() {
                prop_assert_eq!(actual.id, expected.id);
                prop_assert_eq!(actual.windows.iter().map(|w| w.id).collect::<Vec<_>>(), &expected.tabs[..]);
                prop_assert_eq!(actual.windows.get(actual.active).map(|w| w.id), Some(expected.selected));
                for (wi, window) in actual.windows.iter().enumerate() {
                    let pane = window.id * 10;
                    prop_assert_eq!(window.panes(), vec![pane]);
                    prop_assert_eq!(window.active, pane);
                    prop_assert_eq!(window.zoomed, window.id % 10 == 2);
                    prop_assert_eq!(state.locate(pane), Some((si, wi)));
                }
            }
        }
    }
}

fn remove_tab(workspaces: &mut Vec<Workspace>, workspace: usize, tab: usize) {
    let source = &mut workspaces[workspace];
    let removed = source.tabs.remove(tab);
    if source.tabs.is_empty() {
        workspaces.remove(workspace);
    } else if source.selected == removed {
        source.selected = source
            .tabs
            .get(tab)
            .copied()
            .unwrap_or_else(|| *source.tabs.last().unwrap());
    }
}
