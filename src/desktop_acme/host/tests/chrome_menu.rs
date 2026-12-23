use super::keys_rename::{ime_commit, open_new_tab_menu};
use super::*;

#[test]
fn right_click_in_mouse_reporting_terminal_reaches_the_target_pane() {
    use crate::desktop_acme::selection::Selection;
    use crate::desktop_protocol::{MouseProtocol, PointerButton, PointerKind};

    for selection in [
        None,
        Some(Selection::start(1, (0, 0))),
        Some(Selection {
            head: (0, 5),
            dragging: false,
            ..Selection::start(2, (0, 0))
        }),
    ] {
        let (mut host, sent) = host();
        host.app.selection = selection;
        let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
        frame
            .panes
            .iter_mut()
            .find(|p| p.pane_id == 1)
            .unwrap()
            .modes
            .mouse_protocol = MouseProtocol::ButtonMotion;
        host.paint(1280.0, 800.0);
        let rect = host
            .hits
            .iter()
            .find(|h| h.action == UiAction::PaneBody(1))
            .unwrap()
            .rect;
        let point = (rect[0] + 20.0, rect[1] + 20.0);
        let target = host.app.pane(1).unwrap().0;
        let (row, col) = host.cell_at(1, point).unwrap();
        sent.lock().unwrap().clear();
        host.pointer_button(true, point, 1);
        host.pointer_button(false, point, 1);
        assert!(host.menu.is_none());
        assert!(matches!(sent.lock().unwrap().as_slice(), [
        GuiAction::Pointer { target: press_target, row: press_row, col: press_col, button: PointerButton::Right, kind: PointerKind::Press, .. },
        GuiAction::Pointer { target: release_target, row: release_row, col: release_col, button: PointerButton::Right, kind: PointerKind::Release, .. }
    ] if *press_target == target && *release_target == target && i32::from(*press_row) == row && i32::from(*press_col) == col && i32::from(*release_row) == row && i32::from(*release_col) == col));
        assert_eq!(host.app.selection, selection);
        assert!(host.app.copy_request.is_none());
    }
}

#[test]
fn shift_right_click_opens_menu_in_mouse_reporting_terminal() {
    let (mut host, sent) = host();
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    frame
        .panes
        .iter_mut()
        .find(|p| p.pane_id == 1)
        .unwrap()
        .modes
        .mouse_protocol = crate::desktop_protocol::MouseProtocol::ButtonMotion;
    host.paint(1280.0, 800.0);
    let rect = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneBody(1))
        .unwrap()
        .rect;
    let point = (rect[0] + 20.0, rect[1] + 20.0);
    sent.lock().unwrap().clear();
    host.shift = true;
    host.pointer_button(true, point, 1);
    host.pointer_button(false, point, 1);
    assert!(matches!(
        host.menu.unwrap().kind,
        MenuKind::Context {
            target: ContextTarget::Pane(1),
            ..
        }
    ));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn shift_drag_selection_copies_via_mouse_menu_in_mouse_reporting_terminal() {
    let (mut host, sent) = host();
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    frame
        .panes
        .iter_mut()
        .find(|p| p.pane_id == 1)
        .unwrap()
        .modes
        .mouse_protocol = crate::desktop_protocol::MouseProtocol::ButtonMotion;
    host.paint(1280.0, 800.0);
    let rect = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneBody(1))
        .unwrap()
        .rect;
    let point = (rect[0] + 5.0, rect[1] + 5.0);
    let end = (point.0 + 40.0, point.1);
    sent.lock().unwrap().clear();
    host.shift = true;
    host.pointer_button(true, point, 0);
    host.pointer_moved(end);
    host.pointer_button(false, end, 0);
    host.shift = false;
    assert!(
        host.app
            .selection
            .as_ref()
            .is_some_and(|s| s.pane_id == 1 && !s.is_empty())
    );
    host.pointer_button(true, point, 1);
    host.pointer_button(false, point, 1);
    assert!(matches!(
        host.menu.unwrap().kind,
        MenuKind::Context {
            target: ContextTarget::Pane(1),
            ..
        }
    ));
    host.paint(1280.0, 800.0);
    let rect = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::SelectMenuItem(0))
        .unwrap()
        .rect;
    let copy = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    host.pointer_button(true, copy, 0);
    host.pointer_button(false, copy, 0);
    assert!(
        host.app
            .copy_request
            .as_ref()
            .is_some_and(|text| !text.is_empty())
    );
    assert!(host.app.selection.is_none());
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn right_clicking_terminal_opens_a_menu_without_pasting_or_sending_input() {
    let (mut host, sent) = host();
    host.paint(1280.0, 800.0);
    let rect = host
        .hits
        .iter()
        .find(|hit| hit.action == UiAction::PaneBody(1))
        .unwrap()
        .rect;
    let point = (rect[0] + 20.0, rect[1] + 20.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 1);
    host.pointer_button(false, point, 1);
    assert!(host.menu.is_some(), "right click opens a context menu");
    assert!(host.app.paste_request.is_none());
    assert!(sent.lock().unwrap().is_empty());
    host.event(key_event(PlatformKey::Escape));
    assert!(host.menu.is_none());
}

#[test]
fn context_pane_actions_use_the_clicked_pane_and_close_requires_confirmation() {
    let (mut host, sent) = host();
    host.app.clipboard_probe = || crate::clipboard::ClipboardKind::Text;
    host.app.state.agents.push(AgentRow {
        pane_id: 2,
        tab_id: 1,
        title: "second".into(),
        state: PaneState::Idle,
    });
    for choice in [1, 2, 3] {
        host.paint(1280.0, 800.0);
        let r = host
            .hits
            .iter()
            .find(|hit| hit.action == UiAction::PaneBody(2))
            .unwrap()
            .rect;
        let point = (r[0] + 20.0, r[1] + 20.0);
        sent.lock().unwrap().clear();
        host.pointer_button(true, point, 1);
        host.pointer_button(false, point, 1);
        assert!(matches!(
            host.menu.unwrap().kind,
            MenuKind::Context {
                target: ContextTarget::Pane(2),
                ..
            }
        ));
        assert_eq!(host.active_pane(), Some(1));
        host.select_menu_item(choice);
        assert!(host.menu.is_none());
        match choice {
            1 => {
                assert!(
                    matches!(host.app.paste_request.take(), Some(PasteRequest::Text(target)) if target.pane_id == 2)
                );
                assert!(sent.lock().unwrap().is_empty());
            }
            2 => assert!(matches!(
                sent.lock().unwrap().as_slice(),
                [GuiAction::NewPaneAt { pane_id: 2 }]
            )),
            _ => {
                assert!(matches!(host.dialog, Dialog::ClosePane { pane_id: 2, .. }));
                assert!(sent.lock().unwrap().is_empty());
            }
        }
    }
}

#[test]
fn context_copy_preserves_selection_until_copy_and_outside_click_is_inert() {
    use crate::desktop_acme::selection::Selection;
    let (mut host, sent) = host();
    host.app.selection = Some(Selection {
        head: (0, 5),
        dragging: false,
        ..Selection::start(1, (0, 0))
    });
    host.paint(1280.0, 800.0);
    let r = host
        .hits
        .iter()
        .find(|hit| hit.action == UiAction::PaneBody(1))
        .unwrap()
        .rect;
    let point = (r[0] + 20.0, r[1] + 20.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 1);
    host.pointer_button(false, point, 1);
    assert!(host.app.selection.is_some());
    assert!(host.app.copy_request.is_none());
    host.select_menu_item(0);
    assert!(!host.app.copy_request.as_ref().unwrap().is_empty());
    assert!(host.app.selection.is_none());
    host.paint(1280.0, 800.0);
    host.pointer_button(true, point, 1);
    host.pointer_button(false, point, 1);
    host.paint(1280.0, 800.0);
    host.pointer_button(true, (1200.0, 760.0), 0);
    host.pointer_button(false, (1200.0, 760.0), 0);
    assert!(host.menu.is_none());
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn tab_context_menu_routes_rename_and_close_without_executing_on_open() {
    for choice in [1, 2] {
        let (mut host, sent) = host();
        host.paint(1280.0, 800.0);
        let r = host
            .hits
            .iter()
            .find(|h| h.action == UiAction::SwitchTab(1))
            .unwrap()
            .rect;
        let point = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        sent.lock().unwrap().clear();
        host.pointer_button(true, point, 1);
        host.pointer_button(false, point, 1);
        assert!(matches!(
            host.menu.unwrap().kind,
            MenuKind::Context {
                target: ContextTarget::Tab(1),
                ..
            }
        ));
        assert!(sent.lock().unwrap().is_empty());
        host.select_menu_item(choice);
        if choice == 1 {
            assert!(matches!(host.dialog, Dialog::Rename(_)));
            assert_eq!(host.app.rename_id, Some(1));
        } else {
            assert!(matches!(host.dialog, Dialog::CloseTab { tab_id: 1, .. }));
        }
        assert!(sent.lock().unwrap().is_empty());
    }
}

#[test]
fn new_pane_toolbar_click_dispatches_once() {
    let (mut host, sent) = host();
    host.paint(1280.0, 800.0);
    let r = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::NewPane)
        .unwrap()
        .rect;
    let point = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_button(false, point, 0);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::NewPane]
    ));
}

#[test]
fn clicking_statusbar_autofocus_sends_one_toggle_without_terminal_input() {
    let (mut host, sent) = host();
    host.app.state.autofocus = "off".into();
    host.paint(1280.0, 800.0);
    let rect = host
        .hits
        .iter()
        .find(|hit| hit.action == UiAction::ToggleAutofocus)
        .expect("AutoFocus has a hit target")
        .rect;
    let point = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_button(false, point, 0);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::ToggleAutofocus]
    ));
    assert_eq!(
        host.app.state.autofocus, "off",
        "wait for daemon confirmation"
    );
}

#[test]
fn real_hubs_and_profiles_populate_new_tab_menu_with_local_fallback() {
    use crate::desktop_model::{ConnectionState, HubInfo};
    let (mut host, _) = host();
    let fallback = host.chrome_model(false).new_tab_menu;
    assert_eq!(fallback.entries.len(), 1);
    assert_eq!(fallback.entries[0].id, "local:default");
    assert!(fallback.entries[0].enabled);
    host.app.state.hubs = vec![
        HubInfo {
            id: "local".into(),
            label: "Local".into(),
            lan: false,
            connection: ConnectionState::Connected,
            profiles: vec!["local-work".into()],
            accounts: Vec::new(),
        },
        HubInfo {
            id: "m1".into(),
            label: "devbox".into(),
            lan: true,
            connection: ConnectionState::Connected,
            profiles: vec!["cx1".into(), "cx2".into()],
            accounts: Vec::new(),
        },
        HubInfo {
            id: "m2".into(),
            label: "offline".into(),
            lan: true,
            connection: ConnectionState::Unavailable,
            profiles: vec!["paused".into()],
            accounts: Vec::new(),
        },
    ];
    let menu = host.chrome_model(false).new_tab_menu;
    assert_eq!(
        menu.entries
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        vec![
            "local:default",
            "local\u{1f}local-work",
            "m1\u{1f}",
            "m1\u{1f}cx1",
            "m1\u{1f}cx2",
            "m2\u{1f}",
            "m2\u{1f}paused"
        ]
    );
    assert!(menu.entries[..5].iter().all(|row| row.enabled));
    assert!(menu.entries[5..].iter().all(|row| !row.enabled));
}

#[test]
fn opening_new_tab_menu_refreshes_hubs_but_closing_it_does_not() {
    let (mut host, sent) = host();
    host.run_action(UiAction::ToggleNewTabMenu);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RefreshHubs]
    ));
    host.run_action(UiAction::ToggleNewTabMenu);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RefreshHubs]
    ));
    host.run_action(UiAction::ToggleNewTabMenu);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RefreshHubs, GuiAction::RefreshHubs]
    ));
}

#[test]
fn new_tab_menu_routes_real_hub_profile_and_ignores_disabled_or_unknown_rows() {
    use crate::desktop_model::{ConnectionState, HubInfo};
    let (mut host, sent) = host();
    host.app.state.hubs = vec![
        HubInfo {
            id: "m1".into(),
            label: "devbox".into(),
            lan: true,
            connection: ConnectionState::Connected,
            profiles: vec!["cx1".into()],
            accounts: Vec::new(),
        },
        HubInfo {
            id: "m2".into(),
            label: "offline".into(),
            lan: true,
            connection: ConnectionState::Unavailable,
            profiles: vec!["paused".into()],
            accounts: Vec::new(),
        },
    ];
    host.run_action(UiAction::NewTabFrom("m1\u{1f}cx1".into()));
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::SwitchHub { hub }, GuiAction::NewTabWith { profile:Some(profile), account: None }] if hub == "m1" && profile == "cx1")
    );
    sent.lock().unwrap().clear();
    host.run_action(UiAction::NewTabFrom("m2\u{1f}paused".into()));
    host.run_action(UiAction::NewTabFrom("unknown\u{1f}cx1".into()));
    assert!(sent.lock().unwrap().is_empty());
    host.app.state.active_hub = "m1".into();
    host.run_action(UiAction::NewTabFrom("m1\u{1f}".into()));
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::NewTabWith {
            profile: None,
            account: None
        }]
    ));
    sent.lock().unwrap().clear();
    host.run_action(UiAction::NewTabFrom("local:default".into()));
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::SwitchHub { hub }, GuiAction::NewTab] if hub == "local")
    );
}

#[test]
fn new_tab_menu_lists_one_default_shell_row_per_account_and_routes_it() {
    use crate::desktop_model::{ConnectionState, HubInfo};
    let (mut host, sent) = host();
    host.app.state.hubs = vec![HubInfo {
        id: "local".into(),
        label: "Local".into(),
        lan: false,
        connection: ConnectionState::Connected,
        profiles: vec!["codex".into()],
        accounts: vec!["personal".into(), "work".into()],
    }];
    let menu = NewTabMenu::from_hubs(&host.app.state.hubs);
    let rows: Vec<_> = menu
        .entries
        .iter()
        .map(|e| (e.id.as_str(), e.profile.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("local:default", "Default shell"),
            ("local\u{1f}codex", "codex"),
            ("local\u{1f}\u{1f}personal", "Default shell · @personal"),
            ("local\u{1f}\u{1f}work", "Default shell · @work"),
        ]
    );
    host.run_action(UiAction::NewTabFrom("local\u{1f}\u{1f}work".into()));
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::NewTabWith { profile: None, account: Some(account) }] if account == "work"
    ));
    sent.lock().unwrap().clear();
    // A profile row still starts the default login.
    host.run_action(UiAction::NewTabFrom("local\u{1f}codex".into()));
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::NewTabWith { profile: Some(profile), account: None }] if profile == "codex"
    ));
    sent.lock().unwrap().clear();
    host.run_action(UiAction::NewTabFrom("local\u{1f}\u{1f}gone".into()));
    assert!(
        sent.lock().unwrap().is_empty(),
        "an account that is not listed is never sent"
    );
}

#[test]
fn remote_tabs_receive_host_badges_and_local_tabs_do_not() {
    use crate::desktop_model::{ConnectionState, HubInfo};
    let (mut host, _) = host();
    host.app.state.hubs = vec![HubInfo {
        id: "m1".into(),
        label: "devbox".into(),
        lan: true,
        connection: ConnectionState::Connected,
        profiles: vec![],
        accounts: Vec::new(),
    }];
    host.app.state.active_hub = "m1".into();
    let model = host.chrome_model(false);
    assert!(!model.tabs.is_empty());
    assert!(model.tabs.iter().all(|tab| tab.host
        == Some(HostBadge {
            name: "devbox".into(),
            hue: chrome::host_hue("devbox")
        })));
    host.app.state.active_hub = "local".into();
    assert!(
        host.chrome_model(false)
            .tabs
            .iter()
            .all(|tab| tab.host.is_none())
    );
}

#[test]
fn every_enabled_real_new_tab_row_has_its_selection_hit() {
    use crate::desktop_model::{ConnectionState, HubInfo};
    let (mut host, _) = host();
    host.app.state.hubs = vec![
        HubInfo {
            id: "local".into(),
            label: "Local".into(),
            lan: false,
            connection: ConnectionState::Connected,
            profiles: vec!["cx".into()],
            accounts: Vec::new(),
        },
        HubInfo {
            id: "m1".into(),
            label: "devbox".into(),
            lan: true,
            connection: ConnectionState::Connected,
            profiles: vec!["remote".into()],
            accounts: Vec::new(),
        },
        HubInfo {
            id: "m2".into(),
            label: "offline".into(),
            lan: true,
            connection: ConnectionState::Unavailable,
            profiles: vec![],
            accounts: Vec::new(),
        },
    ];
    open_new_tab_menu(&mut host);
    for (index, entry) in host
        .chrome_model(false)
        .new_tab_menu
        .entries
        .iter()
        .enumerate()
    {
        assert_eq!(
            host.hits
                .iter()
                .any(|hit| hit.action == UiAction::SelectMenuItem(index)),
            entry.enabled
        );
    }
}

#[test]
fn chrome_projection_starts_collapsed_and_uses_existing_agent_metadata() {
    let (mut host, _) = host();
    let model = host.chrome_model(false);
    assert!(model.tree.iter().all(|w| !w.expanded));
    let agent = &model.agents[0];
    assert_eq!(agent.agent.as_deref(), Some("codex"));
    assert_eq!(agent.project, "CrewDesk");
    assert_eq!(agent.title, "Review changes");
    assert_eq!(agent.observed_secs, 0);
    host.run_action(UiAction::ToggleNode(NodeKey::Workspace(1)));
    assert!(host.chrome_model(false).tree[0].expanded);
    host.run_action(UiAction::ToggleNode(NodeKey::Workspace(1)));
    assert!(!host.chrome_model(false).tree[0].expanded);
}

#[test]
fn resolved_agent_pastes_are_not_lost_in_one_wake() {
    for second_agent in [Some("codex"), None] {
        let (mut host, sent) = host();
        host.clipboard_reader = || Ok(Some(vec![PathBuf::from("C:/queued image.png")]));
        let frame = host.app.state.frame.as_ref().unwrap();
        let target = |index: usize| GridTarget {
            daemon_epoch: frame.daemon_epoch.clone(),
            pane_id: frame.panes[index].pane_id,
            grid_epoch: frame.panes[index].grid_epoch,
        };
        let first = target(0);
        let second = target(1);
        host.clipboard_paths
            .0
            .send(ClipboardResult::Agent(
                first.clone(),
                crate::clipboard::ClipboardKind::Image,
                Ok(None),
            ))
            .unwrap();
        host.clipboard_paths
            .0
            .send(ClipboardResult::Agent(
                second.clone(),
                crate::clipboard::ClipboardKind::Image,
                Ok(second_agent.map(str::to_owned)),
            ))
            .unwrap();
        host.wake();
        // A fast reader may already have been consumed by that same wake.
        while sent.lock().unwrap().len() < 2 {
            let result = host
                .clipboard_paths
                .1
                .recv_timeout(Duration::from_secs(2))
                .expect("every resolved path paste must reach its target");
            host.clipboard_paths.0.send(result).unwrap();
            host.wake();
        }
        let actions = sent.lock().unwrap();
        assert_eq!(
            actions.len(),
            2,
            "both user paste gestures must reach their original targets"
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, GuiAction::Paste { target, .. } if target == &first))
        );
        if second_agent.is_some() {
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, GuiAction::Key { target, .. } if target == &second))
            );
        } else {
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, GuiAction::Paste { target, .. } if target == &second))
            );
        }
    }
}

#[test]
fn local_elapsed_resets_on_state_change_absence_and_daemon_epoch() {
    let (mut host, _) = host();
    host.chrome_model(false);
    host.agent_observations.1.get_mut(&1).unwrap().1 = Instant::now() - Duration::from_secs(65);
    assert!(host.chrome_model(false).agents[0].observed_secs >= 65);
    host.app.state.agents[0].state = PaneState::Blocked;
    let blocked = host.chrome_model(false);
    assert_eq!(blocked.agents[0].state, PaneState::Blocked);
    assert_eq!(blocked.agents[0].observed_secs, 0);
    host.agent_observations.1.get_mut(&1).unwrap().1 = Instant::now() - Duration::from_secs(65);
    Arc::make_mut(host.app.state.frame.as_mut().unwrap()).daemon_epoch = "replacement".into();
    assert_eq!(host.chrome_model(false).agents[0].observed_secs, 0);
    host.app.state.agents.clear();
    host.chrome_model(false);
    assert!(host.agent_observations.1.is_empty());
}

#[test]
fn moving_inside_a_header_repaints_state_hover_without_a_timer() {
    let (mut host, _) = host();
    host.app.window_focused = false;
    host.app.sync_caret();
    host.paint(1280.0, 800.0);
    assert!(host.background_poll_interval().is_none());
    let frame = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::FocusPane(1))
        .unwrap()
        .rect;
    let close = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::ClosePane(1))
        .unwrap()
        .rect;
    let title = (frame[0] + 70.0, frame[1] + 13.0);
    let state = (close[0] - 15.0, frame[1] + 13.0);
    host.pointer.pos = Some(title);
    assert!(
        host.pointer_moved(state),
        "entering the state glyph requests a frame"
    );
    assert!(
        host.pointer_moved(title),
        "leaving the state glyph removes its label"
    );
}

#[test]
fn agent_timer_requires_visible_working_agent_and_stops_for_idle_or_modal() {
    let (mut host, _) = host();
    for tab in &mut Arc::make_mut(host.app.state.frame.as_mut().unwrap()).tabs {
        tab.state = None;
    }
    assert!(host.agent_timer_running());
    host.app.state.agents[0].state = PaneState::Blocked;
    assert!(!host.agent_timer_running());
    host.app.state.agents[0].state = PaneState::Idle;
    assert!(!host.agent_timer_running());
    host.app.state.agents[0].state = PaneState::Working;
    host.sidebar_mode = SidebarMode::Hidden;
    assert!(
        host.agent_timer_running(),
        "header and tab animation remains visible without the sidebar"
    );
    host.app.state.agents[0].state = PaneState::Idle;
    Arc::make_mut(host.app.state.frame.as_mut().unwrap()).tabs[0].state = Some(PaneState::Working);
    assert!(
        host.agent_timer_running(),
        "a working tab also animates when its idle pane is zoomed"
    );
    host.sidebar_mode = SidebarMode::Expanded;
    host.app.window_focused = false;
    assert!(!host.agent_timer_running());
    host.app.window_focused = true;
    host.set_dialog(Dialog::Settings);
    assert!(!host.agent_timer_running());
}

#[test]
fn workspace_selection_uses_switch_tab_and_recent_toggle_is_local() {
    let (mut host, sent) = host();
    Arc::make_mut(host.app.state.frame.as_mut().unwrap()).active_tab = Some(2);
    host.run_action(UiAction::SelectWorkspace(1));
    assert!(matches!(
        sent.lock().unwrap().last(),
        Some(GuiAction::SwitchTab { tab_id: 2 })
    ));
    host.run_action(UiAction::SelectWorkspace(2));
    assert_eq!(
        sent.lock().unwrap().len(),
        1,
        "no fabricated tab for an empty workspace"
    );
    assert!(host.app.local_notice.as_deref().unwrap().contains("no tab"));
    host.run_action(UiAction::ToggleRecent);
    assert!(host.chrome_model(false).recent_collapsed);
    host.run_action(UiAction::ToggleRecent);
    assert!(!host.chrome_model(false).recent_collapsed);
}

#[test]
fn settings_and_machines_are_real_modal_entries_without_backend_execution() {
    let (mut host, sent) = host();
    host.run_action(UiAction::OpenSettings);
    assert_eq!(host.dialog, Dialog::Settings);
    assert!(host.app.modal);
    host.run_action(UiAction::ToggleLanguage);
    assert!(host.app.zh);
    let size = host.painter.mono_size;
    host.run_action(UiAction::FontZoom(1));
    assert!(host.painter.mono_size > size);
    host.run_action(UiAction::ToggleSnap);
    assert!(!host.app.snap);
    host.run_action(UiAction::OpenMachines);
    assert_eq!(host.dialog, Dialog::Machines(Default::default()));
    host.dialog_key(PlatformKey::Escape, None, None, false);
    assert_eq!(host.dialog, Dialog::None);
    assert!(!host.app.modal);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn restart_hub_requires_local_connected_frame_and_cancellation_sends_nothing() {
    let (mut host, sent) = host();
    host.app.state.connection = ConnectionState::Connected;
    host.run_action(UiAction::OpenRestartHub);
    assert!(matches!(host.dialog, Dialog::RestartHub { .. }));
    host.dialog_key(PlatformKey::Escape, None, None, false);
    assert_eq!(host.dialog, Dialog::None);
    assert!(sent.lock().unwrap().is_empty());
    host.app.state.active_hub = "remote".into();
    host.run_action(UiAction::OpenRestartHub);
    assert_eq!(host.dialog, Dialog::None);
    host.app.state.active_hub = "local".into();
    host.app.state.connection = ConnectionState::Disconnected;
    host.run_action(UiAction::OpenRestartHub);
    assert_eq!(host.dialog, Dialog::None);
    host.app.state.connection = ConnectionState::Connected;
    host.app.state.frame = None;
    host.run_action(UiAction::OpenRestartHub);
    assert_eq!(host.dialog, Dialog::None);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn restart_hub_consumes_confirmation_and_rejects_stale_epoch() {
    let (mut host, sent) = host();
    host.app.state.connection = ConnectionState::Connected;
    let epoch = host.app.state.frame.as_ref().unwrap().daemon_epoch.clone();
    host.run_action(UiAction::OpenRestartHub);
    host.dialog_key(PlatformKey::Tab, None, None, false);
    host.dialog_key(PlatformKey::Enter, None, None, false);
    host.run_action(UiAction::ConfirmRestartHub);
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::RestartHub { expected_epoch }] if *expected_epoch == epoch)
    );
    sent.lock().unwrap().clear();
    host.run_action(UiAction::OpenRestartHub);
    Arc::make_mut(host.app.state.frame.as_mut().unwrap()).daemon_epoch = "new epoch".into();
    host.dialog_key(PlatformKey::Tab, None, None, false);
    host.dialog_key(PlatformKey::Enter, None, None, false);
    assert!(sent.lock().unwrap().is_empty());
    assert_eq!(host.dialog, Dialog::None);
    assert!(host.app.local_notice.is_some());
}

#[test]
fn restarting_hub_disables_menu_and_status_reports_result() {
    let (mut host, _) = host();
    host.app.state.connection = ConnectionState::Connected;
    assert!(host.chrome_model(false).can_restart_hub);
    host.app.state.hub_restart = HubRestartStatus::Restarting;
    host.app.local_notice = Some("resize rejected".into());
    let model = host.chrome_model(false);
    assert!(!model.can_restart_hub);
    assert!(model.notice.contains("Restarting"));
    host.run_action(UiAction::OpenRestartHub);
    assert_eq!(host.dialog, Dialog::None);
    host.app.local_notice = None;
    host.app.state.hub_restart = HubRestartStatus::Completed;
    assert!(host.chrome_model(false).notice.contains("restarted"));
    host.app.state.hub_restart = HubRestartStatus::Failed("failure".into());
    assert!(host.chrome_model(false).notice.contains("failure"));
    // A settled success yields to later daemon notices; a failure does not.
    host.app.state.notice = Some("Delivery uncertain; do not retry automatically".into());
    host.app.state.hub_restart = HubRestartStatus::Completed;
    assert!(
        host.chrome_model(false)
            .notice
            .contains("Delivery uncertain")
    );
    host.app.state.hub_restart = HubRestartStatus::Failed("failure".into());
    assert!(host.chrome_model(false).notice.contains("failure"));
}

#[test]
fn held_enter_after_restart_confirmation_never_reaches_terminal() {
    let (mut host, sent) = host();
    host.app.state.connection = ConnectionState::Connected;
    host.run_action(UiAction::OpenRestartHub);
    host.event(key_event(PlatformKey::Tab));
    host.event(key_event(PlatformKey::Enter));
    let mut repeat = key_event(PlatformKey::Enter);
    if let PlatformEvent::Key { repeat, .. } = &mut repeat {
        *repeat = true;
    }
    host.event(repeat);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RestartHub { .. }]
    ));
    let mut release = key_event(PlatformKey::Enter);
    if let PlatformEvent::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    host.event(release);
    host.event(key_event(PlatformKey::Enter));
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RestartHub { .. }, GuiAction::Key { .. }]
    ));
}

#[test]
fn held_enter_opening_restart_from_menu_does_not_confirm_it() {
    let (mut host, sent) = host();
    host.app.state.connection = ConnectionState::Connected;
    host.run_action(UiAction::ToggleOverflowMenu);
    let restart_index = host
        .current_menu_items()
        .iter()
        .position(|item| item.action == UiAction::OpenRestartHub)
        .unwrap();
    host.set_menu_selection(restart_index);
    host.event(key_event(PlatformKey::Enter));
    assert!(matches!(host.dialog, Dialog::RestartHub { .. }));
    let mut repeat = key_event(PlatformKey::Enter);
    if let PlatformEvent::Key { repeat, .. } = &mut repeat {
        *repeat = true;
    }
    host.event(repeat);
    assert!(matches!(host.dialog, Dialog::RestartHub { .. }));
    assert!(sent.lock().unwrap().is_empty());
    let mut release = key_event(PlatformKey::Enter);
    if let PlatformEvent::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    host.event(release);
    host.event(key_event(PlatformKey::Tab));
    host.event(key_event(PlatformKey::Enter));
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RestartHub { .. }]
    ));
}

fn repeat_of(key: PlatformKey) -> PlatformEvent {
    let mut event = key_event(key);
    if let PlatformEvent::Key { repeat, .. } = &mut event {
        *repeat = true;
    }
    event
}

#[test]
fn held_enter_never_confirms_quit() {
    // Opened from the menu by the same press, and opened any other way while Enter is down.
    for from_menu in [true, false] {
        let (mut host, sent) = host();
        if from_menu {
            host.run_action(UiAction::ToggleOverflowMenu);
            let quit = host
                .current_menu_items()
                .iter()
                .position(|item| item.action == UiAction::OpenQuit)
                .unwrap();
            host.set_menu_selection(quit);
            host.event(key_event(PlatformKey::Enter));
        } else {
            host.run_action(UiAction::OpenQuit);
        }
        assert_eq!(host.dialog, Dialog::Quit, "from_menu={from_menu}");
        sent.lock().unwrap().clear();
        for _ in 0..3 {
            host.event(repeat_of(PlatformKey::Enter));
        }
        assert_eq!(host.dialog, Dialog::Quit, "from_menu={from_menu}");
        assert!(sent.lock().unwrap().is_empty());
        assert!(!host.requests.contains(&WindowRequest::Close));
    }
}

#[test]
fn held_enter_that_closed_a_dialog_never_reaches_the_terminal() {
    for dialog in [
        Dialog::About,
        Dialog::Settings,
        Dialog::ClosePane {
            pane_id: 1,
            title: "p".into(),
        },
        Dialog::CloseTab {
            tab_id: 1,
            title: "t".into(),
            panes: None,
            is_last: false,
        },
    ] {
        let (mut host, sent) = host();
        host.set_dialog(dialog.clone());
        host.event(key_event(PlatformKey::Enter));
        assert_eq!(host.dialog, Dialog::None, "{dialog:?}");
        sent.lock().unwrap().clear();
        host.event(repeat_of(PlatformKey::Enter));
        assert!(sent.lock().unwrap().is_empty(), "{dialog:?}");
    }
}

#[test]
fn destructive_dialogs_start_on_the_safe_button_and_tab_reaches_the_other() {
    for key in [PlatformKey::Enter, PlatformKey::Space] {
        for back in [false, true] {
            let (mut host, sent) = host();
            host.run_action(UiAction::OpenQuit);
            assert_eq!(host.dialog_focus, Some(UiAction::CloseDialog));
            host.event(key_event(key));
            assert_eq!(host.dialog, Dialog::None, "{key:?} cancels by default");
            assert!(sent.lock().unwrap().is_empty());
            host.event(release(key));
            host.run_action(UiAction::OpenQuit);
            host.shift = back;
            host.dialog_key(PlatformKey::Tab, None, None, false);
            assert_eq!(host.dialog_focus, Some(UiAction::QuitAll));
            host.dialog_key(key, None, None, false);
            assert!(matches!(
                sent.lock().unwrap().as_slice(),
                [GuiAction::QuitAll]
            ));
        }
    }
    for dialog in [
        Dialog::ClosePane {
            pane_id: 1,
            title: "p".into(),
        },
        Dialog::CloseTab {
            tab_id: 1,
            title: "t".into(),
            panes: None,
            is_last: false,
        },
    ] {
        let (mut host, sent) = host();
        host.set_dialog(dialog.clone());
        host.dialog_key(PlatformKey::Enter, None, None, false);
        assert_eq!(host.dialog, Dialog::None, "{dialog:?}");
        assert!(sent.lock().unwrap().is_empty());
        host.set_dialog(dialog.clone());
        host.dialog_key(PlatformKey::Tab, None, None, false);
        host.dialog_key(PlatformKey::Enter, None, None, false);
        assert_eq!(sent.lock().unwrap().len(), 1, "{dialog:?}");
    }
}

#[test]
fn tab_walks_a_field_and_its_buttons_and_typing_returns_to_the_field() {
    let (mut host, sent) = host();
    host.run_action(UiAction::RenameTab(1));
    assert_eq!(host.dialog_focus, None, "starts in the field");
    let tab = |host: &mut Host, back| {
        host.shift = back;
        host.dialog_key(PlatformKey::Tab, None, None, false);
        host.dialog_focus.clone()
    };
    assert_eq!(tab(&mut host, false), Some(UiAction::CloseDialog));
    assert_eq!(tab(&mut host, false), Some(UiAction::SubmitRename));
    assert_eq!(tab(&mut host, false), None, "around to the field");
    assert_eq!(tab(&mut host, true), Some(UiAction::SubmitRename));
    host.shift = false;
    host.dialog_key(PlatformKey::Other, Some("x"), None, false);
    assert_eq!(host.dialog_focus, None);
    let Dialog::Rename(field) = &host.dialog else {
        panic!("still renaming")
    };
    assert!(field.text.ends_with('x'));
    assert!(sent.lock().unwrap().is_empty());
    assert_eq!(tab(&mut host, false), Some(UiAction::CloseDialog));
    host.dialog_key(PlatformKey::Enter, None, None, false);
    assert_eq!(host.dialog, Dialog::None);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn ctrl_shift_p_opens_the_overflow_menu_without_reaching_the_terminal() {
    let (mut host, sent) = host();
    let mut chord = key_event(PlatformKey::Other);
    if let PlatformEvent::Key {
        ctrl,
        shift,
        character,
        ..
    } = &mut chord
    {
        *ctrl = true;
        *shift = true;
        *character = Some("P".into());
    }
    host.event(chord);
    assert_eq!(host.menu.map(|open| open.kind), Some(MenuKind::Overflow));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn right_clicking_a_workspace_row_renames_that_workspace() {
    let (mut host, sent) = host();
    host.paint(1280.0, 800.0);
    let row = host
        .hits
        .iter()
        .find(|hit| hit.action == UiAction::SelectWorkspace(2))
        .expect("the sidebar lists workspace 2")
        .rect;
    host.pointer_button(true, (row[0] + row[2] / 2.0, row[1] + row[3] / 2.0), 1);
    let items = host.current_menu_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].action, UiAction::RenameWorkspace(2));
    sent.lock().unwrap().clear();
    host.event(key_event(PlatformKey::Enter));
    let Dialog::RenameWorkspace(field) = &host.dialog else {
        panic!("no rename dialog: {:?}", host.dialog)
    };
    assert_eq!(field.text, "Luna");
    host.event(release(PlatformKey::Enter));
    host.event(ime_commit("2"));
    host.event(key_event(PlatformKey::Enter));
    assert!(matches!(sent.lock().unwrap().as_slice(),
        [GuiAction::RenameWorkspace { workspace_id: 2, name }] if name == "Luna2"));
}

fn release(key: PlatformKey) -> PlatformEvent {
    let mut event = key_event(key);
    if let PlatformEvent::Key { pressed, .. } = &mut event {
        *pressed = false;
    }
    event
}

fn click_hit(host: &mut Host, action: &UiAction) {
    let rect = host
        .hits
        .iter()
        .find(|hit| &hit.action == action)
        .unwrap_or_else(|| panic!("no hit for {action:?}"))
        .rect;
    let point = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    host.pointer_button(true, point, 0);
    host.pointer_button(false, point, 0);
}

#[test]
fn toggle_sidebar_cycles_expanded_rail_and_reopens_from_hidden() {
    let (mut host, _) = host();
    assert_eq!(host.sidebar_mode, SidebarMode::Expanded);
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(host.sidebar_mode, SidebarMode::Rail);
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(host.sidebar_mode, SidebarMode::Expanded);
    host.run_action(UiAction::SetSidebar(SidebarMode::Hidden));
    assert_eq!(host.sidebar_mode, SidebarMode::Hidden);
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(host.sidebar_mode, SidebarMode::Expanded);
    host.run_action(UiAction::SetSidebar(SidebarMode::Rail));
    assert_eq!(host.sidebar_mode, SidebarMode::Rail);
}

#[test]
fn sidebar_mode_is_saved_and_restored_through_prefs() {
    let dir = std::env::temp_dir().join(format!("crewdesk-rail-{}", std::process::id()));
    let path = dir.join("desktop-prefs.json");
    let (host, _) = host();
    let mut host = host.with_prefs(Some(path.clone()));
    host.run_action(UiAction::ToggleSidebar);
    assert_eq!(Prefs::load(&path).sidebar_mode, SidebarMode::Rail);
    let (fresh, _) = self::host();
    assert_eq!(
        fresh.with_prefs(Some(path.clone())).sidebar_mode,
        SidebarMode::Rail
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rail_clicks_focus_the_agent_expand_and_open_settings() {
    let (mut host, sent) = host();
    host.run_action(UiAction::SetSidebar(SidebarMode::Rail));
    host.paint(1280.0, 800.0);
    let layout = chrome::layout(1280.0, 800.0, SidebarMode::Rail);
    assert_eq!(layout.rail.map(|r| r[2]), Some(52.0));
    assert!(
        host.hits
            .iter()
            .all(|hit| !matches!(hit.action, UiAction::Layout(_) | UiAction::OpenMachines))
    );
    sent.lock().unwrap().clear();
    click_hit(
        &mut host,
        &UiAction::FocusAgent {
            tab_id: 1,
            pane_id: 1,
        },
    );
    assert!(
        !sent.lock().unwrap().is_empty(),
        "clicking the rail icon focuses the pane like the sidebar row"
    );
    assert_eq!(host.sidebar_mode, SidebarMode::Rail);
    click_hit(&mut host, &UiAction::OpenSettings);
    assert_eq!(host.dialog, Dialog::Settings);
    host.set_dialog(Dialog::None);
    click_hit(&mut host, &UiAction::SetSidebar(SidebarMode::Expanded));
    assert_eq!(host.sidebar_mode, SidebarMode::Expanded);
}

#[test]
fn agent_model_focused_follows_the_active_pane() {
    let (mut host, _) = host();
    host.app.state.agents.push(AgentRow {
        pane_id: 2,
        tab_id: 1,
        title: "second".into(),
        state: PaneState::Idle,
    });
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    frame.active_pane = Some(2);
    let model = host.chrome_model(false);
    let focused: Vec<(u64, bool)> = model
        .agents
        .iter()
        .map(|a| (a.pane_id, a.focused))
        .collect();
    assert!(focused.contains(&(2, true)), "{focused:?}");
    assert!(
        focused.iter().filter(|(_, f)| *f).count() == 1,
        "{focused:?}"
    );
}
