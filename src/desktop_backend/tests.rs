use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn clipboard_target() -> grid::GridTarget {
    grid::GridTarget {
        daemon_epoch: "paste-epoch".into(),
        pane_id: 9,
        grid_epoch: 1,
    }
}

#[test]
fn clipboard_agent_uses_canonical_claude_kind_despite_alice_display_name() {
    let value = serde_json::json!({
        "epoch": "paste-epoch",
        "agents": [{
            "pane_id": "p9",
            "agent": {"agent": "claude", "name": "Alice"},
            "display": {"agent": "Alice"},
            "label": "Alice",
        }],
    });
    assert_eq!(
        clipboard_agent_snapshot(&clipboard_target(), value).unwrap(),
        Some("claude".into())
    );
}

#[test]
fn clipboard_agent_does_not_treat_shell_codex_label_as_a_kind() {
    for agents in [
        serde_json::json!([]),
        serde_json::json!([{
            "pane_id": "p9",
            "agent": null,
            "detected_agent": null,
            "display": {"agent": "codex"},
            "label": "codex",
        }]),
    ] {
        let value = serde_json::json!({"epoch": "paste-epoch", "agents": agents});
        assert_eq!(
            clipboard_agent_snapshot(&clipboard_target(), value).unwrap(),
            None
        );
    }
}

#[test]
fn clipboard_agent_prefers_explicit_kind_then_detected_kind_for_the_target() {
    for (reported, expected) in [
        (serde_json::json!({"agent": "claude"}), "claude"),
        (serde_json::Value::Null, "codex"),
    ] {
        let value = serde_json::json!({
            "epoch": "paste-epoch",
            "agents": [
                {"pane_id": "p8", "agent": {"agent": "opencode"}},
                {
                    "pane_id": "p9",
                    "agent": reported,
                    "detected_agent": {"agent": "codex"},
                },
            ],
        });
        assert_eq!(
            clipboard_agent_snapshot(&clipboard_target(), value).unwrap(),
            Some(expected.into())
        );
    }
}

#[test]
fn clipboard_agent_rejects_wrong_epoch_or_invalid_snapshot() {
    for value in [
        serde_json::json!({"epoch": "another-daemon", "agents": []}),
        serde_json::json!({"epoch": "paste-epoch", "agents": "wrong shape"}),
        serde_json::json!({"agents": []}),
    ] {
        assert!(clipboard_agent_snapshot(&clipboard_target(), value).is_err());
    }
}

fn handle(counter: Arc<AtomicUsize>) -> (SessionsHandle, mpsc::Receiver<Message>) {
    let (sender, receiver) = mpsc::sync_channel(QUEUE);
    let shared = Arc::new(Mutex::new(Shared {
        endpoint: None,
        state: GuiState::default(),
        changed: false,
        closed: false,
        stream: None,
        repaint: Some(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })),
        request_id: 1,
        input_seq: 0,
        limits: grid::GridLimits::default(),
        capabilities: Vec::new(),
        sessions: Vec::new(),
        nonce_seed: std::collections::hash_map::RandomState::new(),
        session_refresh: None,
        wake_writer: sender,
        session_generation: 0,
        resume_requests: BTreeMap::new(),
        rename_request: None,
    }));
    (SessionsHandle { shared }, receiver)
}

fn startup_requests(
    sessions: serde_json::Value,
    launch_cwd: Option<String>,
) -> Vec<crate::api::Request> {
    use interprocess::local_socket::{
        GenericFilePath, GenericNamespaced, ListenerOptions, prelude::*,
    };

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let endpoint = format!("crewdesk-startup-{}-{nanos}.sock", std::process::id());
    let name = if GenericNamespaced::is_supported() {
        endpoint.clone().to_ns_name::<GenericNamespaced>().unwrap()
    } else {
        std::env::temp_dir()
            .join(&endpoint)
            .to_fs_name::<GenericFilePath>()
            .unwrap()
    };
    let listener = ListenerOptions::new().name(name).create_sync().unwrap();
    let request_count = if sessions.as_array().unwrap().is_empty() {
        2
    } else {
        1
    };
    let worker = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for index in 0..request_count {
            let stream = listener.accept().unwrap();
            let mut io = &stream;
            let message = grid::read_frame::<ClientMsg>(&mut io, grid::MAX_FRAME_BYTES).unwrap();
            let ClientMsg::Hello(Command::Api(request)) = message else {
                panic!("startup must use the API request boundary");
            };
            requests.push(request);
            let value = if index == 0 {
                serde_json::json!({"sessions": sessions})
            } else {
                serde_json::json!({})
            };
            grid::write_frame(
                &mut io,
                &ServerMsg::Api(Ok(crate::api::Reply::Json(value))),
                grid::MAX_FRAME_BYTES,
            )
            .unwrap();
        }
        requests
    });
    let (handle, _receiver) = handle(Arc::new(AtomicUsize::new(0)));
    handle.shared.lock().unwrap().endpoint = Some(endpoint);
    assert_eq!(startup(&handle.shared, launch_cwd), Ok(()));
    worker.join().unwrap()
}

#[test]
fn startup_creates_first_workspace_in_gui_launch_directory() {
    let launch_cwd = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let requests = startup_requests(serde_json::json!([]), Some(launch_cwd.clone()));
    assert!(matches!(requests[0], crate::api::Request::SessionList));
    let crate::api::Request::Workspace(crate::workspace::Request::WorkspaceCreate { cwd, .. }) =
        &requests[1]
    else {
        panic!("empty desktop startup must create its first workspace");
    };
    assert_eq!(cwd.as_deref(), Some(launch_cwd.as_str()));
}

#[test]
fn startup_preserves_existing_workspace_without_creating_another() {
    let requests = startup_requests(
        serde_json::json!([{"id": "existing-workspace"}]),
        Some("unused-launch-directory".into()),
    );
    assert!(matches!(
        requests.as_slice(),
        [crate::api::Request::SessionList]
    ));
}

#[test]
fn startup_keeps_hub_default_when_no_local_launch_directory_is_supplied() {
    let requests = startup_requests(serde_json::json!([]), None);
    assert!(matches!(
        &requests[1],
        crate::api::Request::Workspace(crate::workspace::Request::WorkspaceCreate {
            cwd: None,
            ..
        })
    ));
}

fn entry(title: &str) -> SessionEntry {
    SessionEntry {
        row: RecentRow {
            id: "synthetic-key".into(),
            title: title.into(),
            agent: "Codex".into(),
            project: "fixture".into(),
            activity: String::new(),
            activity_source: crate::desktop_sessions::ActivitySource::Unknown,
            message_count: None,
            resume_unavailable: None,
            generic_title: false,
            activity_at: None,
            stale: false,
        },
    }
}

#[test]
fn unchanged_and_stale_index_results_do_not_repaint_or_replace_newer_rows() {
    let counter = Arc::new(AtomicUsize::new(0));
    let (handle, _) = handle(counter.clone());
    handle.publish_snapshot(
        vec![entry("latest")],
        SessionIndexState::Ready,
        Vec::new(),
        20,
    );
    handle.publish_snapshot(
        vec![entry("latest")],
        SessionIndexState::Ready,
        Vec::new(),
        21,
    );
    handle.publish_snapshot(
        vec![entry("stale")],
        SessionIndexState::Ready,
        Vec::new(),
        19,
    );
    assert_eq!(counter.load(Ordering::SeqCst), 1);
    assert_eq!(
        handle.shared.lock().unwrap().state.recent[0].title,
        "latest"
    );
}

#[test]
fn disconnect_wakes_an_idle_writer_without_waiting_for_another_user_action() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    disconnected(&handle.shared, false);
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Detach { .. }
    ));
    assert!(handle.shared.lock().unwrap().closed);
}

#[test]
fn configured_control_queue_rejects_missing_capability_local_stale_and_unconfirmed_actions() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    let parser = vt100::Parser::new(1, 1, 0);
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.state.frame = Some(Arc::new(grid::GridFrame {
            daemon_epoch: "fixture".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols: 1, rows: 1 },
            workspaces: Vec::new(),
            tabs: Vec::new(),
            pane_metadata: Vec::new(),
            active_workspace: Some(1),
            active_tab: Some(1),
            active_pane: Some(9),
            focus: grid::FocusState::default(),
            layouts: Vec::new(),
            panes: vec![grid::pane_from_screen(9, 1, 1, 1, parser.screen()).unwrap()],
        }));
        s.state.controls = Some(Arc::new(grid::GridControls {
            next_attention: None,
            revision: 42,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![grid::GridControl {
                id: "fixture-control".into(),
                key: "F1".into(),
                label: "close".into(),
                label_zh_tw: "關閉".into(),
                action: grid::GridControlAction::Core,
                confirmation: true,
            }],
            bindings: Vec::new(),
        }));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    let invoke = |revision, pane_id, confirmed| GuiAction::InvokeControl {
        revision,
        id: "fixture-control".into(),
        pane_id,
        confirmed,
    };
    assert!(backend.send(invoke(42, 9, true)).is_err());
    handle
        .shared
        .lock()
        .unwrap()
        .capabilities
        .push("controls".into());
    assert!(backend.send(invoke(41, 9, true)).is_err());
    assert!(backend.send(invoke(42, 3, true)).is_err());
    assert!(backend.send(invoke(42, 9, false)).is_err());
    assert!(receiver.try_recv().is_err());
    backend.send(invoke(42, 9, true)).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::InvokeControl {
                input_seq: 1,
                confirmed: true,
                ..
            },
            ..
        }
    ));
    {
        let mut s = handle.shared.lock().unwrap();
        Arc::make_mut(s.state.controls.as_mut().unwrap()).buttons[0].action =
            grid::GridControlAction::Copy { page_up: false };
    }
    assert!(backend.send(invoke(42, 9, true)).is_err());
    {
        let mut s = handle.shared.lock().unwrap();
        let control = &mut Arc::make_mut(s.state.controls.as_mut().unwrap()).buttons[0];
        control.action = grid::GridControlAction::Core;
        control.confirmation = false;
        Arc::make_mut(s.state.controls.as_mut().unwrap()).next_attention =
            Some("fixture-control".into());
    }
    backend.send(invoke(42, 9, false)).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::InvokeControl {
                input_seq: 2,
                confirmed: false,
                ..
            },
            ..
        }
    ));
    assert!(
        backend
            .send(GuiAction::SetCopyBuffer {
                text: "x".repeat(grid::GridLimits::default().max_text_bytes as usize + 1)
            })
            .is_err()
    );
    backend
        .send(GuiAction::SetCopyBuffer {
            text: "explicit selection".into(),
        })
        .unwrap();
    assert!(
        matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::SetCopyBuffer { text }, .. } if text == "explicit selection")
    );
    assert!(receiver.try_recv().is_err());
}

/// One workspace with one tab (4) and its pane, so rename actions resolve.
fn rename_frame() -> grid::GridFrame {
    let parser = vt100::Parser::new(1, 1, 0);
    grid::GridFrame {
        daemon_epoch: "rename-fixture".into(),
        view_revision: 1,
        viewport: grid::Viewport { cols: 1, rows: 1 },
        workspaces: vec![grid::WorkspaceMeta {
            workspace_id: 11,
            name: "Workspace A".into(),
        }],
        tabs: vec![grid::TabMeta {
            state: None,
            tab_id: 4,
            workspace_id: 11,
            title: "Tab A".into(),
        }],
        pane_metadata: Vec::new(),
        active_workspace: Some(11),
        active_tab: Some(4),
        active_pane: Some(9),
        focus: grid::FocusState::default(),
        layouts: Vec::new(),
        panes: vec![grid::pane_from_screen(9, 1, 1, 1, parser.screen()).unwrap()],
    }
}

#[test]
fn context_new_pane_uses_explicit_target_and_rejects_missing_panes() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    let mut frame = rename_frame();
    let mut other = frame.panes[0].clone();
    other.pane_id = 3;
    frame.panes.push(other);
    {
        let mut shared = handle.shared.lock().unwrap();
        shared.state.connection = ConnectionState::Connected;
        shared.capabilities = vec!["new_pane".into()];
        shared.state.frame = Some(Arc::new(frame));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    backend.send(GuiAction::NewPaneAt { pane_id: 3 }).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::NewPane { pane_id: 3, .. },
            ..
        }
    ));
    assert!(backend.send(GuiAction::NewPaneAt { pane_id: 999 }).is_err());
    assert!(receiver.try_recv().is_err());
    backend.send(GuiAction::NewPane).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::NewPane { pane_id: 9, .. },
            ..
        }
    ));
}

#[test]
fn autofocus_toggle_uses_the_confirmed_frame_state_and_current_pane() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    for enabled in [false, true] {
        let mut frame = rename_frame();
        frame.focus.autofocus = enabled;
        {
            let mut shared = handle.shared.lock().unwrap();
            shared.state.connection = ConnectionState::Connected;
            shared.capabilities = vec!["autofocus".into()];
            shared.state.frame = Some(Arc::new(frame));
        }
        backend.send(GuiAction::ToggleAutofocus).unwrap();
        assert!(matches!(receiver.try_recv().unwrap(), Message::Action {
            action: GridAction::SetAutoFocus { pane_id: 9, enabled: next }, ..
        } if next != enabled));
        assert!(receiver.try_recv().is_err());
    }
}

#[test]
fn pane_resize_maps_absolute_boundary_and_is_silent_without_capability() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    let mut frame = rename_frame();
    frame.viewport = grid::Viewport { cols: 81, rows: 41 };
    frame.layouts = vec![
        grid::PaneRect {
            pane_id: 9,
            tab_id: 4,
            col: 0,
            row: 0,
            cols: 40,
            rows: 41,
        },
        grid::PaneRect {
            pane_id: 3,
            tab_id: 4,
            col: 41,
            row: 0,
            cols: 40,
            rows: 41,
        },
    ];
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.state.frame = Some(Arc::new(frame));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    let resize = |tab_id, pane_id, other_pane_id, position| GuiAction::ResizePane {
        tab_id,
        pane_id,
        other_pane_id,
        dir: crate::layout::Dir::H,
        position,
    };
    backend.send(resize(4, 9, 3, Some(48.5))).unwrap();
    assert!(receiver.try_recv().is_err());
    handle
        .shared
        .lock()
        .unwrap()
        .capabilities
        .push("pane_resize".into());
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
        assert!(backend.send(resize(4, 9, 3, Some(value))).is_err());
    }
    for (tab, a, b) in [(99, 9, 3), (4, 99, 3), (4, 9, 99), (4, 9, 9)] {
        assert!(backend.send(resize(tab, a, b, None)).is_err());
    }
    assert!(receiver.try_recv().is_err());
    for position in [Some(48.5), None] {
        backend.send(resize(4, 9, 3, position)).unwrap();
        assert!(matches!(receiver.try_recv().unwrap(), Message::Action {
            daemon_epoch,
            action: GridAction::ResizePane { tab_id: 4, pane_id: 9, other_pane_id: 3, dir: crate::layout::Dir::H, position: actual },
            ..
        } if daemon_epoch == "rename-fixture" && actual == position));
    }
    assert!(receiver.try_recv().is_err());
    // Exercise the real bounded backend queue, not only a host fake.
    for _ in 0..QUEUE {
        backend.send(resize(4, 9, 3, Some(48.5))).unwrap();
    }
    assert_eq!(
        backend.send(resize(4, 9, 3, Some(49.5))).unwrap_err(),
        RESIZE_QUEUE_FULL
    );
    drop(receiver);
    assert_eq!(
        backend.send(resize(4, 9, 3, Some(49.5))).unwrap_err(),
        "Desktop action queue unavailable"
    );
}

#[test]
fn rename_actions_map_to_stable_ids_validate_names_and_require_the_capability() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.state.frame = Some(Arc::new(rename_frame()));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    let tab = |tab_id, name: &str| GuiAction::RenameTab {
        tab_id,
        name: name.into(),
    };
    let workspace = |workspace_id, name: &str| GuiAction::RenameWorkspace {
        workspace_id,
        name: name.into(),
    };
    // The daemon only negotiates capabilities the client advertised, so an
    // unadvertised capability must fail locally instead of silently dropping.
    assert!(backend.send(tab(4, "Build")).is_err());
    handle
        .shared
        .lock()
        .unwrap()
        .capabilities
        .push("rename".into());
    assert!(backend.send(tab(99, "Build")).is_err());
    assert!(backend.send(workspace(99, "Build")).is_err());
    assert!(backend.send(tab(4, "  padded ")).is_err());
    assert!(backend.send(tab(4, "")).is_err());
    assert!(
        backend
            .send(tab(4, &"x".repeat(grid::MAX_DISPLAY_NAME_BYTES + 1)))
            .is_err()
    );
    assert!(backend.send(workspace(11, "control\0char")).is_err());
    assert!(receiver.try_recv().is_err());
    backend.send(tab(4, "Build")).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::RenameTab { tab_id: 4, name },
            ..
        } if name == "Build"
    ));
    backend.send(workspace(11, "主工作區")).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::RenameWorkspace { workspace_id: 11, name },
            ..
        } if name == "主工作區"
    ));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn close_tab_requires_confirmation_a_live_tab_and_the_capability() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.state.frame = Some(Arc::new(rename_frame()));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    let close = |tab_id, confirmed| GuiAction::CloseTab { tab_id, confirmed };
    // Unadvertised capability fails locally, mirroring the rename test.
    assert!(backend.send(close(4, true)).is_err());
    handle
        .shared
        .lock()
        .unwrap()
        .capabilities
        .push("close_tab".into());
    assert!(backend.send(close(4, false)).is_err());
    assert!(backend.send(close(99, true)).is_err());
    assert!(receiver.try_recv().is_err());
    backend.send(close(4, true)).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::CloseTab {
                tab_id: 4,
                confirmed: true,
            },
            ..
        }
    ));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn profile_actions_require_capability_and_preserve_legacy_none() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.state.frame = Some(Arc::new(rename_frame()));
        s.capabilities = vec!["new_pane".into(), "new_tab".into()];
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    assert!(
        backend
            .send(GuiAction::NewPaneWith {
                profile: Some("account-a".into()),
                account: None,
            })
            .is_err()
    );
    assert!(receiver.try_recv().is_err());
    backend.send(GuiAction::NewPane).unwrap();
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Action {
            action: GridAction::NewPane { profile: None, .. },
            ..
        }
    ));
    handle
        .shared
        .lock()
        .unwrap()
        .capabilities
        .push("profile".into());
    backend
        .send(GuiAction::NewPaneWith {
            profile: Some("account-a".into()),
            account: None,
        })
        .unwrap();
    assert!(
        matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::NewPane { profile: Some(profile), .. }, .. } if profile == "account-a")
    );
    backend
        .send(GuiAction::NewTabWith {
            profile: Some("account-b".into()),
            account: None,
        })
        .unwrap();
    assert!(
        matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::NewTab { profile: Some(profile), .. }, .. } if profile == "account-b")
    );
}

#[test]
fn account_actions_require_capability_so_an_old_hub_never_drops_the_account() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.state.frame = Some(Arc::new(rename_frame()));
        s.capabilities = vec!["new_pane".into(), "new_tab".into(), "profile".into()];
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    assert!(
        backend
            .send(GuiAction::NewTabWith {
                profile: None,
                account: Some("work".into()),
            })
            .is_err()
    );
    assert!(receiver.try_recv().is_err());
    handle
        .shared
        .lock()
        .unwrap()
        .capabilities
        .push("account".into());
    backend
        .send(GuiAction::NewTabWith {
            profile: Some("codex".into()),
            account: Some("work".into()),
        })
        .unwrap();
    assert!(
        matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::NewTab { profile: Some(profile), account: Some(account), .. }, .. } if profile == "codex" && account == "work")
    );
    backend
        .send(GuiAction::NewPaneWith {
            profile: None,
            account: Some("work".into()),
        })
        .unwrap();
    assert!(
        matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::NewPane { profile: None, account: Some(account), .. }, .. } if account == "work")
    );
}

#[test]
fn repeated_activation_queues_only_one_resume_until_the_reply() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    {
        let mut state = handle.shared.lock().unwrap();
        state.state.connection = ConnectionState::Connected;
        state.capabilities = vec!["resume".into()];
        state.sessions = vec![entry("Synthetic conversation")];
        state.state.frame = Some(Arc::new(grid::GridFrame {
            daemon_epoch: "synthetic-daemon".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols: 80, rows: 24 },
            workspaces: Vec::new(),
            tabs: Vec::new(),
            pane_metadata: Vec::new(),
            active_workspace: None,
            active_tab: None,
            active_pane: None,
            focus: grid::FocusState::default(),
            layouts: Vec::new(),
            panes: Vec::new(),
        }));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    let action = || GuiAction::Resume {
        id: "synthetic-key".into(),
        new_tab: false,
    };
    assert!(backend.send(action()).is_ok());
    assert!(backend.send(action()).is_err());
    let Message::Resume { request_id, .. } = receiver.try_recv().unwrap() else {
        panic!("expected a single resume request");
    };
    assert!(receiver.try_recv().is_err());
    assert!(
        backend
            .poll()
            .unwrap()
            .pending_resumes
            .contains("synthetic-key")
    );
    let mut reply = grid::GridReply {
        request_id: request_id + 1,
        view_revision: 1,
        workspace_id: None,
        pane_id: None,
        status: grid::DeliveryStatus::Delivered,
        error: None,
    };
    {
        let mut state = handle.shared.lock().unwrap();
        assert!(!state.finish_resume(&reply));
        reply.request_id = request_id;
        reply.status = grid::DeliveryStatus::DeliveryUncertain;
        assert!(!state.finish_resume(&reply));
        assert!(state.state.pending_resumes.contains("synthetic-key"));
    }
    assert!(backend.send(action()).is_err());
    reply.status = grid::DeliveryStatus::Delivered;
    assert!(handle.shared.lock().unwrap().finish_resume(&reply));
    assert!(backend.send(action()).is_ok());
    assert!(matches!(
        receiver.try_recv().unwrap(),
        Message::Resume { .. }
    ));
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Only the matching rename reply settles the latest attempt. A reply
    /// without an error code can still be a definite rejection (b3e8f2b, 3e5521b).
    #[test]
    fn prop_desktop_rename_ignores_unrelated_replies_and_keeps_rejection(
        request_id in 10u64..1000,
        tab in 1u64..19,
        name in "[a-z字]{1,18}",
        stale in prop::collection::vec(1u64..10, 1..7),
    ) {
        let (handle, _outgoing) = handle(Arc::new(AtomicUsize::new(0)));
        let attempt = RenameAttempt { target: grid::RenameTarget::Window, id: tab, name };
        let mut shared = handle.shared.lock().unwrap();
        shared.rename_request = Some((request_id, attempt.clone()));
        let reply = |id| grid::GridReply {
            request_id: id, view_revision: 1, workspace_id: None, pane_id: None,
            status: grid::DeliveryStatus::Rejected, error: None,
        };
        for stale_id in stale {
            prop_assert!(!shared.finish_rename(&reply(stale_id)));
            prop_assert!(shared.state.rename_outcome.is_none());
        }
        prop_assert!(shared.finish_rename(&reply(request_id)));
        let result = shared.state.rename_outcome.as_ref().unwrap();
        prop_assert_eq!(&result.attempt, &attempt);
        prop_assert_eq!(&result.reply, &RenameReply::Rejected(grid::GridError::InvalidRequest));
        prop_assert!(!shared.finish_rename(&reply(request_id)));
    }
}

#[test]
fn rename_answers_are_matched_by_request_id_and_only_the_latest_attempt_settles() {
    let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
    {
        let mut s = handle.shared.lock().unwrap();
        s.state.connection = ConnectionState::Connected;
        s.capabilities.push("rename".into());
        s.state.frame = Some(Arc::new(rename_frame()));
    }
    let mut backend = Backend {
        outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
        shared: handle.shared.clone(),
    };
    let attempt = |name: &str| RenameAttempt {
        target: grid::RenameTarget::Window,
        id: 4,
        name: name.into(),
    };
    let reply = |request_id, status, error| grid::GridReply {
        request_id,
        view_revision: 1,
        workspace_id: Some(11),
        pane_id: None,
        status,
        error,
    };
    let request_of = |receiver: &mpsc::Receiver<Message>| match receiver.try_recv().unwrap() {
        Message::Action {
            request_id,
            action: GridAction::RenameTab { .. },
            ..
        } => request_id,
        _ => panic!("expected a rename action"),
    };
    let rejected = grid::DeliveryStatus::Rejected;
    let invalid = Some(grid::GridError::InvalidRequest);

    backend
        .send(GuiAction::RenameTab {
            tab_id: 4,
            name: "Taken".into(),
        })
        .unwrap();
    let first = request_of(&receiver);
    backend
        .send(GuiAction::RenameTab {
            tab_id: 4,
            name: "Build".into(),
        })
        .unwrap();
    let second = request_of(&receiver);

    // The first attempt was superseded, so its answer cannot settle the second.
    assert!(
        !handle
            .shared
            .lock()
            .unwrap()
            .finish_rename(&reply(first, rejected, invalid))
    );
    assert!(handle.shared.lock().unwrap().state.rename_outcome.is_none());

    // The latest attempt's answer is published once, against that attempt.
    assert!(
        handle
            .shared
            .lock()
            .unwrap()
            .finish_rename(&reply(second, rejected, invalid))
    );
    assert!(!handle.shared.lock().unwrap().finish_rename(&reply(
        second,
        grid::DeliveryStatus::Delivered,
        None
    )));
    wake(&handle.shared);
    let state = backend.poll().unwrap();
    assert_eq!(
        state.rename_outcome,
        Some(RenameOutcome {
            attempt: attempt("Build"),
            reply: RenameReply::Rejected(grid::GridError::InvalidRequest),
        })
    );

    // Sending again clears the published answer before the new one arrives.
    backend
        .send(GuiAction::RenameTab {
            tab_id: 4,
            name: "Build".into(),
        })
        .unwrap();
    assert!(handle.shared.lock().unwrap().state.rename_outcome.is_none());
    let third = request_of(&receiver);
    assert!(handle.shared.lock().unwrap().finish_rename(&reply(
        third,
        grid::DeliveryStatus::Delivered,
        None
    )));
    assert_eq!(
        handle.shared.lock().unwrap().state.rename_outcome,
        Some(RenameOutcome {
            attempt: attempt("Build"),
            reply: RenameReply::Applied,
        })
    );

    // An ambiguous delivery is reported as uncertain, never as applied.
    backend
        .send(GuiAction::RenameTab {
            tab_id: 4,
            name: "Maybe".into(),
        })
        .unwrap();
    let fourth = request_of(&receiver);
    assert!(handle.shared.lock().unwrap().finish_rename(&reply(
        fourth,
        grid::DeliveryStatus::DeliveryUncertain,
        None
    )));
    assert_eq!(
        handle
            .shared
            .lock()
            .unwrap()
            .state
            .rename_outcome
            .as_ref()
            .map(|outcome| outcome.reply.clone()),
        Some(RenameReply::Uncertain)
    );

    // A rejection without an error code is still a rejection, not uncertain.
    backend
        .send(GuiAction::RenameTab {
            tab_id: 4,
            name: "Nope".into(),
        })
        .unwrap();
    let fifth = request_of(&receiver);
    assert!(handle.shared.lock().unwrap().finish_rename(&reply(
        fifth,
        grid::DeliveryStatus::Rejected,
        None
    )));
    assert_eq!(
        handle
            .shared
            .lock()
            .unwrap()
            .state
            .rename_outcome
            .as_ref()
            .map(|outcome| outcome.reply.clone()),
        Some(RenameReply::Rejected(grid::GridError::InvalidRequest))
    );
}
