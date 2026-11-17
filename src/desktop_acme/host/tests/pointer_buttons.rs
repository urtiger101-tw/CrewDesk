use super::*;
use crate::desktop_protocol::{MouseProtocol, PointerButton, PointerKind};

#[test]
fn second_button_press_releases_the_first_pane_button() {
    let (mut host, sent) = host();
    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
    let pane = frame.panes.iter_mut().find(|p| p.pane_id == 1).unwrap();
    pane.modes.mouse_protocol = MouseProtocol::ButtonMotion;
    host.paint(1800.0, 1200.0);
    let body = host
        .hits
        .iter()
        .find(|h| h.action == UiAction::PaneBody(1))
        .expect("painted pane body")
        .rect;
    let point = (body[0] + body[2] / 2.0, body[1] + body[3] / 2.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_button(true, point, 2);
    let events: Vec<(PointerButton, PointerKind)> = sent
        .lock()
        .unwrap()
        .iter()
        .filter_map(|a| match a {
            GuiAction::Pointer { button, kind, .. } => Some((*button, *kind)),
            _ => None,
        })
        .collect();
    assert_eq!(
        events,
        [
            (PointerButton::Left, PointerKind::Press),
            (PointerButton::Left, PointerKind::Release),
            (PointerButton::Middle, PointerKind::Press),
        ]
    );
}

#[test]
fn small_wheel_deltas_accumulate_into_lines() {
    let (mut host, _sent) = host();
    // One notch (32 px) is three lines; four 8 px events add up to one notch.
    assert_eq!(host.wheel_lines(32.0), 3);
    assert_eq!(host.wheel_lines(-32.0), -3);
    let total: i32 = (0..4).map(|_| host.wheel_lines(8.0)).sum();
    assert_eq!(total, 3);
    // Below one line nothing moves yet, but the remainder is kept.
    assert_eq!(host.wheel_lines(6.0), 0);
    assert_eq!(host.wheel_lines(6.0), 1);
}

#[test]
fn wheel_direction_change_drops_the_carry() {
    let (mut host, _sent) = host();
    assert_eq!(host.wheel_lines(8.0), 0); // 0.75 line carried
    assert_eq!(host.wheel_lines(-8.0), 0); // the carry is dropped, not cancelled to -0
    assert_eq!(host.wheel_lines(-8.0), -1); // 0.75 + 0.75 -> one line down
}

#[test]
fn non_finite_wheel_delta_is_ignored() {
    let (mut host, _sent) = host();
    assert_eq!(host.wheel_lines(f32::NAN), 0);
    assert_eq!(host.wheel_lines(f32::INFINITY), 0);
    assert_eq!(host.wheel_lines(f32::NEG_INFINITY), 0);
    assert_eq!(host.wheel_lines(32.0), 3);
}
