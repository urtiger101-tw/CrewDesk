use super::*;

#[test]
fn host_work_clamped_scrollbar_input_does_not_request_a_frame() {
    let (mut host, sent) = host();
    host.paint(1800.0, 1200.0);
    let track = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneScrollbar(1))
        .unwrap()
        .rect;
    let x = track[0] + track[2] / 2.0;
    let bottom = (x, track[1] + track[3] - 2.0);
    host.pointer_button(true, bottom, 0);
    assert!(matches!(host.press, Some(Press::Scrollbar { .. })));
    assert!(host.pointer_moved((x, -100.0)));
    let max = host.app.history_offset(1);
    assert_eq!(max, 100);
    sent.lock().unwrap().clear();
    let motions = (0..128)
        .filter(|&i| host.pointer_moved((x, -101.0 - i as f32)))
        .count();
    let over_track = (x, track[1] + 1.0);
    assert!(
        host.pointer_moved(over_track),
        "entering the track changes hover"
    );
    assert_eq!(host.app.history_offset(1), max);
    host.pointer_button(false, over_track, 0);
    let wheels = (0..128).filter(|_| host.scroll(bottom, 32.0)).count();
    assert!(sent.lock().unwrap().is_empty(), "offset did not change");
    assert_eq!(host.app.history_offset(1), max);

    assert!(
        host.scroll(bottom, -32.0),
        "a changed offset needs painting"
    );
    assert_eq!(host.app.history_offset(1), max - 3);
    eprintln!("128 events per input: clamped drag redrew {motions}, clamped wheel redrew {wheels}");
    assert_eq!((motions, wheels), (0, 0));
}

#[test]
fn scrollbar_drag_pages_and_wheel_never_send_terminal_mouse_input() {
    let (mut host, sent) = host();
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    let pane = frame.panes.iter_mut().find(|p| p.pane_id == 1).unwrap();
    pane.history.available_rows = 1000;
    pane.modes.mouse_protocol = crate::desktop_protocol::MouseProtocol::ButtonMotion;
    let rows = pane.rows;
    host.paint(1800.0, 1200.0);
    let track = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneScrollbar(1))
        .unwrap()
        .rect;
    sent.lock().unwrap().clear();
    let x = track[0] + track[2] / 2.0;
    let bottom = (x, track[1] + track[3] - 2.0);
    host.pointer_button(true, bottom, 0);
    assert!(matches!(host.press, Some(Press::Scrollbar { .. })));
    host.pointer_moved((x, track[1] - 100.0));
    assert_eq!(host.app.history_offset(1), 1000);
    host.pointer_button(false, (x, track[1] - 100.0), 0);
    assert!(host.press.is_none());
    host.paint(1800.0, 1200.0);
    host.pointer_button(true, bottom, 0);
    host.pointer_button(false, bottom, 0);
    assert_eq!(host.app.history_offset(1), 1000 - u32::from(rows));
    host.scroll(bottom, -32.0);
    assert_eq!(host.app.history_offset(1), 997 - u32::from(rows));
    host.app.scroll_to(1, 0);
    assert_eq!(host.app.history_offset(1), 0);
    let sent = sent.lock().unwrap();
    assert!(
        sent.iter()
            .any(|a| matches!(a, GuiAction::History { offset: 1000, .. }))
    );
    assert!(
        sent.iter()
            .any(|a| matches!(a, GuiAction::History { offset: 0, .. }))
    );
    assert!(
        !sent
            .iter()
            .any(|a| matches!(a, GuiAction::Pointer { .. } | GuiAction::SwapPanes { .. }))
    );
}

#[test]
fn scrollbar_wins_over_snapped_divider_resize_band() {
    let (mut host, sent, _) = resize_host(true);
    let track = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneScrollbar(1))
        .unwrap()
        .rect;
    let point = (track[0] + track[2] - 0.5, track[1] + track[3] - 1.0);
    host.pointer_button(true, point, 0);
    assert!(matches!(host.press, Some(Press::Scrollbar { .. })));
    host.pointer_moved((point.0, track[1] - 20.0));
    host.pointer_button(false, (point.0, track[1] - 20.0), 0);
    assert!(
        !sent
            .lock()
            .unwrap()
            .iter()
            .any(|a| matches!(a, GuiAction::ResizePane { .. }))
    );
}

#[test]
fn scrollbar_is_inert_on_alternate_screen_and_cancels_on_focus_loss() {
    let (mut host, sent) = host();
    host.paint(1800.0, 1200.0);
    let track = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneScrollbar(1))
        .unwrap()
        .rect;
    let point = (track[0] + 3.0, track[1] + track[3] - 1.0);
    host.pointer_button(true, point, 0);
    assert!(matches!(host.press, Some(Press::Scrollbar { .. })));
    host.cancel_drag();
    sent.lock().unwrap().clear();
    host.pointer_moved((point.0, track[1]));
    host.pointer_button(false, (point.0, track[1]), 0);
    assert!(sent.lock().unwrap().is_empty());
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    frame
        .panes
        .iter_mut()
        .find(|p| p.pane_id == 1)
        .unwrap()
        .modes
        .alternate_screen = true;
    host.paint(1800.0, 1200.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_moved((point.0, track[1]));
    host.pointer_button(false, (point.0, track[1]), 0);
    host.scroll(point, 32.0);
    assert!(sent.lock().unwrap().is_empty());
}
