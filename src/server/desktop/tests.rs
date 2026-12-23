//! Native-grid unit tests.
use super::action::action;
use super::attach::{
    Baseline, SlowFrames, next_transaction, same_content, subagents_update,
    withhold_unfit_subagents,
};
use super::capture::capture;
use super::controls::{control_action, controls, next_attention_target};
use super::export::{export_pane, export_pane_by_clone};
use super::resume::resume;
use super::*;

#[cfg(windows)]
#[test]
fn blocked_private_pipe_input_does_not_hold_the_global_state_lock() {
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    struct SignallingWriter {
        file: std::fs::File,
        started: Option<mpsc::Sender<()>>,
    }
    impl Write for SignallingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if let Some(started) = self.started.take() {
                let _ = started.send(());
            }
            self.file.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }
    let mut read = std::ptr::null_mut();
    let mut write = std::ptr::null_mut();
    // SAFETY: both output pointers are writable, optional security is null, and
    // these new anonymous handles are private to this test (not a Crew socket).
    assert_ne!(
        unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 4096) },
        0
    );
    // SAFETY: successful CreatePipe transferred each distinct handle to this scope.
    let _reader = unsafe { std::fs::File::from_raw_handle(read) };
    // SAFETY: write is the other owned CreatePipe handle and has not been wrapped.
    let file = unsafe { std::fs::File::from_raw_handle(write) };
    let (started_tx, started_rx) = mpsc::channel();
    let writer = super::super::input_writer::QueuedWriter::new(Box::new(SignallingWriter {
        file,
        started: Some(started_tx),
    }))
    .unwrap();
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.panes.get_mut(&9).unwrap().writer = writer;
    let epoch = state.events.epoch().to_owned();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["paste"]);
    client.acknowledged.insert(9, version);
    let (wake, _wake_receiver) = mpsc::sync_channel(1);
    client.wake = wake;
    state.desktop.clients.insert(1, client);
    let shared = Arc::new(Mutex::new(state));
    let paste_shared = shared.clone();
    let paste = std::thread::spawn(move || {
        action(
            &paste_shared,
            1,
            GridClientMessage::Paste {
                request_id: 1,
                target: GridTarget {
                    daemon_epoch: epoch,
                    pane_id: 9,
                    grid_epoch: version.grid,
                },
                input_seq: 1,
                text: "x".repeat(256 * 1024),
            },
        )
    });
    started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    let doctor_shared = shared.clone();
    let (doctor_tx, doctor_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = crate::api::handle(&doctor_shared, crate::api::Request::ServerDoctor);
        let _ = doctor_tx.send(result);
    });
    assert!(
        doctor_rx
            .recv_timeout(Duration::from_millis(750))
            .unwrap()
            .is_ok()
    );
    assert!(matches!(
        paste.join().unwrap().unwrap(),
        GridServerMessage::Reply(GridReply {
            status: DeliveryStatus::DeliveryUncertain,
            ..
        })
    ));
}

fn subscription(capabilities: &[&str]) -> Subscription {
    let (wake, _) = mpsc::sync_channel(1);
    Subscription {
        workspace: 1,
        viewport: Viewport { cols: 80, rows: 24 },
        limits: GridLimits::default(),
        capabilities: capabilities.iter().map(|value| (*value).into()).collect(),
        dirty: Arc::new(AtomicBool::new(false)),
        clipboard: Arc::new(Mutex::new(None)),
        closed: Arc::new(AtomicBool::new(false)),
        wake,
        acknowledged: BTreeMap::new(),
        scroll: HashMap::new(),
        composition: None,
        input: InputSequence::default(),
        focus: ClientFocus::default(),
    }
}

#[test]
fn configured_controls_reuse_defaults_and_report_every_unsupported_default_binding() {
    use crate::commands::Cmd;
    let mut state = super::super::test_state();
    let (model, commands) = controls(&state).unwrap();
    assert_eq!(model.buttons.len(), 12);
    assert!(matches!(
        commands["toolbar:2"],
        Cmd::SplitWindow {
            horizontal: true,
            ..
        }
    ));
    assert!(matches!(
        commands["toolbar:3"],
        Cmd::SplitWindow {
            horizontal: false,
            ..
        }
    ));
    assert_eq!(
        model.buttons[6].action,
        GridControlAction::Copy { page_up: false }
    );
    assert_eq!(
        model.buttons[8].action,
        GridControlAction::Choose {
            windows_only: false
        }
    );
    assert!(model.buttons[9].confirmation);
    // Only the two documented refusals remain unavailable: the prefix bindings
    // named in docs/team/crewdesk/compat/brief.md are native now.
    let unsupported: std::collections::BTreeSet<_> = model
        .bindings
        .iter()
        .filter(|binding| {
            matches!(
                binding.control.action,
                GridControlAction::Unavailable { .. }
            )
        })
        .map(|binding| binding.key.as_str())
        .collect();
    assert_eq!(unsupported, [":", "R"].into_iter().collect());
    let renamed: std::collections::BTreeMap<_, _> = model
        .bindings
        .iter()
        .filter_map(|binding| match binding.control.action {
            GridControlAction::Rename { target } => Some((binding.key.as_str(), target)),
            _ => None,
        })
        .collect();
    assert_eq!(
        renamed,
        [(',', RenameTarget::Window), ('$', RenameTarget::Session)]
            .into_iter()
            .map(|(key, target)| {
                let key = match key {
                    ',' => ",",
                    _ => "$",
                };
                (key, target)
            })
            .collect::<std::collections::BTreeMap<&str, _>>()
    );
    for key in ["Tab", "BTab", "a", "(", ")", "&", "r"] {
        let binding = model
            .bindings
            .iter()
            .find(|binding| binding.key == key)
            .unwrap_or_else(|| panic!("missing binding {key}"));
        assert_eq!(binding.control.action, expected_control(key), "{key}");
    }
    assert_eq!(
        model
            .bindings
            .iter()
            .find(|binding| binding.key == "?")
            .unwrap()
            .control
            .action,
        GridControlAction::ListKeys
    );
    state.desktop.view_revision = 999;
    assert_eq!(controls(&state).unwrap().0.revision, model.revision);
    state.bindings.insert("F4".into(), "next-window".into());
    state.bindings.remove("c");
    let changed = controls(&state).unwrap().0;
    assert_ne!(changed.revision, model.revision);
    assert!(changed.bindings.iter().any(|binding| binding.key == "F4"));
    assert!(!changed.bindings.iter().any(|binding| binding.key == "c"));
    state.cfg.theme.preset = "aurora".into();
    state.bindings = state.cfg.bindings().0;
    let aurora = controls(&state).unwrap().0;
    // Aurora binds n to the now-native next-attention; b stays unsupported.
    assert!(
        aurora
            .bindings
            .iter()
            .any(|binding| binding.key == "n" && binding.control.action == GridControlAction::Core)
    );
    assert!(aurora.bindings.iter().any(|binding| binding.key == "b"
        && matches!(
            binding.control.action,
            GridControlAction::Unavailable { .. }
        )));
    for key in ["N", "B"] {
        assert!(aurora.bindings.iter().any(|binding| binding.key == key
            && !matches!(
                binding.control.action,
                GridControlAction::Unavailable { .. }
            )));
    }
}

#[test]
fn custom_controls_keep_labels_and_hide_server_owned_launch_text() {
    let mut state = super::super::test_state();
    state.cfg.toolbar_buttons = vec![crate::config::ToolbarButton {
        label: "Build / 建置".into(),
        command: "new-window --command 'echo PRIVATE_CONFIGURED_TEXT'".into(),
    }];
    let (model, _) = controls(&state).unwrap();
    assert_eq!(model.buttons[0].label, "Build / 建置");
    assert_eq!(model.buttons[0].label_zh_tw, model.buttons[0].label);
    assert_eq!(model.buttons[0].action, GridControlAction::Core);
    assert!(
        !serde_json::to_string(&model)
            .unwrap()
            .contains("PRIVATE_CONFIGURED_TEXT")
    );
    state.cfg.toolbar_buttons[0].command =
        "new-window --command 'echo DIFFERENT_PRIVATE_TEXT'".into();
    assert_ne!(controls(&state).unwrap().0.revision, model.revision);
    for index in 0..257 {
        state
            .bindings
            .insert(format!("fixture-{index}"), "next-pane".into());
    }
    assert_eq!(controls(&state).unwrap_err(), GridError::LimitExceeded);
}

#[test]
fn core_controls_require_capability_current_configuration_target_and_confirmation() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    let epoch = state.events.epoch().to_owned();
    let revision = controls(&state).unwrap().0.revision;
    let shared = Arc::new(Mutex::new(state));
    let invoke = |id: &str, revision, pane_id, confirmed, input_seq| GridClientMessage::Action {
        request_id: input_seq,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: id.into(),
            pane_id,
            confirmed,
            input_seq,
        },
    };
    assert_eq!(
        action(&shared, 1, invoke("toolbar:4", revision + 1, 9, false, 1)),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(
        action(&shared, 1, invoke("toolbar:6", revision, 9, false, 1)),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(
        action(&shared, 1, invoke("toolbar:9", revision, 9, false, 1)),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(
        action(&shared, 1, invoke("toolbar:4", revision, 3, false, 1)),
        Err(GridError::StaleTarget)
    );
    assert!(shared.lock().unwrap().sessions[0].windows[0].zoomed);
    action(&shared, 1, invoke("toolbar:4", revision, 9, false, 1)).unwrap();
    assert!(!shared.lock().unwrap().sessions[0].windows[0].zoomed);
    {
        let mut state = shared.lock().unwrap();
        let version = state.desktop.panes[&9];
        state
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .acknowledged
            .insert(9, version);
    }
    assert_eq!(
        action(&shared, 1, invoke("toolbar:4", revision, 9, false, 1)),
        Err(GridError::WrongSequence)
    );
    action(&shared, 1, invoke("toolbar:4", revision, 9, false, 2)).unwrap();
    assert!(shared.lock().unwrap().sessions[0].windows[0].zoomed);
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .capabilities
        .clear();
    assert_eq!(
        action(&shared, 1, invoke("toolbar:4", revision, 9, false, 3)),
        Err(GridError::UnsupportedCapability)
    );
}

#[test]
fn explicit_copy_buffer_is_bounded_and_does_not_enter_shared_copy_or_change_history() {
    let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
    state.desktop.clients.insert(1, subscription(&["controls"]));
    let epoch = state.events.epoch().to_owned();
    let before: Vec<_> = state
        .panes
        .iter()
        .map(|(id, pane)| {
            (
                *id,
                pane.parser.screen().contents(),
                pane.parser.screen().scrollback(),
                pane.copy.is_some(),
            )
        })
        .collect();
    let shared = Arc::new(Mutex::new(state));
    let set = |text| GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch.clone(),
        action: GridAction::SetCopyBuffer { text },
    };
    action(&shared, 1, set("explicit local selection".into())).unwrap();
    assert_eq!(
        action(
            &shared,
            1,
            set("x".repeat(GridLimits::default().max_text_bytes as usize + 1))
        ),
        Err(GridError::LimitExceeded)
    );
    let state = shared.lock().unwrap();
    assert_eq!(state.buffer.as_deref(), Some("explicit local selection"));
    for (id, contents, scroll, copy) in before {
        assert_eq!(state.panes[&id].parser.screen().contents(), contents);
        assert_eq!(state.panes[&id].parser.screen().scrollback(), scroll);
        assert_eq!(state.panes[&id].copy.is_some(), copy);
    }
    assert_eq!(input.load(Ordering::SeqCst), 0);
}

#[test]
fn daemon_paste_buffer_uses_checked_input_sequence_and_writer_receipt() {
    let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
    state
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(b"\x1b[?2004h");
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, state.desktop.panes[&9]);
    state.desktop.clients.insert(1, client);
    state.buffer = Some("daemon buffer".into());
    let epoch = state.events.epoch().to_owned();
    let revision = controls(&state).unwrap().0.revision;
    let shared = Arc::new(Mutex::new(state));
    let paste = |input_seq| GridClientMessage::Action {
        request_id: input_seq,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: "toolbar:7".into(),
            pane_id: 9,
            confirmed: false,
            input_seq,
        },
    };
    let GridServerMessage::Reply(response) = action(&shared, 1, paste(1)).unwrap() else {
        panic!("expected receipt");
    };
    assert_eq!(response.status, DeliveryStatus::Delivered);
    let expected = grid::paste_bytes("daemon buffer", true, &GridLimits::default())
        .unwrap()
        .len();
    assert_eq!(input.load(Ordering::SeqCst), expected);
    assert_eq!(action(&shared, 1, paste(1)), Err(GridError::WrongSequence));
    shared.lock().unwrap().buffer =
        Some("x".repeat(GridLimits::default().max_text_bytes as usize + 1));
    assert_eq!(action(&shared, 1, paste(2)), Err(GridError::LimitExceeded));
    assert_eq!(input.load(Ordering::SeqCst), expected);
}

#[test]
fn native_composition_and_tui_typing_share_the_existing_focus_guard() {
    let now = Instant::now();
    let session = super::super::test_session("native", 80, 24, 1);
    let mut hub = Hub::default();
    let mut client = subscription(&["autofocus"]);
    client.composition = Some(GridTarget {
        daemon_epoch: "epoch".into(),
        pane_id: 1,
        grid_epoch: 1,
    });
    hub.clients.insert(1, client);
    let edge = Edge {
        pane: 2,
        generation: 4,
        status: crate::api::Status::Blocked,
    };
    let candidate = autofocus::Candidate {
        edge,
        session: 1,
        window: 1,
        enabled: true,
        agent: true,
        changes_shared_view: true,
    };
    let policy = Policy {
        mode: autofocus::Mode::On,
        scope: autofocus::Scope::Session,
        idle: Duration::from_secs(1),
        dwell: Duration::from_secs(1),
    };
    let viewers = hub.autofocus_viewers(std::slice::from_ref(&session));
    let viewer = viewers[0];
    assert_eq!(viewer.id, NATIVE_VIEWER_BIT | 1);
    assert_eq!(
        decide(&[edge], &[candidate], &viewer, &viewers, policy, now),
        (None, Some(edge))
    );
    hub.clients.get_mut(&1).unwrap().composition = None;
    let viewer = hub.autofocus_viewers(std::slice::from_ref(&session))[0];
    let tui = Viewer {
        id: 2,
        session: 1,
        window: 1,
        pane: 1,
        last_input: Some(now),
        last_jump: None,
        guarded: false,
    };
    assert_eq!(
        decide(&[edge], &[candidate], &viewer, &[viewer, tui], policy, now),
        (None, Some(edge))
    );
    let later = now + Duration::from_secs(2);
    assert_eq!(
        decide(
            &[edge],
            &[candidate],
            &viewer,
            &[viewer, tui],
            policy,
            later
        ),
        (Some(2), None)
    );
}

#[test]
fn native_jump_records_dwell_and_consumes_only_the_selected_edge() {
    let now = Instant::now();
    let session = super::super::test_session("native", 80, 24, 1);
    let selected = Edge {
        pane: 2,
        generation: 1,
        status: crate::api::Status::Blocked,
    };
    let remaining = Edge {
        pane: 3,
        generation: 2,
        status: crate::api::Status::Done,
    };
    let mut hub = Hub::default();
    let mut client = subscription(&["autofocus"]);
    client.focus.queue = vec![selected, remaining];
    hub.clients.insert(1, client);
    let viewers = hub.autofocus_viewers(std::slice::from_ref(&session));
    hub.note_shared_jump(&viewers, 2, true, now);
    let focus = &hub.clients[&1].focus;
    assert_eq!(focus.prior, Some(1));
    assert_eq!(focus.last_jump, Some(now));
    assert_eq!(focus.queue, vec![remaining]);
    let viewer = hub.autofocus_viewers(std::slice::from_ref(&session))[0];
    let policy = Policy {
        mode: autofocus::Mode::On,
        scope: autofocus::Scope::Session,
        idle: Duration::from_secs(1),
        dwell: Duration::from_secs(1),
    };
    let mut candidate = autofocus::Candidate {
        edge: remaining,
        session: 1,
        window: 1,
        enabled: true,
        agent: false,
        changes_shared_view: true,
    };
    assert!(
        !eligible(remaining, &candidate, &viewer, policy),
        "Done is restricted to agent candidates"
    );
    candidate.agent = true;
    assert_eq!(
        decide(&focus.queue, &[candidate], &viewer, &[viewer], policy, now),
        (None, Some(remaining))
    );
    assert_eq!(
        decide(
            &focus.queue,
            &[candidate],
            &viewer,
            &[viewer],
            policy,
            now + Duration::from_secs(2)
        ),
        (Some(3), None)
    );
}

#[test]
fn native_history_guard_tracks_visible_panes_and_ignores_closed_subscriptions() {
    let session = super::super::test_session("native", 80, 24, 1);
    let mut hub = Hub::default();
    let mut client = subscription(&["autofocus"]);
    client.scroll.insert(99, ScrollPin::new(2, 2, 1));
    hub.clients.insert(1, client);
    assert!(!hub.autofocus_viewers(std::slice::from_ref(&session))[0].guarded);
    hub.clients
        .get_mut(&1)
        .unwrap()
        .scroll
        .insert(1, ScrollPin::new(2, 2, 1));
    assert!(hub.autofocus_viewers(std::slice::from_ref(&session))[0].guarded);
    hub.clients[&1].closed.store(true, Ordering::Release);
    assert!(hub.autofocus_viewers(&[session]).is_empty());
}

#[test]
fn disabling_global_focus_clears_native_pending_edges_without_ansi_clients() {
    let mut state = super::super::test_state();
    state.cfg.auto_focus = autofocus::Mode::Off;
    let mut client = subscription(&["autofocus"]);
    client.focus.queue.push(Edge {
        pane: 2,
        generation: 1,
        status: crate::api::Status::Blocked,
    });
    client.focus.notified = Some((2, 1));
    state.desktop.clients.insert(1, client);
    assert!(!state.desktop_autofocus_update(&[], Instant::now()));
    assert!(state.desktop.clients[&1].focus.queue.is_empty());
    assert_eq!(state.desktop.clients[&1].focus.notified, None);
    assert!(state.clients.is_empty());
}

#[test]
fn queue_refresh_replaces_stale_generations_and_preserves_independent_viewer_edges() {
    let stale = Edge {
        pane: 2,
        generation: 1,
        status: crate::api::Status::Blocked,
    };
    let fresh = Edge {
        generation: 2,
        ..stale
    };
    let candidate = Candidate {
        edge: fresh,
        session: 1,
        window: 1,
        enabled: true,
        agent: true,
        changes_shared_view: true,
    };
    let independent = Viewer {
        id: 3,
        session: 2,
        window: 2,
        pane: 3,
        last_input: None,
        last_jump: None,
        guarded: false,
    };
    let policy = Policy {
        mode: autofocus::Mode::On,
        scope: autofocus::Scope::All,
        idle: Duration::from_secs(1),
        dwell: Duration::from_secs(1),
    };
    let mut focus = ClientFocus {
        queue: vec![stale],
        ..Default::default()
    };
    refresh_focus_queue(&mut focus, &[fresh], &[candidate], &independent, policy);
    refresh_focus_queue(&mut focus, &[fresh], &[candidate], &independent, policy);
    assert_eq!(focus.queue, vec![fresh]);
    // It is independently attached, so a jump within workspace 1 does not
    // consume this viewer's pending generation before its own decision.
    assert_eq!(
        decide(
            &focus.queue,
            &[candidate],
            &independent,
            &[independent],
            policy,
            Instant::now()
        ),
        (Some(2), None)
    );
}

#[test]
fn enabling_native_autofocus_rechecks_existing_attention_once_with_guards() {
    for (status, reported) in [
        (crate::api::Status::Done, true),
        (crate::api::Status::Done, false),
        (crate::api::Status::Blocked, true),
    ] {
        let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
        state.cfg.auto_focus = autofocus::Mode::Off;
        state.sessions[0].windows[0].zoomed = false;
        if reported {
            report_attention(&mut state, &[(3, status)]);
        } else {
            let pane = state.panes.get_mut(&3).unwrap();
            pane.detected_agent = Some(crate::agent_detection::Detection {
                agent: "claude".into(),
                process_id: 1003,
                executable: "claude.exe".into(),
                evidence: "test-process-detection",
            });
            pane.last_output = Instant::now() - Duration::from_secs(60);
            pane.attention = true;
        }
        state
            .desktop
            .clients
            .insert(1, subscription(&["autofocus"]));
        state.autofocus_update(Instant::now());
        assert_eq!(state.active_pane(0), 9);
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id: 1,
                daemon_epoch: epoch.clone(),
                action: GridAction::SetAutoFocus {
                    pane_id: 9,
                    enabled: true,
                },
            },
        )
        .unwrap();
        let mut state = shared.lock().unwrap();
        let now = Instant::now();
        state.autofocus_update(now);
        assert_eq!(
            state.active_pane(0),
            9,
            "the click still starts the idle guard"
        );
        let later = now + Duration::from_secs(10);
        state.desktop.clients.get_mut(&1).unwrap().composition = Some(GridTarget {
            daemon_epoch: epoch,
            pane_id: 9,
            grid_epoch: 1,
        });
        state.autofocus_update(later);
        assert_eq!(state.active_pane(0), 9, "IME must hold queued attention");
        state.desktop.clients.get_mut(&1).unwrap().composition = None;
        state.autofocus_update(later);
        assert_eq!(
            state.active_pane(0),
            3,
            "enable must revisit existing {status:?}"
        );
        state.focus_pane(9);
        state.autofocus_update(later + Duration::from_secs(10));
        assert_eq!(
            state.active_pane(0),
            9,
            "the same status must not steal focus again"
        );
        assert_eq!(input.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn enabling_native_autofocus_preserves_blocked_queue_order() {
    let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
    state.cfg.auto_focus = autofocus::Mode::Blocked;
    state.sessions[0].windows[0].zoomed = false;
    let now = Instant::now();
    for id in [1, 2] {
        let mut client = subscription(&["autofocus"]);
        client.focus.last_input = Some(now);
        state.desktop.clients.insert(id, client);
    }
    report_attention(&mut state, &[(7, crate::api::Status::Blocked)]);
    state.autofocus_update(now);
    report_attention(&mut state, &[(3, crate::api::Status::Blocked)]);
    state.autofocus_update(now);
    let pending = state.desktop.clients[&1].focus.queue.clone();
    assert_eq!(
        pending.iter().map(|edge| edge.pane).collect::<Vec<_>>(),
        [7, 3]
    );
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    action(
        &shared,
        1,
        GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::SetAutoFocus {
                pane_id: 9,
                enabled: true,
            },
        },
    )
    .unwrap();
    let mut state = shared.lock().unwrap();
    state.autofocus_update(Instant::now());
    for id in [1, 2] {
        assert_eq!(state.desktop.clients[&id].focus.queue, pending);
    }
    state.autofocus_update(Instant::now() + Duration::from_secs(10));
    assert_eq!(state.active_pane(0), 7, "the older blocked edge must win");
    assert_eq!(input.load(Ordering::SeqCst), 0);
}

#[test]
fn resume_nonce_returns_original_receipt_without_resolving_or_spawning_again() {
    let mut state = super::super::test_state();
    let epoch = state.events.epoch().to_owned();
    state.desktop.clients.insert(1, subscription(&["resume"]));
    state.desktop.resume_receipts.insert(
        10,
        ResumeReceipt {
            key: "opaque-key".into(),
            new_tab: false,
            workspace: 1,
            reply: Some(GridReply {
                request_id: 4,
                view_revision: 9,
                workspace_id: Some(1),
                pane_id: Some(8),
                status: DeliveryStatus::Delivered,
                error: None,
            }),
        },
    );
    let shared = Arc::new(Mutex::new(state));
    let response = resume(
        &shared,
        1,
        20,
        epoch.clone(),
        "opaque-key".into(),
        10,
        false,
    )
    .unwrap();
    let GridServerMessage::Reply(response) = response else {
        panic!("expected receipt");
    };
    assert_eq!(response.request_id, 20);
    assert_eq!(response.pane_id, Some(8));
    assert_eq!(response.status, DeliveryStatus::Delivered);
    assert_eq!(
        resume(&shared, 1, 21, epoch, "different-key".into(), 10, false),
        Err(GridError::InvalidRequest)
    );
    let state = shared.lock().unwrap();
    assert_eq!(state.desktop.resume_receipts.len(), 1);
    assert!(state.panes.is_empty());
}

#[test]
fn pending_nonce_is_uncertain_and_zero_nonce_never_enters_resolution() {
    let mut state = super::super::test_state();
    let epoch = state.events.epoch().to_owned();
    state.desktop.clients.insert(1, subscription(&["resume"]));
    state.desktop.resume_receipts.insert(
        10,
        ResumeReceipt {
            key: "opaque-key".into(),
            new_tab: true,
            workspace: 1,
            reply: None,
        },
    );
    let shared = Arc::new(Mutex::new(state));
    let response = resume(&shared, 1, 20, epoch.clone(), "opaque-key".into(), 10, true).unwrap();
    let GridServerMessage::Reply(response) = response else {
        panic!("expected receipt");
    };
    assert_eq!(response.status, DeliveryStatus::DeliveryUncertain);
    assert_eq!(response.pane_id, None);
    assert_eq!(
        resume(&shared, 1, 21, epoch, "opaque-key".into(), 0, false),
        Err(GridError::InvalidRequest)
    );
    assert!(shared.lock().unwrap().panes.is_empty());
}

#[test]
fn quit_authorization_rejects_wrong_epoch_or_missing_confirmation_before_mutation() {
    let mut state = super::super::test_state();
    let epoch = state.events.epoch().to_owned();
    state
        .sessions
        .push(super::super::test_session("private", 80, 24, 7));
    state
        .desktop
        .clients
        .insert(1, subscription(&["quit_all", "layout"]));
    let shared = Arc::new(Mutex::new(state));
    assert_eq!(
        action(
            &shared,
            1,
            GridClientMessage::QuitAll {
                request_id: 1,
                expected_epoch: "old".into(),
                explicit_confirmation: true,
            }
        ),
        Err(GridError::WrongEpoch)
    );
    assert_eq!(
        action(
            &shared,
            1,
            GridClientMessage::QuitAll {
                request_id: 2,
                expected_epoch: epoch.clone(),
                explicit_confirmation: false,
            }
        ),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(
        action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id: 3,
                daemon_epoch: epoch,
                action: GridAction::Layout {
                    pane_id: 7,
                    name: "tiled; arbitrary".into()
                },
            }
        ),
        Err(GridError::InvalidRequest)
    );
    let state = shared.lock().unwrap();
    assert_eq!(state.sessions.len(), 1);
    assert_eq!(state.desktop.view_revision, 0);
}

#[test]
fn epochs_change_only_for_replacement_and_history_changes_on_output() {
    let mut hub = Hub::default();
    hub.pane_changed(7, (24, 80), false, false);
    let first = hub.panes[&7];
    hub.pane_changed(7, (24, 80), false, false);
    let output = hub.panes[&7];
    assert_eq!(first.grid, output.grid);
    assert!(output.revision > first.revision && output.history > first.history);
    hub.pane_changed(7, (24, 80), true, false);
    assert!(hub.panes[&7].grid > output.grid);
    let alternate = hub.panes[&7].grid;
    hub.pane_changed(7, (24, 80), true, true);
    assert!(hub.panes[&7].grid > alternate);
}

/// Each visible row of pane 9 as this client's next frame would export it.
fn exported_rows(shared: &Shared, client: u64) -> Vec<String> {
    let (frame, _) = capture(shared, client, None).unwrap().grid.unwrap();
    let pane = frame
        .panes
        .into_iter()
        .find(|pane| pane.pane_id == 9)
        .unwrap();
    pane.row_data
        .iter()
        .map(|row| row.cells.iter().map(|cell| cell.text.as_str()).collect())
        .collect()
}

#[test]
fn scrolled_back_view_stays_on_its_content_as_output_adds_history() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let print = |state: &mut State, prefix: &str, count: usize| {
        let pane = state.panes.get_mut(&9).unwrap();
        for line in 0..count {
            pane.parser
                .process(format!("{prefix} {line}\r\n").as_bytes());
        }
        let size = pane.parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
    };
    print(&mut state, "before", 60);
    let rows_at_set = state.panes[&9].parser.screen().retained_scrollback_rows();
    assert!(rows_at_set >= 20, "the fixture keeps enough history");
    for id in [1, 2] {
        let mut client = subscription(&["scroll"]);
        client.acknowledged.insert(9, state.desktop.panes[&9]);
        state.desktop.clients.insert(id, client);
    }
    let target = GridTarget {
        daemon_epoch: state.events.epoch().to_owned(),
        pane_id: 9,
        grid_epoch: state.desktop.panes[&9].grid,
    };
    let shared = Arc::new(Mutex::new(state));
    action(
        &shared,
        1,
        GridClientMessage::SetScroll {
            request_id: 1,
            target,
            offset_from_live_rows: 10,
        },
    )
    .unwrap();
    let scrolled = exported_rows(&shared, 1);
    let live = exported_rows(&shared, 2);
    assert_ne!(scrolled, live);

    // Five new rows enter history: the history epoch advances, the grid epoch does not.
    let history_epoch = shared.lock().unwrap().desktop.panes[&9].history;
    print(&mut shared.lock().unwrap(), "after", 5);
    {
        let state = shared.lock().unwrap();
        assert!(state.desktop.panes[&9].history > history_epoch);
        assert_eq!(
            state.panes[&9].parser.screen().retained_scrollback_rows(),
            rows_at_set + 5
        );
    }
    // The very first frame after the output already shows the same content...
    assert_eq!(exported_rows(&shared, 1), scrolled);
    // ...and re-capturing without new output does not move it again.
    assert_eq!(exported_rows(&shared, 1), scrolled);
    assert_eq!(
        shared.lock().unwrap().desktop.clients[&1].scroll[&9].offset,
        15
    );

    // Offset 0 stays live: the live viewer sees the new output.
    let now_live = exported_rows(&shared, 2);
    assert_ne!(now_live, live);
    assert!(now_live.iter().any(|row| row.starts_with("after 4")));
}

/// Regression: the frame preflight once summed the clone size of every retained history row,
/// so a visible pane with a long 120-column history failed with LimitExceeded and the
/// connection was told to resync (and dropped) on every frame.
#[test]
fn capture_of_a_pane_with_ten_thousand_rows_of_wide_history_succeeds() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let pane = state.panes.get_mut(&9).unwrap();
    pane.parser =
        crate::server::PaneParser::new_with_callbacks(24, 120, 10_000, Default::default());
    for line in 0..10_100 {
        pane.parser.process(format!("{line:0>120}\r\n").as_bytes());
    }
    assert_eq!(pane.parser.screen().retained_scrollback_rows(), 10_000);
    let size = pane.parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    state.desktop.clients.insert(1, subscription(&[]));
    let shared = Arc::new(Mutex::new(state));
    let (frame, _) = capture(&shared, 1, None)
        .expect("retained history must not count against the frame budget")
        .grid
        .unwrap();
    let grid = frame.panes.iter().find(|pane| pane.pane_id == 9).unwrap();
    assert_eq!(grid.history.available_rows, 10_000);
    assert_eq!((grid.rows, grid.cols), (24, 120));
}

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// A view anchored in history advances with new rows in the same grid,
    /// and discards the old growth measurement after a resize (b9f3b94).
    #[test]
    fn prop_desktop_scroll_pin_preserves_the_same_history_row(
        history in 1usize..300,
        offset in 1usize..300,
        added in prop::collection::vec(1usize..24, 1..10),
        next_history in 0usize..350,
    ) {
        let offset = offset.min(history);
        let mut pin = ScrollPin::new(offset as u32, history, 1);
        let mut live = ScrollPin::new(0, history, 1);
        let absolute = history - offset;
        let mut rows = history;
        for growth in added {
            rows += growth;
            prop_assert_eq!(pin.follow(rows, 1), (rows - absolute) as u32);
            prop_assert_eq!(live.follow(rows, 1), 0);
        }
        prop_assert_eq!(pin.follow(next_history, 2), (rows - absolute).min(next_history) as u32);
        prop_assert_eq!(live.follow(next_history, 2), 0);
    }
}

#[test]
fn scroll_pin_follows_growth_only_within_one_grid_epoch() {
    let mut pin = ScrollPin::new(10, 100, 1);
    assert_eq!(pin.follow(105, 1), 15);
    assert_eq!(pin.follow(105, 1), 15);
    // A new grid epoch (reset, resize, alternate switch) keeps the offset, capped.
    assert_eq!(pin.follow(200, 2), 15);
    assert_eq!(pin.follow(8, 3), 8);
    // Rows that disappear without an epoch change are no growth.
    assert_eq!(pin.follow(4, 3), 4);
    assert_eq!(pin.follow(9, 3), 9);
    let mut live = ScrollPin::new(0, 100, 1);
    assert_eq!(live.follow(150, 1), 0);
}

#[test]
fn empty_default_capacity_does_not_preallocate_the_entire_history() {
    let parser = vt100::Parser::new(24, 80, 10000);
    assert_eq!(parser.screen().retained_scrollback_rows(), 0);
    assert!(parser.screen().estimated_clone_bytes() < 1024 * 1024);
}

#[test]
fn owned_screen_export_does_not_change_tui_offset_and_preserves_wide_cells() {
    let mut parser = vt100::Parser::new(3, 10, 20);
    parser.process("one\r\ntwo\r\n三a\u{301}\r\nfour".as_bytes());
    parser.screen_mut().set_scrollback(1);
    let before = parser.screen().scrollback();
    let pane = export_pane(parser.screen(), 1, PaneVersion::new((3, 10), false), 0).unwrap();
    assert_eq!(parser.screen().scrollback(), before);
    assert_eq!(pane.row_data[1].cells[0].text, "三");
    assert_eq!(pane.row_data[1].cells[0].width, 2);
    assert_eq!(pane.row_data[1].cells[1].width, 0);
    assert_eq!(pane.row_data[1].cells[2].text, "a\u{301}");
}

#[test]
fn in_place_export_matches_the_clone_based_export_at_every_offset() {
    let mut parser = vt100::Parser::new(4, 12, 50);
    // Plain rows, a soft-wrapped row, wide glyphs, combining marks, colours and a hidden cursor.
    for line in 0..20 {
        parser.process(format!("line {line}\r\n").as_bytes());
    }
    parser.process("\x1b[1;31mwrapping-row-text-that-is-long\x1b[0m\r\n".as_bytes());
    parser.process("三四a\u{301}\x1b[7mz\x1b[0m\r\n".as_bytes());
    parser.process(b"tail\x1b[?25l");
    // The TUI's own offset must neither leak into nor be moved by the native export.
    parser.screen_mut().set_scrollback(3);
    let before = parser.screen().scrollback();
    let available = parser.screen().retained_scrollback_rows() as u32;
    assert!(available > 8, "the fixture keeps enough history");
    let version = PaneVersion::new((4, 12), false);
    for scroll in [
        0,
        1,
        2,
        5,
        available - 1,
        available,
        available + 7,
        u32::MAX,
    ] {
        let in_place = export_pane(parser.screen(), 4, version, scroll).unwrap();
        let cloned = export_pane_by_clone(parser.screen().clone(), 4, version, scroll).unwrap();
        assert_eq!(in_place, cloned, "scroll {scroll}");
    }
    assert!(
        export_pane(parser.screen(), 4, version, 2)
            .unwrap()
            .row_data
            != export_pane(parser.screen(), 4, version, 0)
                .unwrap()
                .row_data
    );
    assert!(
        export_pane(parser.screen(), 4, version, 0)
            .unwrap()
            .row_data
            .iter()
            .any(|row| row.wrapped)
            || (0..=available).any(|scroll| export_pane(parser.screen(), 4, version, scroll)
                .unwrap()
                .row_data
                .iter()
                .any(|row| row.wrapped)),
        "the fixture covers a soft-wrapped row"
    );
    assert_eq!(parser.screen().scrollback(), before);

    // The alternate screen has no history: every offset is the live screen.
    parser.process(b"\x1b[?1049h\x1b[?25halt");
    for scroll in [0, 3] {
        let in_place = export_pane(parser.screen(), 4, version, scroll).unwrap();
        let cloned = export_pane_by_clone(parser.screen().clone(), 4, version, scroll).unwrap();
        assert_eq!(in_place, cloned, "alternate scroll {scroll}");
    }
}

/// A one-pane frame of `screen` at view revision `view`, in grid epoch `epoch`.
fn single_pane_frame(screen: &vt100::Screen, view: u64, epoch: u64, revision: u64) -> GridFrame {
    let (rows, cols) = screen.size();
    let mut version = PaneVersion::new((rows, cols), false);
    version.grid = epoch;
    version.revision = revision;
    GridFrame {
        daemon_epoch: "epoch".into(),
        view_revision: view,
        viewport: Viewport { cols, rows },
        workspaces: vec![WorkspaceMeta {
            workspace_id: 1,
            name: "w".into(),
        }],
        tabs: vec![TabMeta {
            tab_id: 1,
            workspace_id: 1,
            title: "t".into(),
            state: None,
        }],
        pane_metadata: Vec::new(),
        active_workspace: Some(1),
        active_tab: Some(1),
        active_pane: Some(4),
        focus: FocusState::default(),
        layouts: vec![PaneRect {
            pane_id: 4,
            tab_id: 1,
            row: 0,
            col: 0,
            rows,
            cols,
        }],
        panes: vec![export_pane(screen, 4, version, 0).unwrap()],
    }
}

#[test]
fn transactions_patch_the_acknowledged_baseline_and_fall_back_to_a_new_full_stream() {
    let limits = GridLimits::default();
    let mut parser = vt100::Parser::new(6, 20, 10);
    parser.process(b"hello");
    let first = single_pane_frame(parser.screen(), 3, 1, 1);
    // Only the view revision moved: nothing to send.
    assert!(same_content(
        &first,
        &single_pane_frame(parser.screen(), 9, 1, 1)
    ));

    let mut stream = 0;
    let full = next_transaction(None, &first, true, &mut stream, &limits).unwrap();
    assert_eq!((full.stream_id, full.seq, stream), (1, 1, 1));
    let baseline = Baseline::new(1, 1, first, &limits);

    parser.process(b"!");
    let typed = single_pane_frame(parser.screen(), 4, 1, 2);
    assert!(!same_content(&baseline.frame, &typed));
    let patch = next_transaction(Some(&baseline), &typed, true, &mut stream, &limits).unwrap();
    let GridServerMessage::SnapshotBegin(begin) = &patch.messages[0] else {
        panic!("a transaction starts with its beginning");
    };
    assert_eq!(begin.kind, TransactionKind::Patch);
    assert_eq!(
        (begin.stream_id, begin.seq, begin.base_seq),
        (1, 2, Some(1))
    );
    assert!(begin.replaced_panes.is_empty());
    let GridServerMessage::SnapshotEnd(end) = patch.messages.last().unwrap() else {
        panic!("a transaction ends with its end");
    };
    assert!(
        end.cells < 20,
        "only the changed cells travel: {}",
        end.cells
    );
    assert_eq!(stream, 1, "a patch does not open a stream");

    // Without the capability the same change is a Full on a new stream.
    let full = next_transaction(Some(&baseline), &typed, false, &mut stream, &limits).unwrap();
    assert_eq!((full.stream_id, full.seq, stream), (2, 1, 2));

    // A size change without an epoch bump cannot be patched: a new Full stream instead.
    parser.screen_mut().set_size(7, 20);
    let resized = single_pane_frame(parser.screen(), 5, 1, 3);
    let fallback = next_transaction(Some(&baseline), &resized, true, &mut stream, &limits).unwrap();
    let GridServerMessage::SnapshotBegin(begin) = &fallback.messages[0] else {
        panic!("a transaction starts with its beginning");
    };
    assert_eq!(begin.kind, TransactionKind::Full);
    assert_eq!((begin.stream_id, begin.seq, begin.base_seq), (3, 1, None));

    // With the epoch bumped, the resized pane is replaced inside a patch.
    let replaced = single_pane_frame(parser.screen(), 5, 2, 3);
    let patch = next_transaction(Some(&baseline), &replaced, true, &mut stream, &limits).unwrap();
    let GridServerMessage::SnapshotBegin(begin) = &patch.messages[0] else {
        panic!("a transaction starts with its beginning");
    };
    assert_eq!(begin.kind, TransactionKind::Patch);
    assert_eq!(begin.replaced_panes, vec![4]);
    assert_eq!(stream, 3);
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// The sender and receiver agree on whether the baseline and patch fit
    /// beside each other; one byte short sends a Full on a new stream (ad87096).
    #[test]
    fn prop_desktop_patch_staging_boundary_matches_the_receiver(
        rows in 4u16..7,
        cols in 10u16..17,
        unchanged in 0u16..2,
    ) {
        let mut parser = vt100::Parser::new(rows, cols, 0);
        let width = usize::from(cols);
        parser.process(vec!["a".repeat(width); usize::from(rows)].join("\r\n").as_bytes());
        let base = single_pane_frame(parser.screen(), 1, 1, 1);
        let updates = rows - unchanged;
        for row in 1..=updates {
            parser.process(format!("\x1b[{row};1H{}", "b".repeat(width)).as_bytes());
        }
        let next = single_pane_frame(parser.screen(), 2, 1, 2);
        let base_bytes = serde_json::to_vec(&base).unwrap().len();
        let mut limits = GridLimits { frame_bytes: 4096, ..GridLimits::default() };
        let patch = grid::patch_transaction_prevalidated(&base, &next, 1, 2, 1, &limits).unwrap();
        let baseline = Baseline::new(1, 1, base, &limits);
        let exact = patch.staging_bytes(base_bytes).unwrap() as u32;
        for (budget, stream_seq) in [(exact, (1, 2)), (exact - 1, (2, 1))] {
            limits.staging_bytes = budget;
            let mut stream = 1;
            let tx = next_transaction(Some(&baseline), &next, true, &mut stream, &limits).unwrap();
            prop_assert_eq!((tx.stream_id, tx.seq), stream_seq);
            prop_assert!(tx.staging_bytes(base_bytes).unwrap() <= budget as usize);
        }
    }
}

#[test]
fn a_patch_the_client_could_not_stage_beside_its_frame_falls_back_to_a_full() {
    let mut parser = vt100::Parser::new(20, 60, 0);
    for row in 0..20 {
        parser.process(format!("\x1b[{};1H{}", row + 1, "a".repeat(60)).as_bytes());
    }
    let base_frame = single_pane_frame(parser.screen(), 1, 1, 1);
    // Half of the rows change, so the patch is a sizeable share of the frame.
    for row in 0..10 {
        parser.process(format!("\x1b[{};1H{}", row + 1, "b".repeat(60)).as_bytes());
    }
    let next = single_pane_frame(parser.screen(), 2, 1, 2);
    let base_bytes = serde_json::to_vec(&base_frame).unwrap().len();
    assert_eq!(
        base_frame.validate_with_encoded_size(&GridLimits::default()),
        Ok(base_bytes)
    );
    let mut limits = GridLimits {
        frame_bytes: 4096,
        pending_bytes: 4 * 1024 * 1024,
        ..GridLimits::default()
    };
    let mut stream = 1;
    let patch = next_transaction(
        Some(&Baseline::new(1, 1, base_frame.clone(), &limits)),
        &next,
        true,
        &mut stream,
        &limits,
    )
    .unwrap();
    assert_eq!(patch.seq, 2, "a patch with the default staging budget");
    let staged = patch.staging_bytes(base_bytes).unwrap();
    let apply = |assembler: &mut TransactionAssembler, transaction: grid::DisplayTransaction| {
        for message in transaction.messages {
            assembler.push(message)?;
        }
        Ok::<_, GridError>(())
    };
    let starting_client = |limits: &GridLimits| {
        let first = grid::full_transaction(&base_frame, 1, 1, limits).unwrap();
        let mut assembler =
            TransactionAssembler::new(base_frame.daemon_epoch.clone(), limits.clone()).unwrap();
        apply(&mut assembler, first).unwrap();
        assert_eq!(assembler.current().unwrap().frame, base_frame);
        assembler
    };

    // Exactly what the receiver needs: the patch applies on the baseline's stream.
    limits.staging_bytes = u32::try_from(staged).unwrap();
    let mut exact_client = starting_client(&limits);
    let exact_patch = next_transaction(
        Some(&Baseline::new(1, 1, base_frame.clone(), &limits)),
        &next,
        true,
        &mut stream,
        &limits,
    )
    .unwrap();
    assert_eq!((exact_patch.stream_id, exact_patch.seq, stream), (1, 2, 1));
    apply(&mut exact_client, exact_patch).unwrap();
    assert_eq!(exact_client.current().unwrap().frame, next);

    // One byte less makes the same raw patch fail in the assembler. The hub instead
    // selects a Full that applies under those same limits.
    limits.staging_bytes -= 1;
    let mut tight_client = starting_client(&limits);
    assert_eq!(
        apply(&mut tight_client, patch),
        Err(GridError::LimitExceeded)
    );
    assert_eq!(tight_client.current().unwrap().frame, base_frame);
    let full = next_transaction(
        Some(&Baseline::new(1, 1, base_frame.clone(), &limits)),
        &next,
        true,
        &mut stream,
        &limits,
    )
    .unwrap();
    let GridServerMessage::SnapshotBegin(begin) = &full.messages[0] else {
        panic!("a transaction starts with its beginning");
    };
    assert_eq!(begin.kind, TransactionKind::Full);
    assert_eq!((full.stream_id, full.seq, stream), (2, 1, 2));
    let full_budget = full.staging_bytes(0).unwrap();
    apply(&mut tight_client, full).unwrap();
    assert_eq!(tight_client.current().unwrap().frame, next);

    // With one byte less than even the Full requires, neither transaction can stage.
    assert!(full_budget < staged);
    limits.staging_bytes = u32::try_from(full_budget - 1).unwrap();
    assert!(base_frame.validate(&limits).is_ok());
    assert!(next.validate(&limits).is_ok());
    let mut stream = 1;
    assert!(
        next_transaction(
            Some(&Baseline::new(1, 1, base_frame, &limits)),
            &next,
            true,
            &mut stream,
            &limits,
        )
        .is_none()
    );
}

#[test]
fn slow_frames_are_reported_once_per_interval_with_their_count_and_maximum() {
    let mut slow = SlowFrames::default();
    let start = Instant::now();
    let ms = Duration::from_millis;
    assert_eq!(slow.note(ms(4), start), None, "fast frames are not counted");
    assert_eq!(
        slow.note(ms(7), start),
        Some((1, ms(7))),
        "the first is reported"
    );
    assert_eq!(slow.note(ms(30), start + ms(1_000)), None);
    assert_eq!(slow.note(ms(2), start + ms(2_000)), None);
    assert_eq!(slow.note(ms(9), start + ms(9_999)), None);
    assert_eq!(
        slow.note(ms(6), start + ms(10_000)),
        Some((3, ms(30))),
        "the next report counts every slow frame since the last one"
    );
    assert_eq!(slow.note(ms(8), start + ms(12_000)), None);
    assert_eq!(slow.note(ms(6), start + ms(20_000)), Some((2, ms(8))));
}

#[test]
fn notifications_coalesce_without_blocking_and_closed_subscriptions_are_removed() {
    let (wake, receiver) = mpsc::sync_channel(1);
    let dirty = Arc::new(AtomicBool::new(false));
    let closed = Arc::new(AtomicBool::new(false));
    let mut hub = Hub::default();
    hub.clients.insert(
        1,
        Subscription {
            workspace: 1,
            viewport: Viewport { cols: 80, rows: 24 },
            limits: GridLimits::default(),
            capabilities: vec!["full".into()],
            dirty: dirty.clone(),
            clipboard: Arc::new(Mutex::new(None)),
            closed: closed.clone(),
            wake,
            acknowledged: BTreeMap::new(),
            scroll: HashMap::new(),
            composition: None,
            input: InputSequence::default(),
            focus: ClientFocus::default(),
        },
    );
    for _ in 0..1000 {
        hub.invalidate();
    }
    assert!(dirty.load(Ordering::Acquire));
    assert!(matches!(receiver.try_recv(), Ok(Wake::Dirty)));
    assert!(receiver.try_recv().is_err());
    closed.store(true, Ordering::Release);
    hub.invalidate();
    assert!(hub.clients.is_empty());
}

/// The complete default-binding mapping table the GUI overlay renders. Every
/// entry is asserted by equality, so a silently broadened `Core` cannot pass.
fn expected_control(key: &str) -> GridControlAction {
    match key {
        "," => GridControlAction::Rename {
            target: RenameTarget::Window,
        },
        "$" => GridControlAction::Rename {
            target: RenameTarget::Session,
        },
        "?" => GridControlAction::ListKeys,
        ":" => GridControlAction::Unavailable {
            reason: "CrewDesk does not accept arbitrary commands".into(),
        },
        "R" => GridControlAction::Unavailable {
            reason: "Use the Recent sidebar to resume a session".into(),
        },
        "[" => GridControlAction::Copy { page_up: false },
        "PageUp" => GridControlAction::Copy { page_up: true },
        "s" | "g" => GridControlAction::Choose {
            windows_only: false,
        },
        "w" => GridControlAction::Choose { windows_only: true },
        "b" => GridControlAction::ToggleSidebar,
        "d" => GridControlAction::Detach,
        _ => GridControlAction::Core,
    }
}

#[test]
fn default_prefix_bindings_map_to_their_native_actions() {
    for (key, line) in crate::commands::DEFAULT_BINDINGS {
        let (action, confirmation, command) = control_action(line);
        assert_eq!(action, expected_control(key), "action for {key:?}");
        // Only the two confirm-before bindings and the always-confirmed
        // kill-window ask first; everything new asks for nothing.
        assert_eq!(
            confirmation,
            matches!(*key, "x" | "&"),
            "confirmation for {key:?}"
        );
        assert!(command.is_some(), "parse of {line:?} must be kept");
    }
    // The brief's two refusals keep their exact reasons.
    assert_eq!(
        control_action("command-prompt").0,
        GridControlAction::Unavailable {
            reason: "CrewDesk does not accept arbitrary commands".into()
        }
    );
    assert_eq!(
        control_action("resume-pane").0,
        GridControlAction::Unavailable {
            reason: "Use the Recent sidebar to resume a session".into()
        }
    );
    // rename-window/-session and list-keys are GUI-local, never Core.
    assert_eq!(
        control_action("rename-window").0,
        GridControlAction::Rename {
            target: RenameTarget::Window
        }
    );
    assert_eq!(
        control_action("rename-session").0,
        GridControlAction::Rename {
            target: RenameTarget::Session
        }
    );
    assert_eq!(control_action("list-keys").0, GridControlAction::ListKeys);
    // kill-window requires confirmation with or without its own wrapper.
    for line in ["kill-window", "confirm-before kill-window"] {
        let (action, confirmed, _) = control_action(line);
        assert_eq!(action, GridControlAction::Core, "{line}");
        assert!(confirmed, "{line} must be confirmed");
    }
    // The new Core bindings ask for no confirmation at all.
    for (key, line) in [
        ("Tab", "next-attention"),
        ("BTab", "next-attention -p"),
        ("a", "next-attention"),
        ("(", "switch-client -p"),
        (")", "switch-client -n"),
        ("r", "source-file"),
    ] {
        let (action, confirmed, _) = control_action(line);
        assert_eq!(action, expected_control(key), "{key}");
        assert!(!confirmed, "{key} needs no confirmation");
    }
    // An unknown configured command stays unavailable and keeps no command.
    let (unknown, confirmed, command) = control_action("definitely-not-a-command");
    assert_eq!(
        unknown,
        GridControlAction::Unavailable {
            reason: "Configured command is invalid".into()
        }
    );
    assert!(!confirmed);
    assert!(command.is_none());
}

#[test]
fn pane_resize_is_capability_scoped_validated_and_uses_existing_pty_path() {
    use crate::layout::{Dir, Node};
    use std::sync::atomic::Ordering;
    let (mut state, input, counts) = super::super::arrangements::tests::mock_pane_state();
    let window = &mut state.sessions[0].windows[0];
    window.zoomed = false;
    window.layout = Node::Leaf(9);
    window.layout.split_with(9, 3, Dir::H, 0.5);
    window.layout.split_with(3, 7, Dir::V, 0.5);
    let tab_id = window.id as u64;
    state
        .desktop
        .native
        .insert(1, Viewport { cols: 81, rows: 41 });
    state.desktop.clients.insert(1, subscription(&[]));
    state.relayout(0);
    let initial_layout = state.sessions[0].windows[0].layout.clone();
    let initial_focus = state.sessions[0].windows[0].active;
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    let resize = |tab_id, pane_id, other_pane_id, dir, position| GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch.clone(),
        action: GridAction::ResizePane {
            tab_id,
            pane_id,
            other_pane_id,
            dir,
            position,
        },
    };
    assert_eq!(
        action(&shared, 1, resize(tab_id, 9, 3, Dir::H, Some(56.5))),
        Err(GridError::UnsupportedCapability)
    );
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .capabilities
        .push("pane_resize".into());
    let mut wrong_epoch = resize(tab_id, 9, 3, Dir::H, Some(56.5));
    if let GridClientMessage::Action { daemon_epoch, .. } = &mut wrong_epoch {
        daemon_epoch.push_str("-stale");
    }
    assert_eq!(action(&shared, 1, wrong_epoch), Err(GridError::WrongEpoch));
    assert_eq!(
        shared.lock().unwrap().sessions[0].windows[0].layout,
        initial_layout
    );
    for (tab, a, b, dir, p, error) in [
        (tab_id, 99, 3, Dir::H, Some(20.0), GridError::StaleTarget),
        (tab_id, 9, 99, Dir::H, None, GridError::StaleTarget),
        (9999, 9, 3, Dir::H, None, GridError::StaleTarget),
        (
            tab_id,
            9,
            3,
            Dir::H,
            Some(f32::NAN),
            GridError::InvalidRequest,
        ),
        (
            tab_id,
            9,
            3,
            Dir::H,
            Some(f32::INFINITY),
            GridError::InvalidRequest,
        ),
        (
            tab_id,
            9,
            3,
            Dir::H,
            Some(f32::NEG_INFINITY),
            GridError::InvalidRequest,
        ),
        (tab_id, 9, 3, Dir::H, Some(-1.0), GridError::InvalidRequest),
        (tab_id, 9, 3, Dir::H, Some(82.0), GridError::InvalidRequest),
        (tab_id, 9, 9, Dir::H, None, GridError::InvalidRequest),
        (tab_id, 3, 9, Dir::H, None, GridError::InvalidRequest),
        (tab_id, 9, 3, Dir::V, None, GridError::InvalidRequest),
    ] {
        assert_eq!(action(&shared, 1, resize(tab, a, b, dir, p)), Err(error));
        assert_eq!(
            shared.lock().unwrap().sessions[0].windows[0].layout,
            initial_layout
        );
    }
    {
        let mut state = shared.lock().unwrap();
        state.desktop.clients.get_mut(&1).unwrap().workspace = 99;
    }
    assert_eq!(
        action(&shared, 1, resize(tab_id, 9, 3, Dir::H, None)),
        Err(GridError::StaleTarget)
    );
    {
        let mut state = shared.lock().unwrap();
        state.desktop.clients.get_mut(&1).unwrap().workspace = 1;
        let mut other_tab = crate::server::test_session("other", 81, 41, 42)
            .windows
            .remove(0);
        other_tab.id = 2;
        state.sessions[0].windows.push(other_tab);
        state.sessions[0].active = 1;
    }
    assert_eq!(
        action(&shared, 1, resize(tab_id, 9, 3, Dir::H, None)),
        Err(GridError::StaleTarget)
    );
    {
        let mut state = shared.lock().unwrap();
        state.sessions[0].active = 0;
        assert!(state.sessions[0].windows.pop().is_some());
        assert_eq!(state.sessions[0].windows[0].layout, initial_layout);
        state.sessions[0].windows[0].zoomed = true;
    }
    assert_eq!(
        action(&shared, 1, resize(tab_id, 9, 3, Dir::H, None)),
        Err(GridError::InvalidRequest)
    );
    shared.lock().unwrap().sessions[0].windows[0].zoomed = false;
    assert!(action(&shared, 1, resize(tab_id, 9, 7, Dir::H, Some(56.5))).is_ok());
    {
        let state = shared.lock().unwrap();
        assert_eq!(state.panes[&9].rect.w, 56);
        assert_eq!(state.sessions[0].windows[0].active, initial_focus);
        assert_eq!(state.sessions[0].windows[0].layout_preset, None);
        assert!(state.dirty);
    }
    let resizes: Vec<_> = counts.iter().map(|c| c.load(Ordering::SeqCst)).collect();
    assert!(action(&shared, 1, resize(tab_id, 9, 7, Dir::H, Some(56.5))).is_ok());
    assert_eq!(
        counts
            .iter()
            .map(|c| c.load(Ordering::SeqCst))
            .collect::<Vec<_>>(),
        resizes,
        "identical position must not resize PTYs again"
    );
    assert!(action(&shared, 1, resize(tab_id, 3, 7, Dir::V, Some(12.5))).is_ok());
    assert_eq!(shared.lock().unwrap().panes[&3].rect.h, 12);
    assert!(action(&shared, 1, resize(tab_id, 9, 7, Dir::H, None)).is_ok());
    let state = shared.lock().unwrap();
    assert!(
        matches!(&state.sessions[0].windows[0].layout, Node::Split { ratio, .. } if *ratio == 0.5)
    );
    assert_eq!(
        input.load(Ordering::SeqCst),
        0,
        "resizing never types in the terminal"
    );
}

#[test]
fn pane_resize_roundtrips_through_existing_snapshot_and_rebuild() {
    use crate::layout::{Dir, Node};
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let window = &mut state.sessions[0].windows[0];
    window.zoomed = false;
    window.layout = Node::Leaf(9);
    window.layout.split_with(9, 3, Dir::H, 0.5);
    window.layout.split_with(3, 7, Dir::V, 0.5);
    let original = window.layout.clone();
    let tab_id = window.id as u64;
    state
        .desktop
        .native
        .insert(1, Viewport { cols: 81, rows: 41 });
    state
        .desktop
        .clients
        .insert(1, subscription(&["pane_resize"]));
    state.relayout(0);
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    for (request_id, pane_id, other_pane_id, dir, position) in
        [(1, 9, 3, Dir::H, 56.5), (2, 3, 7, Dir::V, 12.5)]
    {
        action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id,
                daemon_epoch: epoch.clone(),
                action: GridAction::ResizePane {
                    tab_id,
                    pane_id,
                    other_pane_id,
                    dir,
                    position: Some(position),
                },
            },
        )
        .unwrap();
    }
    let state = shared.lock().unwrap();
    let expected = &state.sessions[0].windows[0].layout;
    assert_ne!(
        expected, &original,
        "the action must change the split ratios"
    );
    let mut pane_ids = Vec::new();
    expected.leaves(&mut pane_ids);
    let restored = crate::persist::test_rebuild_snapshot(&state, pane_ids).unwrap();
    assert_eq!(&restored, expected);
}

/// Closing and moving panes: explicit capabilities, confirmation, stable-ID scoping.
#[test]
fn close_and_swap_panes_are_confirmed_scoped_and_typed() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.desktop.clients.insert(1, subscription(&[]));
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    let send = |action_value: GridAction| GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch.clone(),
        action: action_value,
    };
    let close = |pane_id, confirmed| send(GridAction::ClosePane { pane_id, confirmed });
    let swap = |pane_id, other_pane_id| {
        send(GridAction::SwapPanes {
            pane_id,
            other_pane_id,
        })
    };
    assert_eq!(
        action(&shared, 1, close(3, true)),
        Err(GridError::UnsupportedCapability)
    );
    assert_eq!(
        action(&shared, 1, swap(9, 3)),
        Err(GridError::UnsupportedCapability)
    );
    {
        let mut state = shared.lock().unwrap();
        let caps = &mut state.desktop.clients.get_mut(&1).unwrap().capabilities;
        caps.push("close_pane".into());
        caps.push("move_pane".into());
    }
    let order = |shared: &Shared| shared.lock().unwrap().sessions[0].windows[0].panes();
    assert_eq!(order(&shared), vec![9, 3, 7]);

    // Swap moves occupants; unknown and self targets are refused.
    assert!(action(&shared, 1, swap(9, 7)).is_ok());
    assert_eq!(order(&shared), vec![7, 3, 9]);
    assert_eq!(action(&shared, 1, swap(9, 42)), Err(GridError::StaleTarget));
    assert!(action(&shared, 1, swap(3, 3)).is_ok());
    assert_eq!(order(&shared), vec![7, 3, 9]);

    // Close needs explicit confirmation and an existing pane.
    assert_eq!(
        action(&shared, 1, close(3, false)),
        Err(GridError::InvalidRequest)
    );
    assert!(shared.lock().unwrap().panes.contains_key(&3));
    assert_eq!(
        action(&shared, 1, close(42, true)),
        Err(GridError::StaleTarget)
    );
    assert!(action(&shared, 1, close(3, true)).is_ok());
    assert!(!shared.lock().unwrap().panes.contains_key(&3));
    assert_eq!(order(&shared), vec![7, 9]);

    // A pane of another workspace is out of reach.
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .workspace = 99;
    assert_eq!(
        action(&shared, 1, close(7, true)),
        Err(GridError::StaleTarget)
    );
}

/// Closing a tab: explicit capability, confirmation, stable-ID scoping, and the same
/// teardown as the CLI `tab close` (every pane of the tab is killed).
#[test]
fn close_tab_is_confirmed_scoped_and_kills_every_pane_of_the_tab() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.desktop.clients.insert(1, subscription(&[]));
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    let send = |action_value: GridAction| GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch.clone(),
        action: action_value,
    };
    let tab_id = {
        let state = shared.lock().unwrap();
        state.sessions[0].windows[0].id as u64
    };
    let close = |tab_id, confirmed| send(GridAction::CloseTab { tab_id, confirmed });
    assert_eq!(
        action(&shared, 1, close(tab_id, true)),
        Err(GridError::UnsupportedCapability)
    );
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .capabilities
        .push("close_tab".into());

    // Closing needs explicit confirmation and an existing tab.
    assert_eq!(
        action(&shared, 1, close(tab_id, false)),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(
        action(&shared, 1, close(9999, true)),
        Err(GridError::StaleTarget)
    );
    assert!(
        [9, 3, 7]
            .iter()
            .all(|pid| shared.lock().unwrap().panes.contains_key(pid))
    );

    // A tab of another workspace is out of reach.
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .workspace = 99;
    assert_eq!(
        action(&shared, 1, close(tab_id, true)),
        Err(GridError::StaleTarget)
    );
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .workspace = 1;

    // The confirmed close kills all three panes; the emptied workspace is removed.
    assert!(action(&shared, 1, close(tab_id, true)).is_ok());
    let state = shared.lock().unwrap();
    assert!([9, 3, 7].iter().all(|pid| !state.panes.contains_key(pid)));
    assert!(state.sessions.iter().all(|s| s.windows.is_empty()));
}

/// Renames: explicit capability, the protocol's own validation, stable-ID scoping
/// and a mutation shape identical to the JSON `tab rename` / `workspace rename`.
#[test]
fn rename_actions_validate_names_and_resolve_stable_ids() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.desktop.clients.insert(1, subscription(&["rename"]));
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    let rename_tab = |tab_id: u64, name: &str| GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch.clone(),
        action: GridAction::RenameTab {
            tab_id,
            name: name.into(),
        },
    };
    let rename_ws = |workspace_id: u64, name: &str| GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch.clone(),
        action: GridAction::RenameWorkspace {
            workspace_id,
            name: name.into(),
        },
    };
    let view = |shared: &Shared| shared.lock().unwrap().desktop.view_revision;

    // The capability gate is explicit; renames never ride on "controls".
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .capabilities
        .clear();
    assert_eq!(
        action(&shared, 1, rename_tab(1, "build")),
        Err(GridError::UnsupportedCapability)
    );
    assert_eq!(
        action(&shared, 1, rename_ws(1, "build")),
        Err(GridError::UnsupportedCapability)
    );
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .capabilities
        .push("rename".into());

    // The daemon re-checks with the protocol validator before any mutation.
    for (name, error) in [
        ("", GridError::InvalidRequest),
        ("  pad", GridError::InvalidRequest),
        ("pad ", GridError::InvalidRequest),
        ("   ", GridError::InvalidRequest),
        ("pad\tname", GridError::InvalidRequest),
        ("\u{202e}evil", GridError::InvalidRequest),
        ("\u{2066}isolate", GridError::InvalidRequest),
        (
            "0123456789012345678901234567890123456789012345678901234567890123x",
            GridError::LimitExceeded,
        ),
    ] {
        assert_eq!(
            action(&shared, 1, rename_tab(1, name)),
            Err(error),
            "tab name {name:?}"
        );
        assert_eq!(
            action(&shared, 1, rename_ws(1, name)),
            Err(error),
            "workspace name {name:?}"
        );
    }
    // Same reserved names as the JSON `tab rename` / `workspace rename` API: an
    // ID-shaped name would be resolved as another object's stable ID.
    for name in ["t1", "t42", "name:x"] {
        assert_eq!(
            action(&shared, 1, rename_tab(1, name)),
            Err(GridError::InvalidRequest),
            "reserved tab name {name:?}"
        );
    }
    for name in ["w1", "w42", "name:x"] {
        assert_eq!(
            action(&shared, 1, rename_ws(1, name)),
            Err(GridError::InvalidRequest),
            "reserved workspace name {name:?}"
        );
    }
    {
        let state = shared.lock().unwrap();
        assert_eq!(state.sessions[0].windows[0].name, "w");
        assert_eq!(state.sessions[0].name, "private");
    }

    // Unknown stable IDs are StaleTarget, never a silent fallback by name.
    assert_eq!(
        action(&shared, 1, rename_tab(999, "build")),
        Err(GridError::StaleTarget)
    );
    assert_eq!(
        action(&shared, 1, rename_ws(999, "build")),
        Err(GridError::StaleTarget)
    );
    // Another workspace's tab or workspace is out of this client's scope.
    {
        let mut state = shared.lock().unwrap();
        let mut other = super::super::test_session("elsewhere", 40, 11, 42);
        other.id = 5;
        other.windows[0].id = 6;
        state.sessions.push(other);
    }
    assert_eq!(
        action(&shared, 1, rename_tab(6, "build")),
        Err(GridError::StaleTarget)
    );
    assert_eq!(
        action(&shared, 1, rename_ws(5, "build")),
        Err(GridError::StaleTarget)
    );

    // A valid tab rename sets the API's fields and republishes the metadata.
    let before = view(&shared);
    let GridServerMessage::Reply(response) = action(&shared, 1, rename_tab(1, "build")).unwrap()
    else {
        panic!("expected reply");
    };
    assert_eq!(response.status, DeliveryStatus::Delivered);
    assert_eq!(
        response.pane_id,
        Some(9),
        "the renamed tab's active pane is reported"
    );
    assert!(view(&shared) > before, "metadata must be republished");
    {
        let state = shared.lock().unwrap();
        let window = &state.sessions[0].windows[0];
        assert_eq!(window.name, "build");
        assert!(window.manual_name, "a manual rename stops auto-naming");
        assert_eq!(state.sessions[0].name, "private");
        assert!(state.dirty);
    }

    // A valid workspace rename re-points attached clients and keeps stable IDs.
    let GridServerMessage::Reply(response) = action(&shared, 1, rename_ws(1, "renamed")).unwrap()
    else {
        panic!("expected reply");
    };
    assert_eq!(response.workspace_id, Some(1));
    {
        let state = shared.lock().unwrap();
        assert_eq!(state.sessions[0].name, "renamed");
        assert_eq!(state.sessions[0].id, 1, "the stable ID survives");
        assert_eq!(state.sessions[0].windows[0].name, "build");
        assert_eq!(state.sessions[0].windows[0].id, 1);
    }

    // Duplicate names stay refused, exactly as the JSON API refuses them.
    {
        let mut state = shared.lock().unwrap();
        let mut second = crate::server::model::Window {
            id: 77,
            name: "second".into(),
            manual_name: true,
            layout: crate::layout::Node::Leaf(55),
            active: 55,
            zoomed: false,
            layout_preset: None,
        };
        second.name = "second".into();
        state.sessions[0].windows.push(second);
    }
    assert_eq!(
        action(&shared, 1, rename_tab(77, "build")),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(
        action(&shared, 1, rename_tab(1, "second")),
        Err(GridError::InvalidRequest)
    );
    // Renaming to the current name is a no-op, not a duplicate error.
    assert!(action(&shared, 1, rename_ws(1, "renamed")).is_ok());
    assert!(action(&shared, 1, rename_tab(1, "build")).is_ok());
}

#[test]
fn kill_window_control_requires_confirmation_and_closes_the_whole_tab() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let binding = model
        .bindings
        .iter()
        .find(|binding| binding.key == "&")
        .expect("the kill-window binding is published");
    assert_eq!(
        binding.control.action,
        GridControlAction::Core,
        "kill-window is a Core action"
    );
    assert!(
        binding.control.confirmation,
        "kill-window is always confirmed"
    );
    let id = binding.control.id.clone();
    let revision = model.revision;
    let shared = Arc::new(Mutex::new(state));
    let invoke = |confirmed, input_seq| GridClientMessage::Action {
        request_id: input_seq,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: id.clone(),
            pane_id: 9,
            confirmed,
            input_seq,
        },
    };
    // Unconfirmed is refused before a single pane is touched.
    assert_eq!(
        action(&shared, 1, invoke(false, 1)),
        Err(GridError::InvalidRequest)
    );
    assert_eq!(shared.lock().unwrap().panes.len(), 3);
    // Confirmed: every pane of the target tab closes, not only the active one.
    let response = action(&shared, 1, invoke(true, 2)).unwrap();
    assert!(matches!(
        response,
        GridServerMessage::Reply(GridReply {
            status: DeliveryStatus::Delivered,
            ..
        })
    ));
    let state = shared.lock().unwrap();
    assert!(state.panes.is_empty(), "the whole tab's panes are gone");
    assert!(
        state.sessions.is_empty(),
        "closing the last tab closes its workspace"
    );
    assert!(state.dirty);
}

fn report_attention(state: &mut super::super::State, panes: &[(usize, crate::api::Status)]) {
    for (pane, status) in panes {
        let info = state.panes.get_mut(pane).unwrap();
        info.agent = Some(crate::api::AgentInfo {
            instance: 1,
            source: "test".into(),
            agent: "test".into(),
            state: *status,
            message: None,
            seq: None,
            name: None,
            resume: vec![],
        });
        info.attention = *status == crate::api::Status::Blocked;
    }
}

#[test]
fn next_status_capture_includes_hidden_tab_states_and_cli_attention() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.sessions[0].windows[0].layout =
        crate::layout::Preset::EvenVertical.build(&[9, 3]).unwrap();
    state.sessions[0].windows.push(crate::server::Window {
        id: 2,
        name: "hidden".into(),
        manual_name: true,
        layout: crate::layout::Node::Leaf(7),
        active: 7,
        zoomed: false,
        layout_preset: None,
    });
    report_attention(
        &mut state,
        &[
            (3, crate::api::Status::Blocked),
            (7, crate::api::Status::Done),
        ],
    );
    state.desktop.clients.insert(1, subscription(&["controls"]));
    let shared = Arc::new(Mutex::new(state));
    let capture = capture(&shared, 1, None).unwrap();
    let (frame, _) = capture.grid.unwrap();
    assert_eq!(
        frame.pane_metadata.len(),
        1,
        "zoomed transcript stays bounded"
    );
    assert_eq!(
        frame.tabs.iter().find(|t| t.tab_id == 1).unwrap().state,
        Some(PaneState::Blocked)
    );
    assert_eq!(
        frame.tabs.iter().find(|t| t.tab_id == 2).unwrap().state,
        Some(PaneState::Done)
    );
    let model = capture.controls.unwrap();
    let id = model
        .next_attention
        .as_deref()
        .expect("configured next-attention");
    assert_eq!(model.control(id).unwrap().action, GridControlAction::Core);
    assert!(!model.control(id).unwrap().confirmation);
    let state = shared.lock().unwrap();
    assert_eq!(
        crate::api::pane_json(&state, 3).unwrap()["status"],
        "blocked"
    );
    assert_eq!(crate::api::pane_json(&state, 7).unwrap()["status"], "done");
}

#[test]
fn next_attention_prefers_blocked_over_done_in_both_directions() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    // Pane 9 is active; the tab order around it is [9, 3, 7].
    report_attention(
        &mut state,
        &[
            (9, crate::api::Status::Idle),
            (3, crate::api::Status::Done),
            (7, crate::api::Status::Blocked),
        ],
    );
    assert_eq!(next_attention_target(9, false, &state), Some(7));
    assert_eq!(next_attention_target(9, true, &state), Some(7));
    // Blocked outranks Done regardless of distance or direction, as in the TUI.
    report_attention(
        &mut state,
        &[
            (9, crate::api::Status::Idle),
            (3, crate::api::Status::Blocked),
            (7, crate::api::Status::Done),
        ],
    );
    assert_eq!(next_attention_target(9, false, &state), Some(3));
    assert_eq!(next_attention_target(9, true, &state), Some(3));
    // With only Done left, Done is the next stop in both directions.
    report_attention(&mut state, &[(3, crate::api::Status::Idle)]);
    assert_eq!(next_attention_target(9, false, &state), Some(7));
    assert_eq!(next_attention_target(9, true, &state), Some(7));
    // The origin is never returned; a quiet daemon has no target.
    report_attention(&mut state, &[(7, crate::api::Status::Idle)]);
    assert_eq!(next_attention_target(9, false, &state), None);
    assert_eq!(next_attention_target(9, true, &state), None);
    // An unknown origin has no ring position and still yields the first
    // attention pane in list order, exactly like `pick_attention(None)`.
    report_attention(&mut state, &[(3, crate::api::Status::Blocked)]);
    assert_eq!(next_attention_target(12345, false, &state), Some(3));
    assert_eq!(next_attention_target(12345, true, &state), Some(3));
}

#[test]
fn next_attention_control_moves_focus_inside_the_invoking_workspace() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.sessions[0].windows[0].zoomed = true;
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    report_attention(
        &mut state,
        &[
            (3, crate::api::Status::Done),
            (7, crate::api::Status::Blocked),
        ],
    );
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let revision = model.revision;
    let id = model
        .bindings
        .iter()
        .find(|binding| binding.key == "BTab")
        .expect("next-attention -p is published")
        .control
        .id
        .clone();
    let shared = Arc::new(Mutex::new(state));
    let response = action(
        &shared,
        1,
        GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::InvokeControl {
                revision,
                id,
                pane_id: 9,
                confirmed: false,
                input_seq: 1,
            },
        },
    )
    .unwrap();
    let GridServerMessage::Reply(response) = response else {
        panic!("expected reply");
    };
    assert_eq!(response.workspace_id, Some(1));
    assert_eq!(response.pane_id, Some(7), "the Blocked pane wins");
    let state = shared.lock().unwrap();
    assert_eq!(state.sessions[0].windows[0].active, 7);
    assert!(
        !state.sessions[0].windows[0].zoomed,
        "an attention jump unzooms"
    );
    assert_eq!(state.desktop.clients[&1].workspace, 1);
    assert_eq!(state.desktop.clients[&1].focus.prior, Some(9));
    assert!(
        !state
            .desktop
            .clients
            .get(&1)
            .unwrap()
            .focus
            .queue
            .iter()
            .any(|edge| edge.pane == 7),
        "the answered edge is consumed, as after any shared jump"
    );
}

#[test]
fn source_file_control_reloads_the_config_and_forces_a_controls_publish() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    // One explicit, absolute temporary profile: the control must never fall back
    // to this machine's real config, so no `config_path()` is ever consulted.
    let path = std::env::temp_dir().join(format!(
        "crewdesk-source-file-{}-{}.toml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(
        &path,
        "prefix = 'C-a'\ntoolbar = false\n[bind]\n'z' = 'next-layout'\n",
    )
    .unwrap();
    assert!(path.is_absolute());
    // `commands::tokenize` treats `\` as an escape even inside quotes, so the
    // binding line has to be built with the crate's own quoting helper. A
    // hand-quoted Windows path would arrive mangled and silently load defaults.
    let line = format!(
        "source-file {}",
        crate::commands::quote(&path.to_string_lossy())
    );
    let parsed = crate::commands::parse(&line).unwrap();
    assert!(
        matches!(&parsed, crate::commands::Cmd::SourceFile(Some(target)) if target == &path.to_string_lossy()),
        "the configured line must carry the exact path: {line}"
    );
    let published = controls(&state).unwrap().0;
    assert_eq!(published.prefix, "C-b", "nothing has been reloaded yet");
    let view_before = state.desktop.view_revision;
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    // A configured `source-file <path>` names one explicit profile file.
    shared.lock().unwrap().bindings.insert("r".into(), line);
    let (revision, source_id) = {
        let state = shared.lock().unwrap();
        let model = controls(&state).unwrap().0;
        assert_eq!(model.prefix, "C-b", "nothing has been reloaded yet");
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "r")
            .expect("the source-file binding is published")
            .control
            .id
            .clone();
        (model.revision, id)
    };
    let response = action(
        &shared,
        1,
        GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::InvokeControl {
                revision,
                id: source_id,
                pane_id: 9,
                confirmed: false,
                input_seq: 1,
            },
        },
    )
    .unwrap();
    assert!(matches!(
        response,
        GridServerMessage::Reply(GridReply {
            status: DeliveryStatus::Delivered,
            ..
        })
    ));
    let state = shared.lock().unwrap();
    // `reload_config` applied the file, and the frame was republished.
    assert_eq!(state.cfg.prefix, "C-a");
    assert!(!state.cfg.toolbar);
    assert_eq!(state.bindings, state.cfg.bindings().0);
    assert_eq!(
        state.bindings.get("z").map(String::as_str),
        Some("next-layout")
    );
    let republished = controls(&state).unwrap().0;
    assert_eq!(
        republished.prefix, "C-a",
        "the controls carry the new prefix"
    );
    assert_ne!(republished.revision, revision);
    assert!(!republished.toolbar_visible);
    assert!(state.desktop.view_revision > view_before);
    assert!(state.dirty);
    assert_eq!(state.panes.len(), 3, "a reload spawns and kills nothing");
    assert_eq!(state.sessions.len(), 1);
    drop(state);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn switch_client_controls_are_core_and_wrap_between_workspaces() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    // Two workspaces, the minimum `switch-client` needs. The second one takes over
    // the mock's real pane 7 so the wrap can go through the full message path.
    state.sessions[0].windows[0].layout =
        crate::layout::Preset::EvenVertical.build(&[9, 3]).unwrap();
    let mut other = super::super::test_session("second", 40, 11, 7);
    other.id = 2;
    other.windows[0].id = 2;
    state.sessions.push(other);
    let size = state.panes[&7].parser.screen().size();
    state.desktop.pane_changed(7, size, false, false);
    let version7 = state.desktop.panes[&7];
    state
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .acknowledged
        .insert(7, version7);
    // A second native viewer parked on the most recently used workspace (the
    // shared view the `select_workspace` message would repoint) must never be
    // dragged along when the invoker switches away from it.
    state.sessions[1].last_used = Instant::now() + std::time::Duration::from_secs(60);
    let mut bystander = subscription(&["controls"]);
    bystander.acknowledged.insert(7, version7);
    bystander.workspace = 2;
    state.desktop.clients.insert(2, bystander);
    let bystander_workspace = state.desktop.clients[&2].workspace;
    let model = controls(&state).unwrap().0;
    for key in ["(", ")"] {
        let binding = model
            .bindings
            .iter()
            .find(|binding| binding.key == key)
            .unwrap_or_else(|| panic!("missing {key}"));
        assert_eq!(binding.control.action, GridControlAction::Core);
        assert!(!binding.control.confirmation);
    }
    let revision = model.revision;
    let next = model
        .bindings
        .iter()
        .find(|binding| binding.key == ")")
        .unwrap()
        .control
        .id
        .clone();
    let previous = model
        .bindings
        .iter()
        .find(|binding| binding.key == "(")
        .unwrap()
        .control
        .id
        .clone();
    assert_ne!(previous, next, "the two directions are distinct controls");
    let epoch = state.events.epoch().to_owned();
    let shared = Arc::new(Mutex::new(state));
    let invoke = |id: &str, input_seq| GridClientMessage::Action {
        request_id: input_seq,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: id.into(),
            pane_id: 9,
            confirmed: false,
            input_seq,
        },
    };
    // `)` moves forward to the next workspace and repoints the invoking viewer.
    action(&shared, 1, invoke(&next, 1)).unwrap();
    {
        let state = shared.lock().unwrap();
        assert_eq!(
            state.desktop.clients[&1].workspace, 2,
            "switch-client repoints the invoking viewer"
        );
        assert_eq!(state.sessions[1].windows[0].active, 7);
        assert_eq!(state.sessions[0].name, "private");
        assert_eq!(state.sessions[1].name, "second");
    }
    // The viewer now looks at workspace 2, so its old pane 9 is out of scope:
    // switch-client never acts on a pane of a workspace it left.
    let revision = controls(&shared.lock().unwrap()).unwrap().0.revision;
    let stale = GridClientMessage::Action {
        request_id: 2,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: next.clone(),
            pane_id: 9,
            confirmed: false,
            input_seq: 2,
        },
    };
    assert_eq!(action(&shared, 1, stale), Err(GridError::StaleTarget));
    assert_eq!(shared.lock().unwrap().desktop.clients[&1].workspace, 2);
    // `(` from workspace 2 wraps back to the first workspace through the real
    // control path, invoked on the viewer's pane in workspace 2.
    let revision = controls(&shared.lock().unwrap()).unwrap().0.revision;
    let wrap = GridClientMessage::Action {
        request_id: 3,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: previous.clone(),
            pane_id: 7,
            confirmed: false,
            input_seq: 3,
        },
    };
    action(&shared, 1, wrap).unwrap();
    {
        let state = shared.lock().unwrap();
        assert_eq!(
            state.desktop.clients[&1].workspace, 1,
            "switch-client -p wraps to the previous workspace"
        );
        assert_eq!(
            state.desktop.clients[&2].workspace, bystander_workspace,
            "only the invoking viewer moves"
        );
        assert!(
            state.sessions[1].windows[0].panes().contains(&7),
            "no pane was moved or closed"
        );
        assert_eq!(state.panes.len(), 3, "switching never spawns or kills");
    }
}

/// `kill-window -t` names a tab by session and index, which stable IDs cannot address.
/// It stays Unavailable, and invoking it is refused before any pane is closed.
#[test]
fn kill_window_with_explicit_target_is_unavailable_and_kills_nothing() {
    let (action_kind, confirmed, command) = control_action("kill-window -t private:0");
    assert_eq!(
        action_kind,
        GridControlAction::Unavailable {
            reason: "kill-window with an explicit target is unavailable in CrewDesk".into()
        }
    );
    assert!(confirmed, "kill-window is always confirmed");
    assert!(matches!(
        command,
        Some(crate::commands::Cmd::KillWindow { target: Some(_) })
    ));
    assert_eq!(control_action("kill-window").0, GridControlAction::Core);

    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    state
        .bindings
        .insert("Q".into(), "kill-window -t private:0".into());
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let binding = model
        .bindings
        .iter()
        .find(|binding| binding.key == "Q")
        .expect("the explicit kill-window binding is published");
    assert!(matches!(
        binding.control.action,
        GridControlAction::Unavailable { .. }
    ));
    let id = binding.control.id.clone();
    let revision = model.revision;
    let shared = Arc::new(Mutex::new(state));
    for (input_seq, confirmed) in [(1, false), (2, true)] {
        let message = GridClientMessage::Action {
            request_id: input_seq,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: id.clone(),
                pane_id: 9,
                confirmed,
                input_seq,
            },
        };
        assert_eq!(
            action(&shared, 1, message),
            Err(GridError::InvalidRequest),
            "confirmed={confirmed}"
        );
    }
    let state = shared.lock().unwrap();
    assert_eq!(state.panes.len(), 3, "no pane was closed");
    assert_eq!(state.sessions.len(), 1, "no tab or workspace was closed");
    assert_eq!(state.sessions[0].windows[0].panes().len(), 3);
}

/// A layout leaf whose pane is already gone from `panes` is an orphan. The orphan
/// must leave with the tab, or killing the live panes never finishes the tab.
#[test]
fn kill_window_removes_orphaned_leaves_with_the_live_tab() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    // The orphan (3) sits first in layout order, before the live invoking pane (9).
    state.sessions[0].windows[0].layout = crate::layout::Preset::EvenVertical
        .build(&[3, 9, 7])
        .unwrap();
    let size = state.panes[&3].parser.screen().size();
    state.desktop.pane_changed(3, size, false, false);
    let orphan_version = state.desktop.panes[&3];
    state.panes.remove(&3);
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    client.acknowledged.insert(3, orphan_version);
    state.desktop.clients.insert(1, client);
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let id = model
        .bindings
        .iter()
        .find(|binding| binding.key == "&")
        .expect("the kill-window binding is published")
        .control
        .id
        .clone();
    let revision = model.revision;
    let shared = Arc::new(Mutex::new(state));
    let response = action(
        &shared,
        1,
        GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::InvokeControl {
                revision,
                id,
                pane_id: 9,
                confirmed: true,
                input_seq: 1,
            },
        },
    )
    .unwrap();
    assert!(matches!(
        response,
        GridServerMessage::Reply(GridReply {
            status: DeliveryStatus::Delivered,
            ..
        })
    ));
    let state = shared.lock().unwrap();
    assert!(state.panes.is_empty(), "both live panes are closed");
    assert!(
        state.sessions.is_empty(),
        "the orphan leaf must not keep its tab or workspace alive"
    );
    assert!(
        !state.desktop.panes.contains_key(&3),
        "the orphan's grid state is dropped"
    );
    assert!(!state.desktop.clients[&1].acknowledged.contains_key(&3));
}

/// `next-attention` with nothing waiting is a successful no-op. The invoking pane
/// stays selected, and focus, zoom, workspace and layout are left as they were.
#[test]
fn next_attention_with_nothing_to_attend_keeps_the_pane_and_changes_no_state() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    // Every pane is idle, so there is no Blocked or Done pane to jump to.
    report_attention(
        &mut state,
        &[
            (9, crate::api::Status::Idle),
            (3, crate::api::Status::Idle),
            (7, crate::api::Status::Idle),
        ],
    );
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let revision = model.revision;
    let id = model
        .bindings
        .iter()
        .find(|binding| binding.key == "Tab")
        .expect("next-attention is published")
        .control
        .id
        .clone();
    let shared = Arc::new(Mutex::new(state));
    let response = action(
        &shared,
        1,
        GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::InvokeControl {
                revision,
                id,
                pane_id: 9,
                confirmed: false,
                input_seq: 1,
            },
        },
    )
    .unwrap();
    let GridServerMessage::Reply(response) = response else {
        panic!("expected reply");
    };
    assert_eq!(response.status, DeliveryStatus::Delivered);
    assert_eq!(
        response.pane_id,
        Some(9),
        "the invoking pane stays selected"
    );
    assert_eq!(response.workspace_id, Some(1));
    let state = shared.lock().unwrap();
    let window = &state.sessions[0].windows[0];
    assert_eq!(window.active, 9);
    assert!(window.zoomed, "nothing jumped, so nothing unzoomed");
    assert_eq!(window.panes(), vec![9, 3, 7]);
    assert_eq!(state.desktop.clients[&1].focus.prior, None);
    assert_eq!(state.desktop.clients[&1].workspace, 1);
    // The shared post-action republish still runs (dirty and invalidate), as for
    // every accepted control; the checks above are the selection and layout state.
    assert_eq!(state.panes.len(), 3);
}

/// The no-op above must not mask staleness: a pane that has left its tab's layout is
/// still refused as StaleTarget, whether or not some other pane needs attention.
#[test]
fn next_attention_from_a_stale_pane_is_still_stale_target() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    // Pane 9 stays in `panes` but leaves the layout, so it is stale.
    state.sessions[0].windows[0].layout =
        crate::layout::Preset::EvenVertical.build(&[3, 7]).unwrap();
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let revision = model.revision;
    let id = model
        .bindings
        .iter()
        .find(|binding| binding.key == "Tab")
        .expect("next-attention is published")
        .control
        .id
        .clone();
    let shared = Arc::new(Mutex::new(state));
    let invoke = |input_seq| GridClientMessage::Action {
        request_id: input_seq,
        daemon_epoch: epoch.clone(),
        action: GridAction::InvokeControl {
            revision,
            id: id.clone(),
            pane_id: 9,
            confirmed: false,
            input_seq,
        },
    };
    // With a Blocked pane present and with nothing to attend, the stale origin errors.
    report_attention(
        &mut shared.lock().unwrap(),
        &[(3, crate::api::Status::Blocked)],
    );
    assert_eq!(action(&shared, 1, invoke(1)), Err(GridError::StaleTarget));
    report_attention(
        &mut shared.lock().unwrap(),
        &[(3, crate::api::Status::Idle)],
    );
    assert_eq!(action(&shared, 1, invoke(2)), Err(GridError::StaleTarget));
    let state = shared.lock().unwrap();
    assert_eq!(state.desktop.clients[&1].focus.prior, None);
    assert_eq!(state.panes.len(), 3, "nothing was closed");
}

fn subagent_fixture(content: &str) -> (Shared, GridLimits) {
    use crate::subagent::{ChildKey, Event};
    let shared: Shared = Arc::new(Mutex::new(crate::server::test_state()));
    {
        let mut state = shared.lock().unwrap();
        for index in 0..crate::subagent::MAX_CHILDREN {
            let key = ChildKey {
                pane: index / crate::subagent::MAX_CHILDREN_PER_PANE + 1,
                source: "demo:s".into(),
                child: format!("c{index}"),
            };
            state
                .subagents
                .apply(
                    &key,
                    Event::Output {
                        event_id: "1".into(),
                        text: content.into(),
                    },
                )
                .unwrap();
        }
    }
    (shared, GridLimits::default())
}

#[test]
fn subagent_update_is_sent_once_per_revision_and_round_trips() {
    let (shared, limits) = subagent_fixture("line");
    let snapshot = subagents_update(&shared, None, &limits).expect("first snapshot");
    assert_eq!(snapshot.children.len(), crate::subagent::MAX_CHILDREN);
    assert_eq!(snapshot.children[0].content, "line");
    assert!(subagents_update(&shared, Some(snapshot.revision), &limits).is_none());

    let message = ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot.clone())));
    let mut wire = Vec::new();
    grid::write_frame(&mut wire, &message, limits.frame_bytes).unwrap();
    let read: ServerMsg = grid::read_frame(&mut wire.as_slice(), limits.frame_bytes).unwrap();
    let ServerMsg::Grid(read) = read else {
        panic!("expected a grid message");
    };
    assert_eq!(*read, GridServerMessage::Subagents(snapshot));
}

#[test]
fn subagent_update_always_fits_and_keeps_every_child_visible() {
    let (shared, limits) = subagent_fixture(&"\"".repeat(crate::subagent::MAX_CHUNK_BYTES));
    let small = GridLimits {
        frame_bytes: crate::subagent::MIN_FRAME_BYTES,
        ..limits
    };
    let snapshot = subagents_update(&shared, None, &small).expect("snapshot");
    assert_eq!(snapshot.children.len(), crate::subagent::MAX_CHILDREN);
    let message = ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot)));
    assert!(grid::fits_frame(&message, small.frame_bytes));
}

#[test]
fn longest_child_metadata_fits_the_smallest_frame_that_gets_the_capability() {
    use crate::subagent::{
        ChildState, ChildView, MAX_CHILDREN, MAX_LABEL_CHARS, MAX_MESSAGE_CHARS, MIN_FRAME_BYTES,
        Snapshot,
    };
    let id = |index: usize| format!("{index:02}{}", "x".repeat(78));
    let snapshot = Snapshot {
        daemon_epoch: "e".repeat(256),
        revision: u64::MAX,
        children: (0..MAX_CHILDREN)
            .map(|index| ChildView {
                pane_id: u64::MAX,
                source: id(index),
                child: id(index),
                agent: Some(id(index)),
                label: "𝕏".repeat(MAX_LABEL_CHARS),
                state: ChildState::Unknown,
                message: Some("𝕏".repeat(MAX_MESSAGE_CHARS)),
                content: String::new(),
                truncated: true,
                stop_reported: true,
            })
            .collect(),
    };
    assert!(snapshot.validate());
    let message = ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot)));
    assert!(grid::fits_frame(&message, MIN_FRAME_BYTES));
}

#[test]
fn the_smallest_valid_frame_keeps_its_connection_without_the_capability() {
    let welcome = |frame_bytes| {
        let mut welcome = grid::negotiate(
            &GridHello {
                receive_limits: GridLimits {
                    frame_bytes,
                    ..GridLimits::default()
                },
                optional_capabilities: vec!["subagents".into()],
                ..Default::default()
            },
            "epoch",
            1,
            CAPABILITIES,
        )
        .expect("a valid frame limit is accepted");
        withhold_unfit_subagents(&mut welcome);
        welcome.enabled_capabilities
    };
    assert!(!welcome(2048).iter().any(|c| c == "subagents"));
    assert!(
        welcome(crate::subagent::MIN_FRAME_BYTES)
            .iter()
            .any(|c| c == "subagents")
    );
}

/// A failed `source-file` still republishes. The state is marked dirty, the desktop
/// view is invalidated, and the viewer gets InvalidRequest.
#[test]
fn source_file_failure_marks_dirty_invalidates_and_is_refused() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    // An absolute path that does not exist: `reload_config` fails before it applies
    // anything.
    let path = std::env::temp_dir().join(format!(
        "crewdesk-missing-source-{}-{}.conf",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    assert!(!path.exists());
    let line = format!(
        "source-file {}",
        crate::commands::quote(&path.to_string_lossy())
    );
    state.bindings.insert("Q".into(), line);
    state.dirty = false;
    let prefix_before = state.cfg.prefix.clone();
    let view_before = state.desktop.view_revision;
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let revision = model.revision;
    let id = model
        .bindings
        .iter()
        .find(|binding| binding.key == "Q")
        .expect("the source-file binding is published")
        .control
        .id
        .clone();
    let shared = Arc::new(Mutex::new(state));
    let message = GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch,
        action: GridAction::InvokeControl {
            revision,
            id,
            pane_id: 9,
            confirmed: false,
            input_seq: 1,
        },
    };
    assert_eq!(action(&shared, 1, message), Err(GridError::InvalidRequest));
    let state = shared.lock().unwrap();
    assert!(state.dirty, "the failed reload is marked dirty");
    assert!(
        state.desktop.view_revision > view_before,
        "native viewers are republished"
    );
    assert_eq!(state.cfg.prefix, prefix_before, "nothing was applied");
    assert_eq!(state.panes.len(), 3);
}

/// A TOML profile can apply its prefix before a failing `commands` entry reports the
/// error. The viewer must then receive the controls that were actually applied.
#[test]
fn source_file_partial_failure_republishes_the_applied_controls() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let version = state.desktop.panes[&9];
    let mut client = subscription(&["controls"]);
    client.acknowledged.insert(9, version);
    state.desktop.clients.insert(1, client);
    let path = std::env::temp_dir().join(format!(
        "crewdesk-partial-source-{}-{}.toml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::write(
        &path,
        "prefix = 'C-a'\ncommands = ['definitely-not-a-command']\n",
    )
    .unwrap();
    let line = format!(
        "source-file {}",
        crate::commands::quote(&path.to_string_lossy())
    );
    state.bindings.insert("E".into(), line);
    assert_eq!(controls(&state).unwrap().0.prefix, "C-b");
    let view_before = state.desktop.view_revision;
    let epoch = state.events.epoch().to_owned();
    let model = controls(&state).unwrap().0;
    let revision = model.revision;
    let id = model
        .bindings
        .iter()
        .find(|binding| binding.key == "E")
        .expect("the source-file binding is published")
        .control
        .id
        .clone();
    let shared = Arc::new(Mutex::new(state));
    let message = GridClientMessage::Action {
        request_id: 1,
        daemon_epoch: epoch,
        action: GridAction::InvokeControl {
            revision,
            id,
            pane_id: 9,
            confirmed: false,
            input_seq: 1,
        },
    };
    let result = action(&shared, 1, message);
    let _ = std::fs::remove_file(&path);
    assert_eq!(result, Err(GridError::InvalidRequest));
    let state = shared.lock().unwrap();
    assert_eq!(
        state.cfg.prefix, "C-a",
        "the profile's prefix is applied before the error"
    );
    assert!(state.dirty);
    assert!(
        state.desktop.view_revision > view_before,
        "native viewers are republished"
    );
    assert_eq!(
        controls(&state).unwrap().0.prefix,
        "C-a",
        "the republished controls carry the applied prefix"
    );
}

#[test]
fn stale_grid_epoch_rejects_pointer_and_history_but_delivers_text_key_paste_and_composition() {
    use crate::desktop_protocol::{KeyModifiers, PointerButton, PointerKind, TerminalKey};
    let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
    let size = state.panes[&9].parser.screen().size();
    state.desktop.pane_changed(9, size, false, false);
    let stale_version = state.desktop.panes[&9];
    let mut client = subscription(&["pointer", "history", "composition", "text", "key", "paste"]);
    client.acknowledged.insert(9, stale_version);
    state.desktop.clients.insert(1, client);
    // Simulate a resize / alternate-screen toggle advancing `grid` before the viewer
    // acknowledges the next snapshot.
    state
        .desktop
        .pane_changed(9, (size.0, size.1 + 4), false, true);
    let current_version = state.desktop.panes[&9];
    assert!(current_version.grid > stale_version.grid);
    let epoch = state.events.epoch().to_owned();
    let stale_target = GridTarget {
        daemon_epoch: epoch.clone(),
        pane_id: 9,
        grid_epoch: stale_version.grid,
    };
    let shared = Arc::new(Mutex::new(state));

    // Coordinate- and history-indexed requests still reject a stale `grid_epoch`.
    assert_eq!(
        action(
            &shared,
            1,
            GridClientMessage::Pointer {
                request_id: 1,
                target: stale_target.clone(),
                input_seq: 1,
                row: 0,
                col: 0,
                button: PointerButton::Left,
                kind: PointerKind::Press,
                modifiers: KeyModifiers::default(),
            }
        ),
        Err(GridError::StaleTarget)
    );
    assert_eq!(
        action(
            &shared,
            1,
            GridClientMessage::HistoryPage {
                request_id: 2,
                target: stale_target.clone(),
                history_epoch: current_version.history,
                offset_from_live_rows: 1,
                count: 1,
            }
        ),
        Err(GridError::StaleTarget)
    );
    assert_eq!(input.load(Ordering::SeqCst), 0);

    // IME composition and committed text on the existing acknowledged pane succeed
    // across the grid_epoch bump, while still enforcing pane existence and input_seq.
    assert!(
        action(
            &shared,
            1,
            GridClientMessage::Composition {
                request_id: 3,
                target: stale_target.clone(),
                active: true,
            }
        )
        .is_ok()
    );
    // Capture keeps the active composition across a grid_epoch advance on the same pane.
    let (frame, _) = capture(&shared, 1, None).unwrap().grid.unwrap();
    assert_eq!(frame.focus.composition_pane, Some(9));

    let commit = |target: GridTarget, seq: u64, text: &str| GridClientMessage::TextCommit {
        request_id: 10 + seq,
        target,
        input_seq: seq,
        text: text.into(),
    };
    // While composition is pinned to pane 9, another pane is rejected.
    assert_eq!(
        action(
            &shared,
            1,
            commit(
                GridTarget {
                    daemon_epoch: epoch.clone(),
                    pane_id: 3,
                    grid_epoch: stale_version.grid,
                },
                1,
                "x"
            )
        ),
        Err(GridError::StaleTarget)
    );
    // Non-existent pane or future grid_epoch is rejected.
    assert_eq!(
        action(
            &shared,
            1,
            commit(
                GridTarget {
                    daemon_epoch: epoch.clone(),
                    pane_id: 999,
                    grid_epoch: stale_version.grid,
                },
                1,
                "x"
            )
        ),
        Err(GridError::StaleTarget)
    );
    assert_eq!(
        action(
            &shared,
            1,
            commit(
                GridTarget {
                    daemon_epoch: epoch,
                    pane_id: 9,
                    grid_epoch: current_version.grid + 1,
                },
                1,
                "x"
            )
        ),
        Err(GridError::StaleTarget)
    );

    // Old-epoch TextCommit delivers and clears the composition lock.
    let GridServerMessage::Reply(reply_msg) =
        action(&shared, 1, commit(stale_target.clone(), 1, "測試")).unwrap()
    else {
        panic!("expected reply");
    };
    assert_eq!(reply_msg.status, DeliveryStatus::Delivered);
    assert_eq!(input.load(Ordering::SeqCst), "測試".len());
    assert_eq!(shared.lock().unwrap().desktop.clients[&1].composition, None);

    // Duplicate input_seq is still rejected.
    assert_eq!(
        action(&shared, 1, commit(stale_target.clone(), 1, "a")),
        Err(GridError::WrongSequence)
    );

    // Old-epoch Key and Paste with strictly increasing input_seq also deliver.
    assert!(
        action(
            &shared,
            1,
            GridClientMessage::Key {
                request_id: 20,
                target: stale_target.clone(),
                input_seq: 2,
                key: TerminalKey::Character('a'),
                modifiers: KeyModifiers::default(),
                repeat: false,
            }
        )
        .is_ok()
    );
    assert!(
        action(
            &shared,
            1,
            GridClientMessage::Paste {
                request_id: 21,
                target: stale_target,
                input_seq: 3,
                text: "ok".into(),
            }
        )
        .is_ok()
    );
    assert_eq!(input.load(Ordering::SeqCst), "測試".len() + 1 + 2);
}

/// Review round 4: the size check must measure the `ServerMsg::Grid` envelope that is
/// actually written. 174,754 U+0001 fit as a bare clipboard message (1,048,575 bytes)
/// but not once wrapped (1,048,584 bytes); 174,752 fit wrapped (1,048,572 bytes).
#[test]
fn app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy() {
    let limit = GridLimits::default().frame_bytes;
    assert_eq!(limit, 1 << 20);
    let wrapped = |count: usize| {
        ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(GridClipboard {
            pane_id: 1,
            text: "\u{1}".repeat(count),
        })))
    };
    let bare = GridServerMessage::Clipboard(GridClipboard {
        pane_id: 1,
        text: "\u{1}".repeat(174_754),
    });
    assert_eq!(serde_json::to_vec(&bare).unwrap().len(), 1_048_575);
    assert!(
        grid::fits_frame(&bare, limit),
        "the bare message alone fits"
    );
    let over = wrapped(174_754);
    assert_eq!(serde_json::to_vec(&over).unwrap().len(), 1_048_584);
    assert!(!grid::fits_frame(&over, limit));
    let mut out = Vec::new();
    assert!(grid::write_frame(&mut out, &over, limit).is_err());
    assert!(out.is_empty(), "nothing partial is written");
    let under = wrapped(174_752);
    assert_eq!(serde_json::to_vec(&under).unwrap().len(), 1_048_572);
    assert!(grid::fits_frame(&under, limit));
    let mut out = Vec::new();
    grid::write_frame(&mut out, &under, limit).unwrap();
    assert_eq!(out.len(), 4 + 1_048_572);

    let mut hub = Hub::default();
    let (wake, receiver) = mpsc::sync_channel(1);
    let mut client = subscription(&["clipboard"]);
    client.wake = wake;
    hub.clients.insert(1, client);
    let closed = hub.clients[&1].closed.clone();
    let mailbox = hub.clients[&1].clipboard.clone();
    // Oversized once wrapped: dropped, nothing stored or rung, the viewer stays connected.
    assert_eq!(hub.app_clipboard(1, 1, &"\u{1}".repeat(174_754)), 0);
    assert!(mailbox.lock().unwrap().is_none());
    assert!(receiver.try_recv().is_err());
    assert!(!closed.load(Ordering::Acquire));
    assert!(hub.clients.contains_key(&1));
    // Just fitting: stored for the worker, which writes it with the same cap.
    assert_eq!(hub.app_clipboard(1, 1, &"\u{1}".repeat(174_752)), 1);
    assert!(matches!(receiver.try_recv(), Ok(Wake::Dirty)));
    let Some(copy) = mailbox.lock().unwrap().take() else {
        panic!("expected a stored clipboard copy");
    };
    let mut out = Vec::new();
    grid::write_frame(
        &mut out,
        &ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(copy))),
        limit,
    )
    .unwrap();
    // A later small copy still reaches the same viewer.
    assert_eq!(hub.app_clipboard(1, 1, "ok"), 1);
    assert_eq!(
        mailbox.lock().unwrap().as_ref().map(|c| c.text.as_str()),
        Some("ok")
    );
}

/// SRV-1: the pane reader's `pane_changed` fills the capacity-one wake slot with
/// `Wake::Dirty` just before the OSC 52 copy is handed over. The copy must survive.
#[test]
fn app_clipboard_survives_a_full_wake_slot() {
    let mut hub = Hub::default();
    let (wake, receiver) = mpsc::sync_channel(1);
    wake.try_send(Wake::Dirty).unwrap();
    let mut client = subscription(&["clipboard"]);
    client.wake = wake;
    hub.clients.insert(1, client);
    let mailbox = hub.clients[&1].clipboard.clone();
    assert_eq!(hub.app_clipboard(1, 7, "copied"), 1);
    let copy = mailbox.lock().unwrap().take().expect("the copy is kept");
    assert_eq!(copy.pane_id, 7);
    assert_eq!(copy.text, "copied");
    // The one pending wake is enough for the worker to drain the mailbox.
    assert!(matches!(receiver.try_recv(), Ok(Wake::Dirty)));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn a_newer_app_copy_replaces_an_undelivered_one() {
    let mut hub = Hub::default();
    let (wake, _receiver) = mpsc::sync_channel(1);
    let mut client = subscription(&["clipboard"]);
    client.wake = wake;
    hub.clients.insert(1, client);
    let mailbox = hub.clients[&1].clipboard.clone();
    assert_eq!(hub.app_clipboard(1, 1, "first"), 1);
    assert_eq!(hub.app_clipboard(1, 2, "second"), 1);
    let copy = mailbox.lock().unwrap().take().unwrap();
    assert_eq!((copy.pane_id, copy.text.as_str()), (2, "second"));
    assert!(mailbox.lock().unwrap().is_none());
}

/// Two workspaces (ids 1 and 2, panes 9+3 and 7), no TUI client. Workspace 1 is the shared
/// one; client 1 follows it, client 2 has an IME composition and is independent.
fn follow_state() -> Shared {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    state.sessions[0].windows[0].layout =
        crate::layout::Preset::EvenVertical.build(&[9, 3]).unwrap();
    let mut other = crate::server::test_session("other", 40, 11, 7);
    other.id = 2;
    other.last_used = Instant::now() - Duration::from_secs(10);
    state.sessions.push(other);
    state.desktop.clients.insert(1, subscription(&["controls"]));
    let mut independent = subscription(&["controls"]);
    independent.composition = Some(GridTarget {
        daemon_epoch: state.events.epoch().to_owned(),
        pane_id: 9,
        grid_epoch: 1,
    });
    state.desktop.clients.insert(2, independent);
    // As attach does for the first native viewer.
    state.native_viewer_attached(1);
    Arc::new(Mutex::new(state))
}

/// Moves pane 3 out of workspace 1 into a third workspace (id 3, named `name`), last used
/// `age` ago. The mock only has live panes 9, 3 and 7.
fn push_third_workspace(shared: &Shared, name: &str, age: Duration) {
    let mut state = shared.lock().unwrap();
    let window = &mut state.sessions[0].windows[0];
    window.layout = crate::layout::Node::Leaf(9);
    window.active = 9;
    let mut third = crate::server::test_session(name, 40, 11, 3);
    third.id = 3;
    third.last_used = Instant::now() - age;
    state.sessions.push(third);
}

fn workspaces(shared: &Shared) -> (usize, usize) {
    let state = shared.lock().unwrap();
    (
        state.desktop.clients[&1].workspace,
        state.desktop.clients[&2].workspace,
    )
}

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// Explicit focus follows the shown workspace across background creation and
    /// requests in arbitrary order. A viewer editing an IME composition stays put (034e14b).
    #[test]
    fn prop_desktop_explicit_focus_moves_only_following_viewers(
        name in "[a-z]{1,15}",
        targets in prop::collection::vec(prop::sample::select(vec![(9, 1), (7, 2), (3, 3)]), 2..14),
    ) {
        let shared = follow_state();
        push_third_workspace(&shared, &format!("background-{name}"), Duration::ZERO);
        prop_assert_eq!(workspaces(&shared), (1, 1));
        for (pane, workspace) in targets {
            crate::api::handle(&shared, crate::api::Request::PaneFocus { pane }).unwrap();
            prop_assert_eq!(workspaces(&shared), (workspace, 1));
        }
    }

    /// Orphan branches can be unlinked without removing live neighbors
    /// (22cefee).
    #[test]
    fn prop_desktop_orphan_removal_preserves_live_leaves(
        count in 1usize..8,
        position in 0usize..8,
    ) {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let orphan_ids: Vec<_> = (100..100 + count).collect();
        let mut leaves = orphan_ids.clone();
        leaves.insert(position % (count + 1), 9);
        let window = &mut state.sessions[0].windows[0];
        window.layout = crate::layout::Preset::EvenVertical.build(&leaves).unwrap();
        window.active = 9;
        for orphan in orphan_ids {
            prop_assert!(state.remove_orphan_leaf(orphan));
            prop_assert!(state.locate(orphan).is_none());
        }
        prop_assert!(!state.remove_orphan_leaf(9));
        prop_assert_eq!(state.sessions[0].windows[0].panes(), vec![9]);
    }
}

#[test]
fn explicit_pane_focus_in_another_workspace_moves_following_native_viewers_only() {
    use crate::api::Request;
    let shared = follow_state();
    crate::api::handle(&shared, Request::PaneFocus { pane: 7 }).unwrap();
    assert_eq!(workspaces(&shared), (2, 1), "composition viewer stays");
    // Same-workspace focus changes nothing; focusing back follows again.
    crate::api::handle(&shared, Request::PaneFocus { pane: 7 }).unwrap();
    assert_eq!(workspaces(&shared), (2, 1));
    crate::api::handle(&shared, Request::PaneFocus { pane: 3 }).unwrap();
    assert_eq!(workspaces(&shared), (1, 1));
}

#[test]
fn workspace_focus_without_a_tui_client_moves_the_following_native_viewer() {
    use crate::api::Request;
    let shared = follow_state();
    assert!(shared.lock().unwrap().clients.is_empty());
    crate::api::handle(
        &shared,
        Request::Workspace(crate::workspace::Request::WorkspaceFocus {
            workspace: "other".into(),
        }),
    )
    .unwrap();
    assert_eq!(workspaces(&shared), (2, 1));
}

#[test]
fn plain_focus_pane_and_focus_inside_the_followed_workspace_never_move_native_viewers() {
    // Split, new tab and workspace creation spawn real panes (they need the packaged hub
    // binary), so they cannot run here. Their no-focus paths never call follow_workspace;
    // this pins the building blocks: plain focus_pane (used by background and autofocus
    // paths) and a focus that stays in the shared workspace.
    let shared = follow_state();
    let mut state = shared.lock().unwrap();
    state.focus_pane(7);
    assert_eq!(state.desktop.clients[&1].workspace, 1);
    state.sessions[0].last_used = Instant::now();
    assert!(state.focus_pane_following(3));
    assert_eq!(state.desktop.clients[&1].workspace, 1);
    assert_eq!(state.desktop.clients[&2].workspace, 1);
}

#[test]
fn a_detached_new_workspace_becoming_most_recent_does_not_stop_viewers_following() {
    use crate::api::Request;
    let shared = follow_state();
    // `new -d` creates the workspace with a fresh `last_used`: it is now the MRU one,
    // yet no viewer moved to it.
    push_third_workspace(&shared, "detached", Duration::ZERO);
    {
        let state = shared.lock().unwrap();
        let mru = state.target_session(None).unwrap();
        assert_eq!(state.sessions[mru].id, 3);
        assert_eq!(state.shared_workspace_id(), Some(1));
    }
    crate::api::handle(&shared, Request::PaneFocus { pane: 7 }).unwrap();
    assert_eq!(
        workspaces(&shared),
        (2, 1),
        "follower moved from the followed workspace"
    );
    crate::api::handle(&shared, Request::PaneFocus { pane: 3 }).unwrap();
    assert_eq!(workspaces(&shared), (3, 1));
}

#[test]
fn closing_the_followed_workspace_falls_back_and_following_resumes() {
    use crate::api::Request;
    let shared = follow_state();
    push_third_workspace(&shared, "third", Duration::from_secs(20));
    crate::api::handle(&shared, Request::PaneFocus { pane: 7 }).unwrap();
    assert_eq!(workspaces(&shared), (2, 1));
    {
        let mut state = shared.lock().unwrap();
        let si = state.sessions.iter().position(|s| s.id == 2).unwrap();
        state.kill_session(si);
        // The viewer's own close handling re-points it at the most recent workspace.
        super::target::retarget_after_close(&mut state, 1, 2).unwrap();
        assert_eq!(
            state.followed_workspace_id(),
            None,
            "closed workspace is stale"
        );
        assert_eq!(state.shared_workspace_id(), Some(1));
    }
    assert_eq!(workspaces(&shared), (1, 1));
    crate::api::handle(&shared, Request::PaneFocus { pane: 3 }).unwrap();
    assert_eq!(workspaces(&shared), (3, 1));
    crate::api::handle(&shared, Request::PaneFocus { pane: 9 }).unwrap();
    assert_eq!(workspaces(&shared), (1, 1));
}

#[test]
fn a_viewer_that_moved_itself_still_follows_the_next_explicit_focus() {
    use crate::api::Request;
    let shared = follow_state();
    push_third_workspace(&shared, "third", Duration::from_secs(20));
    // Autofocus, select_tab, last-pane and switch-client set the workspace directly,
    // leaving the tracked followed workspace (1) behind.
    shared
        .lock()
        .unwrap()
        .desktop
        .clients
        .get_mut(&1)
        .unwrap()
        .workspace = 3;
    crate::api::handle(&shared, Request::PaneFocus { pane: 7 }).unwrap();
    assert_eq!(workspaces(&shared), (2, 1), "composition viewer stays");
    crate::api::handle(&shared, Request::PaneFocus { pane: 3 }).unwrap();
    assert_eq!(workspaces(&shared), (3, 1));
}

#[test]
fn a_viewer_reattaching_on_another_workspace_keeps_following() {
    use crate::api::Request;
    let shared = follow_state();
    push_third_workspace(&shared, "third", Duration::from_secs(20));
    {
        let mut state = shared.lock().unwrap();
        state.desktop.clients.remove(&1);
        let mut again = subscription(&["controls"]);
        again.workspace = 3;
        state.desktop.clients.insert(3, again);
        // As attach does with `hello.workspace_id = 3`.
        state.native_viewer_attached(3);
        assert_eq!(state.followed_workspace_id(), Some(3));
    }
    crate::api::handle(&shared, Request::PaneFocus { pane: 7 }).unwrap();
    let state = shared.lock().unwrap();
    assert_eq!(state.desktop.clients[&3].workspace, 2);
    assert_eq!(
        state.desktop.clients[&2].workspace, 1,
        "composition viewer stays"
    );
}

#[test]
fn unchanged_capture_skips_grid_but_rechecks_viewer_scroll_and_metadata() {
    let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
    for pane in state.panes.values_mut() {
        pane.last_output = Instant::now() - Duration::from_secs(30);
    }
    let live_id = state.desktop.insert_test_client(&["controls"]);
    let scrolled_id = state.desktop.insert_test_client(&["scroll"]);
    let shared = Arc::new(Mutex::new(state));
    let capture = |client, previous| capture(&shared, client, previous).unwrap();
    let first = capture(live_id, None);
    let controls_revision = first.controls.unwrap().revision;
    let (live_frame, live_views) = first.grid.unwrap();
    let (other_frame, other_views) = capture(scrolled_id, None).grid.unwrap();
    let live = Some((&live_frame, live_views.as_slice()));
    let other = Some((&other_frame, other_views.as_slice()));

    {
        let mut state = shared.lock().unwrap();
        let hidden = state.panes.get_mut(&3).unwrap();
        hidden.parser.process(b"new output in a hidden pane");
        let size = hidden.parser.screen().size();
        state.desktop.pane_changed(3, size, false, false);
    }
    let unchanged = capture(live_id, live);
    assert!(unchanged.grid.is_none());
    assert_eq!(unchanged.controls.unwrap().revision, controls_revision);

    {
        let mut state = shared.lock().unwrap();
        state.cfg.toolbar = !state.cfg.toolbar;
        state.desktop.invalidate();
    }
    let controls_only = capture(live_id, live);
    assert!(controls_only.grid.is_none());
    assert_ne!(controls_only.controls.unwrap().revision, controls_revision);

    {
        let mut state = shared.lock().unwrap();
        let rows = state.panes[&9].parser.screen().retained_scrollback_rows();
        let grid = state.desktop.panes[&9].grid;
        state
            .desktop
            .clients
            .get_mut(&scrolled_id)
            .unwrap()
            .scroll
            .insert(9, ScrollPin::new(7, rows, grid));
        state.desktop.invalidate();
    }
    let (scrolled, _) = capture(scrolled_id, other).grid.unwrap();
    assert!(!scrolled.panes[0].cursor.visible);
    assert!(capture(live_id, live).grid.is_none());

    {
        let mut state = shared.lock().unwrap();
        state.sessions[0].windows[0].name = "重新命名".into();
        state.desktop.invalidate();
    }
    let (renamed, _) = capture(live_id, live).grid.unwrap();
    assert_eq!(renamed.tabs[0].title, "重新命名");
    assert_eq!(renamed.panes, live_frame.panes);

    {
        let mut state = shared.lock().unwrap();
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.process(b"\x1b[?1049halternate");
        let size = pane.parser.screen().size();
        state.desktop.pane_changed(9, size, true, false);
    }
    let (alternate, _) = capture(live_id, Some((&renamed, live_views.as_slice())))
        .grid
        .unwrap();
    assert!(alternate.panes[0].modes.alternate_screen);
    assert_ne!(alternate.panes[0].grid_epoch, renamed.panes[0].grid_epoch);
}
