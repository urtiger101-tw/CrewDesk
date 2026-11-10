use super::keys_rename::open_new_tab_menu;
use super::*;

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
        },
        HubInfo {
            id: "m1".into(),
            label: "devbox".into(),
            lan: true,
            connection: ConnectionState::Connected,
            profiles: vec!["cx1".into(), "cx2".into()],
        },
        HubInfo {
            id: "m2".into(),
            label: "offline".into(),
            lan: true,
            connection: ConnectionState::Unavailable,
            profiles: vec!["paused".into()],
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
        },
        HubInfo {
            id: "m2".into(),
            label: "offline".into(),
            lan: true,
            connection: ConnectionState::Unavailable,
            profiles: vec!["paused".into()],
        },
    ];
    host.run_action(UiAction::NewTabFrom("m1\u{1f}cx1".into()));
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::SwitchHub { hub }, GuiAction::NewTabWith { profile:Some(profile) }] if hub == "m1" && profile == "cx1")
    );
    sent.lock().unwrap().clear();
    host.run_action(UiAction::NewTabFrom("m2\u{1f}paused".into()));
    host.run_action(UiAction::NewTabFrom("unknown\u{1f}cx1".into()));
    assert!(sent.lock().unwrap().is_empty());
    host.app.state.active_hub = "m1".into();
    host.run_action(UiAction::NewTabFrom("m1\u{1f}".into()));
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::NewTabWith { profile: None }]
    ));
    sent.lock().unwrap().clear();
    host.run_action(UiAction::NewTabFrom("local:default".into()));
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::SwitchHub { hub }, GuiAction::NewTab] if hub == "local")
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
        },
        HubInfo {
            id: "m1".into(),
            label: "devbox".into(),
            lan: true,
            connection: ConnectionState::Connected,
            profiles: vec!["remote".into()],
        },
        HubInfo {
            id: "m2".into(),
            label: "offline".into(),
            lan: true,
            connection: ConnectionState::Unavailable,
            profiles: vec![],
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
    host.sidebar_open = false;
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
    host.sidebar_open = true;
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
