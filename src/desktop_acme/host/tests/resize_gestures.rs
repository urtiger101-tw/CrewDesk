use super::keys_rename::key_event;
use super::*;

#[test]
fn resize_mouse_routes_moves_release_and_double_click_through_backend() {
    for snap in [false, true] {
        let (mut host, sent, point) = resize_host(snap);
        host.pointer_moved(point);
        assert_eq!(host.cursor, CursorIcon::ResizeHorizontal);
        host.pointer_button(true, point, 0);
        assert!(matches!(host.press, Some(Press::Resize(_))));
        let cell = host.app.cell.unwrap().0;
        host.pointer_moved((point.0 + cell, point.1));
        host.pointer_button(false, (point.0 + 2.0 * cell, point.1), 0);
        let actions = sent.lock().unwrap();
        assert!(matches!(actions.as_slice(), [
            GuiAction::ResizePane { pane_id: 1, other_pane_id: 2, position: Some(first), .. },
            GuiAction::ResizePane { pane_id: 1, other_pane_id: 2, position: Some(last), .. },
        ] if (*first - 61.0).abs() < 0.01 && (*last - 62.0).abs() < 0.01));
        drop(actions);
        sent.lock().unwrap().clear();
        for _ in 0..2 {
            host.pointer_button(true, point, 0);
            host.pointer_button(false, point, 0);
        }
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::ResizePane { position: None, .. }]
        ));
    }
}

#[test]
fn resize_header_close_and_focus_loss_do_not_steal_or_flush_gestures() {
    let (mut host, sent, point) = resize_host(true);
    let header = host
        .hits
        .iter()
        .find_map(|h| (h.action == UiAction::FocusPane(1)).then_some(h.rect))
        .unwrap();
    let header_point = (header[0] + header[2] - 1.0, header[1] + 10.0);
    host.pointer_button(true, header_point, 0);
    assert!(matches!(host.press, Some(Press::Header(_))));
    host.pointer_button(false, header_point, 0);
    let close = host
        .hits
        .iter()
        .find_map(|h| (h.action == UiAction::ClosePane(1)).then_some(h.rect))
        .unwrap();
    let close_point = (close[0] + close[2] / 2.0, close[1] + close[3] / 2.0);
    host.pointer_button(true, close_point, 0);
    host.pointer_button(false, close_point, 0);
    assert!(matches!(host.dialog, Dialog::ClosePane { pane_id: 1, .. }));
    host.set_dialog(Dialog::None);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    assert!(matches!(host.press, Some(Press::Resize(_))));
    host.pointer_moved((point.0 + 12.0, point.1));
    sent.lock().unwrap().clear();
    host.event(PlatformEvent::FocusChanged {
        window: WindowId(1),
        gained: false,
        node_id: 0,
    });
    assert!(host.press.is_none());
    assert!(!host.pointer.pressed);
    host.pointer_button(false, (point.0 + 24.0, point.1), 0);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn resize_shortcut_routes_only_when_capable_unzoomed_and_unblocked() {
    let (mut host, sent, _) = resize_host(false);
    let chord = || PlatformEvent::Key {
        window: WindowId(1),
        key: PlatformKey::ArrowRight,
        pressed: true,
        shift: true,
        ctrl: true,
        alt: true,
        meta: false,
        repeat: false,
        text: None,
        character: None,
    };
    host.event(chord());
    assert!(
        matches!(sent.lock().unwrap().as_slice(), [GuiAction::ResizePane { position: Some(p), .. }] if (*p - 62.0).abs() < 0.01)
    );
    sent.lock().unwrap().clear();
    host.app.state.pane_resize = false;
    host.event(chord());
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::Key {
            key: TerminalKey::Right,
            ..
        }]
    ));
    sent.lock().unwrap().clear();
    host.app.state.pane_resize = true;
    host.set_dialog(Dialog::About);
    host.event(chord());
    assert!(sent.lock().unwrap().is_empty());
    host.set_dialog(Dialog::None);
    host.menu = Some(MenuState {
        kind: MenuKind::Overflow,
        selected: 0,
    });
    host.event(chord());
    assert!(sent.lock().unwrap().is_empty());
    host.menu = None;
    Arc::make_mut(host.app.state.frame.as_mut().unwrap())
        .layouts
        .truncate(1);
    host.event(chord());
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::Key {
            key: TerminalKey::Right,
            ..
        }]
    ));
}

#[test]
fn resize_shortcut_falls_back_to_terminal_when_no_action_is_possible() {
    for scenario in ["capability", "zoom", "single", "non-native"] {
        let (mut host, sent, _) = resize_host(false);
        match scenario {
            "capability" => host.app.state.pane_resize = false,
            "zoom" => {
                let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
                frame.layouts.truncate(1);
                frame.layouts[0].cols = frame.viewport.cols;
            }
            "single" => {
                let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
                frame.layouts.truncate(1);
                frame.panes.truncate(1);
                frame.layouts[0].cols = frame.viewport.cols;
            }
            "non-native" => {
                Arc::make_mut(host.app.state.frame.as_mut().unwrap()).layouts[1].cols -= 1;
            }
            _ => unreachable!(),
        }
        for repeat in [false, true] {
            assert!(
                !host.shortcut_key(UiAction::ResizeDirection(Direction::Right), repeat),
                "{scenario}"
            );
            let mut event = key_event(PlatformKey::ArrowRight);
            if let PlatformEvent::Key {
                shift,
                ctrl,
                alt,
                repeat: key_repeat,
                ..
            } = &mut event
            {
                *shift = true;
                *ctrl = true;
                *alt = true;
                *key_repeat = repeat;
            }
            host.event(event);
            assert!(
                matches!(sent.lock().unwrap().as_slice(),
                [GuiAction::Key { key: TerminalKey::Right, modifiers, repeat: sent_repeat, .. }]
                if modifiers.shift && modifiers.control && modifiers.alt && *sent_repeat == repeat),
                "{scenario}"
            );
            sent.lock().unwrap().clear();
        }
    }
}

#[test]
fn resize_key_repeat_is_throttled_but_consumed() {
    let (mut host, sent, _) = resize_host(false);
    let now = Instant::now();
    assert!(host.resize_direction(Direction::Right, false, now));
    for ms in [10, 49, 50, 60, 100] {
        assert!(host.resize_direction(Direction::Right, true, now + Duration::from_millis(ms)));
    }
    assert_eq!(sent.lock().unwrap().len(), 3);
    assert!(
        sent.lock()
            .unwrap()
            .iter()
            .all(|action| matches!(action, GuiAction::ResizePane { .. }))
    );
    host.app.state.pane_resize = false;
    assert!(!host.shortcut_key(UiAction::ResizeDirection(Direction::Right), true));
}

#[test]
fn resize_final_queue_full_retries_only_latest_on_platform_event() {
    let mut q = QueueFixture::new();
    q.fill();
    q.release(1.0);
    q.release(2.0);
    assert!(!q.host.event(key_release()));
    assert!(q.host.pane_resize.has_pending()); // Still full: retain the latest.
    assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
    assert!(!q.host.event(key_release()));
    assert!(matches!(q.receiver.try_recv().unwrap(),
        GuiAction::ResizePane { position: Some(position), .. } if (position - 62.0).abs() < 0.01));
    assert!(!q.host.pane_resize.has_pending());
    assert!(matches!(
        q.receiver.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
}

#[test]
fn rejected_motion_keeps_pending_final_until_wake_retry() {
    let mut q = QueueFixture::new();
    q.fill();
    q.release(1.0);
    q.host.pointer_button(true, q.point, 0);
    assert!(matches!(q.host.press, Some(Press::Resize(_))));
    q.host.pointer_moved((q.point.0 + 2.0 * q.cell, q.point.1));
    assert!(q.host.pane_resize.has_pending());
    assert!(q.host.cancel_drag());
    assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
    assert!(!q.host.wake());
    assert!(matches!(q.receiver.try_recv().unwrap(),
        GuiAction::ResizePane { position: Some(position), .. } if (position - 61.0).abs() < 0.01));
    assert!(!q.host.pane_resize.has_pending());
}

#[test]
fn resize_pending_drops_stale_target_and_preserves_poll_redraw() {
    for scenario in ["epoch", "workspace", "tab", "pane"] {
        let mut q = QueueFixture::new();
        q.fill();
        q.release(2.0);
        let mut next = q.host.app.state.clone();
        let frame = Arc::make_mut(next.frame.as_mut().unwrap());
        match scenario {
            "epoch" => frame.daemon_epoch.push_str("-new"),
            "workspace" => frame.active_workspace = Some(2),
            "tab" => frame.active_tab = Some(2),
            "pane" => frame.layouts[1].pane_id = 99,
            _ => unreachable!(),
        }
        *q.next.lock().unwrap() = Some(next);
        assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
        assert!(
            q.host.event(key_release()),
            "poll change must request redraw: {scenario}"
        );
        assert!(!q.host.pane_resize.has_pending(), "{scenario}");
        assert!(
            matches!(
                q.receiver.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ),
            "{scenario}"
        );
    }
}

#[test]
fn resize_pending_drops_on_hub_switch_even_with_same_epoch_and_ids() {
    let mut q = QueueFixture::new();
    q.fill();
    q.release(2.0);
    let mut next = q.host.app.state.clone();
    next.active_hub = "other-hub".into();
    *q.switch_to.lock().unwrap() = Some(next);
    q.host.app.send(GuiAction::SwitchHub {
        hub: "other-hub".into(),
    });
    assert!(q.host.app.local_notice.is_none());
    assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
    assert!(q.host.wake());
    assert!(!q.host.pane_resize.has_pending());
    assert!(matches!(
        q.receiver.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
}

#[test]
fn resize_pending_does_not_retry_a_disconnected_queue() {
    let mut q = QueueFixture::new();
    q.fill();
    q.release(2.0);
    drop(q.receiver);
    q.host.event(key_release());
    assert!(!q.host.pane_resize.has_pending());
    assert_eq!(
        q.host.app.local_notice.as_deref(),
        Some("Desktop action queue unavailable")
    );
}
