use super::*;
use crate::desktop_protocol::HistoryInfo;
use std::sync::{Arc, Mutex};

struct Fake {
    sent: Arc<Mutex<Vec<GuiAction>>>,
    next: Option<GuiState>,
}

impl DesktopBackend for Fake {
    fn poll(&mut self) -> Option<GuiState> {
        self.next.take()
    }
    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        self.sent.lock().unwrap().push(action);
        Ok(())
    }
}

pub(crate) fn sample_state() -> GuiState {
    let frame = super::super::snapshot::sample_frame();
    GuiState {
        frame: Some(Arc::new(frame)),
        ..Default::default()
    }
}

fn app() -> (App, Arc<Mutex<Vec<GuiAction>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let mut app = App::new(
        Box::new(Fake {
            sent: sent.clone(),
            next: Some(sample_state()),
        }),
        false,
    );
    assert!(app.poll());
    (app, sent)
}

#[test]
fn keys_text_and_paste_target_the_active_pane() {
    let (mut app, sent) = app();
    assert!(app.key(KeyInput::Text("\n"), false, false, false, false));
    assert!(
        !app.key(KeyInput::Text("a"), false, false, false, false),
        "plain text belongs to the IME field"
    );
    app.text("注音");
    app.text("line1\nline2");
    let sent = sent.lock().unwrap();
    assert!(matches!(&sent[0], GuiAction::Key { target, .. } if target.pane_id == 1));
    assert!(matches!(&sent[1], GuiAction::TextCommit { text, .. } if text == "注音"));
    assert!(matches!(&sent[2], GuiAction::Paste { .. }));
}

#[test]
fn scrollbar_preserves_history_across_hidden_and_alternate_panes() {
    let (mut app, sent) = app();
    app.scroll_to(1, 5);
    let original = app.state.clone();
    let mut hidden = original.clone();
    Arc::make_mut(hidden.frame.as_mut().unwrap())
        .panes
        .retain(|p| p.pane_id != 1);
    let mut alternate = original.clone();
    let pane = Arc::make_mut(alternate.frame.as_mut().unwrap())
        .panes
        .iter_mut()
        .find(|p| p.pane_id == 1)
        .unwrap();
    pane.modes.alternate_screen = true;
    pane.history.available_rows = 0;
    for state in [hidden, original.clone(), alternate, original] {
        app.backend = Box::new(Fake {
            sent: sent.clone(),
            next: Some(state),
        });
        assert!(app.poll());
        assert_eq!(app.history.get(&1), Some(&5));
    }
    assert_eq!(app.history_offset(1), 5);
    app.scroll_to(1, 0);
    assert!(matches!(
        sent.lock().unwrap().last(),
        Some(GuiAction::History { offset: 0, .. })
    ));
}

#[test]
fn scrollbar_returns_to_live_on_input_and_clamps_absolute_requests() {
    let (mut app, sent) = app();
    app.scroll_to(1, u32::MAX);
    let max = app.pane(1).unwrap().1.history.available_rows;
    assert_eq!(app.history_offset(1), max);
    app.text("x");
    assert_eq!(app.history_offset(1), 0);
    app.scroll(1, 3);
    assert!(matches!(
        sent.lock().unwrap().last(),
        Some(GuiAction::History { offset: 3, .. })
    ));
}

/// Feed one state to the app as the next backend frame.
fn feed(app: &mut App, sent: &Arc<Mutex<Vec<GuiAction>>>, state: GuiState) {
    app.backend = Box::new(Fake {
        sent: sent.clone(),
        next: Some(state),
    });
    assert!(app.poll());
}

/// The current state with pane 1 in `grid_epoch` holding `available_rows` of history.
/// The history epoch advances with every frame, as it does with every hub output.
fn with_history(app: &App, grid_epoch: u64, available_rows: u32) -> GuiState {
    let mut state = app.state.clone();
    let pane = Arc::make_mut(state.frame.as_mut().unwrap())
        .panes
        .iter_mut()
        .find(|p| p.pane_id == 1)
        .unwrap();
    pane.grid_epoch = grid_epoch;
    pane.history = HistoryInfo {
        epoch: pane.history.epoch + 1,
        available_rows,
    };
    state
}

fn grow(app: &mut App, sent: &Arc<Mutex<Vec<GuiAction>>>, grid_epoch: u64, rows: u32) {
    let state = with_history(app, grid_epoch, rows);
    feed(app, sent, state);
}

fn history_sends(sent: &Arc<Mutex<Vec<GuiAction>>>) -> Vec<u32> {
    sent.lock()
        .unwrap()
        .iter()
        .filter_map(|a| match a {
            GuiAction::History { target, offset } if target.pane_id == 1 => Some(*offset),
            _ => None,
        })
        .collect()
}

#[test]
fn scrolled_back_view_stays_on_its_content_as_history_grows() {
    let (mut app, sent) = app();
    let grid = app.pane(1).unwrap().1.grid_epoch;
    let base = app.pane(1).unwrap().1.history.available_rows;
    // The first frame sets the baseline; the user then scrolls back.
    grow(&mut app, &sent, grid, base);
    app.scroll_to(1, 10);
    assert_eq!(history_sends(&sent), vec![10]);

    // Five new history rows: the offset follows them, and nothing is sent, because
    // the hub's pin already moved its own offset in this same frame.
    let grown = with_history(&app, grid, base + 5);
    feed(&mut app, &sent, grown.clone());
    assert_eq!(app.history_offset(1), 15);
    assert_eq!(history_sends(&sent), vec![10]);

    // The same row count again changes nothing.
    feed(&mut app, &sent, grown);
    assert_eq!(app.history_offset(1), 15);
    assert_eq!(history_sends(&sent), vec![10]);

    // Growth past the end of history is capped at the available rows.
    app.scroll_to(1, base + 5);
    let full = base + 5;
    grow(&mut app, &sent, grid, full + 3);
    assert_eq!(app.history_offset(1), full + 3);

    // A new grid epoch (reset, resize, alternate switch) is no growth: only the cap.
    let sends = history_sends(&sent);
    grow(&mut app, &sent, grid + 1, full + 50);
    assert_eq!(app.history_offset(1), full + 3);
    grow(&mut app, &sent, grid + 2, 4);
    assert_eq!(app.history_offset(1), 4);
    assert_eq!(history_sends(&sent), sends);
}

#[test]
fn live_view_stays_live_as_history_grows() {
    let (mut app, sent) = app();
    let grid = app.pane(1).unwrap().1.grid_epoch;
    let base = app.pane(1).unwrap().1.history.available_rows;
    grow(&mut app, &sent, grid, base + 5);
    assert_eq!(app.history_offset(1), 0);
    // Back to live after scrolling: still live when more rows arrive.
    app.scroll_to(1, 10);
    app.scroll_to(1, 0);
    grow(&mut app, &sent, grid, base + 9);
    assert_eq!(app.history_offset(1), 0);
    assert_eq!(history_sends(&sent), vec![10, 0]);
}

#[test]
fn resize_is_sent_once_per_size_and_history_is_clamped() {
    let (mut app, sent) = app();
    app.viewport(100, 30);
    app.viewport(100, 30);
    app.scroll(1, 3);
    app.scroll(1, -10);
    let sent = sent.lock().unwrap();
    assert_eq!(
        sent.iter()
            .filter(|a| matches!(a, GuiAction::Resize { .. }))
            .count(),
        1
    );
    assert!(
        sent.iter()
            .any(|a| matches!(a, GuiAction::History { offset: 3, .. }))
    );
    assert!(
        sent.iter()
            .any(|a| matches!(a, GuiAction::History { offset: 0, .. }))
    );
}

/// A control character committed as text is a key identity, not bytes to paste.
#[test]
fn committed_control_characters_are_keys() {
    let (mut app, sent) = app();
    app.text("	");
    app.text("注");
    let sent = sent.lock().unwrap();
    assert!(
        matches!(&sent[0], GuiAction::Key { key, .. } if *key == crate::desktop_protocol::TerminalKey::Tab),
        "Tab must be forwarded as a key"
    );
    assert!(
        matches!(&sent[1], GuiAction::TextCommit { text, .. } if text == "注"),
        "composed text must still commit as text"
    );
}

#[test]
fn named_keys_reach_the_active_pane() {
    let (mut app, sent) = app();
    let up = KeyInput::Named(crate::desktop_protocol::TerminalKey::Up);
    assert!(app.key(up, false, false, false, false));
    let sent = sent.lock().unwrap();
    assert!(
        matches!(&sent[0], GuiAction::Key { key, .. } if *key == crate::desktop_protocol::TerminalKey::Up)
    );
}

#[test]
fn pointer_is_dropped_without_mouse_protocol() {
    let (mut app, sent) = app();
    app.pointer(1, 2, 3, "middle", "press", false, 1);
    assert!(sent.lock().unwrap().is_empty());
}

fn set_mouse(app: &mut App, protocol: MouseProtocol) {
    let frame = Arc::make_mut(app.state.frame.as_mut().unwrap());
    frame.panes[0].modes.mouse_protocol = protocol;
}

fn pointer_kinds(sent: &Mutex<Vec<GuiAction>>) -> Vec<(PointerKind, PointerButton, u16, u16)> {
    sent.lock()
        .unwrap()
        .iter()
        .filter_map(|a| match a {
            GuiAction::Pointer {
                kind,
                button,
                row,
                col,
                ..
            } => Some((*kind, *button, *row, *col)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_drag_in_a_motion_app_reports_each_new_cell_then_release() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    app.pointer(1, 0, 0, "left", "press", false, 1);
    app.pointer_move(1, 0, 0); // same cell: nothing
    app.pointer_move(1, 0, 2);
    app.pointer_move(1, 0, 2); // still the same cell
    app.pointer_move(1, 1, 3);
    app.pointer(1, 1, 3, "left", "release", false, 1);
    app.pointer_move(1, 1, 4); // after release: no drag report
    use PointerButton::Left;
    assert_eq!(
        pointer_kinds(&sent),
        vec![
            (PointerKind::Press, Left, 0, 0),
            (PointerKind::Move, Left, 0, 2),
            (PointerKind::Move, Left, 1, 3),
            (PointerKind::Release, Left, 1, 3),
        ]
    );
    assert!(app.selection.is_none(), "the app owns the selection");
}

#[test]
fn the_press_owns_the_gesture_through_shift_and_mode_changes() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    app.pointer(1, 0, 0, "left", "press", false, 1);
    // Shift pressed and the app dropped mouse reporting before the release:
    // the release still belongs to the app, and no local selection starts.
    set_mouse(&mut app, MouseProtocol::None);
    app.pointer(1, 0, 0, "left", "release", true, 1);
    assert!(matches!(
        pointer_kinds(&sent).last(),
        Some((PointerKind::Release, PointerButton::Left, 0, 0))
    ));
    assert!(app.selection.is_none());
    // The next drag is local and selects normally.
    sent.lock().unwrap().clear();
    assert!(app.pointer(1, 0, 0, "left", "press", false, 1));
    assert!(app.pointer_move(1, 0, 3));
    assert!(app.pointer(1, 0, 3, "left", "release", false, 1));
    assert!(app.selection.is_some());
    assert!(sent.lock().unwrap().is_empty());
}

fn app_copy(app: &mut App, seq: u64, pane_id: u64, text: &str) {
    app.state.app_clipboard = Some(Arc::new(crate::desktop_model::AppClipboard {
        seq,
        pane_id,
        text: text.into(),
    }));
    app.take_app_clipboard();
}

#[test]
fn an_app_copy_reaches_the_clipboard_only_when_focused_and_on_screen() {
    let (mut app, _) = app();
    app_copy(&mut app, 1, 1, "visible");
    assert_eq!(app.copy_request.take().as_deref(), Some("visible"));
    // The same copy is handled once.
    app.take_app_clipboard();
    assert_eq!(app.copy_request, None);
    // A pane that is not on screen cannot write.
    app_copy(&mut app, 2, 999, "hidden pane");
    assert_eq!(app.copy_request, None);
    // An unfocused window cannot write, and the copy is dropped, not deferred.
    app.window_focused = false;
    app_copy(&mut app, 3, 1, "window in background");
    assert_eq!(app.copy_request, None);
    app.window_focused = true;
    app.take_app_clipboard();
    assert_eq!(app.copy_request, None);
}

#[test]
fn clipboard_sequence_is_scoped_to_hub_and_daemon_epoch() {
    let (mut app, sent) = app();
    app_copy(&mut app, 1, 1, "old hub");
    assert_eq!(app.copy_request.take().as_deref(), Some("old hub"));
    let old = app.state.clone();
    let mut disconnected = app.state.clone();
    disconnected.frame = None;
    app.backend = Box::new(Fake {
        sent: sent.clone(),
        next: Some(disconnected),
    });
    assert!(app.poll());
    let mut restarted = sample_state();
    Arc::make_mut(restarted.frame.as_mut().unwrap()).daemon_epoch = "new daemon".into();
    restarted.app_clipboard = Some(Arc::new(crate::desktop_model::AppClipboard {
        seq: 1,
        pane_id: 1,
        text: "new hub".into(),
    }));
    app.selection = Some(Selection::start(1, (0, 0)));
    app.backend = Box::new(Fake {
        sent: sent.clone(),
        next: Some(restarted.clone()),
    });
    assert!(app.poll());
    assert!(
        app.selection.is_none(),
        "old pane selection must not apply to a new daemon"
    );
    assert_eq!(app.copy_request.take().as_deref(), Some("new hub"));
    app.backend = Box::new(Fake {
        sent: sent.clone(),
        next: Some(restarted),
    });
    assert!(app.poll());
    assert!(
        app.copy_request.is_none(),
        "a repeated state must not copy twice"
    );
    app.backend = Box::new(Fake {
        sent,
        next: Some(old),
    });
    assert!(app.poll());
    assert!(
        app.copy_request.is_none(),
        "returning to a prior hub must not replay its copy"
    );
}

#[test]
fn a_local_drag_finishes_locally_after_shift_is_released() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    assert!(app.pointer(1, 0, 0, "left", "press", true, 1));
    assert!(app.pointer_move(1, 0, 2));
    // Shift released before the button: the release still ends the local selection.
    assert!(app.pointer(1, 0, 4, "left", "release", false, 1));
    let sel = app.selection.as_ref().expect("local selection kept");
    assert!(!sel.dragging);
    assert_eq!(sel.head, (0, 4));
    assert!(
        sent.lock().unwrap().is_empty(),
        "the app never saw this gesture"
    );
}

#[test]
fn a_local_drag_stays_local_when_the_app_turns_on_mouse_mode() {
    let (mut app, sent) = app();
    assert!(app.pointer(1, 0, 0, "left", "press", false, 1));
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    assert!(app.pointer_move(1, 0, 3));
    assert!(app.pointer(1, 0, 3, "left", "release", false, 1));
    let sel = app.selection.as_ref().expect("local selection kept");
    assert!(!sel.dragging);
    assert_eq!(sel.head, (0, 3));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn a_lost_app_release_does_not_hijack_the_next_local_drag() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    app.pointer(1, 0, 0, "left", "press", false, 1); // release never arrives
    sent.lock().unwrap().clear();
    assert!(app.pointer(1, 0, 0, "left", "press", true, 1));
    assert!(app.pointer_move(1, 0, 3));
    assert!(app.selection.is_some());
    assert!(
        sent.lock().unwrap().is_empty(),
        "no app motion for a local drag"
    );
}

#[test]
fn hover_after_a_drag_reports_a_return_to_the_old_cell() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::AnyMotion);
    app.pointer_hover(1, 0, 1);
    app.pointer(1, 0, 1, "left", "press", false, 1);
    app.pointer_move(1, 0, 4);
    app.pointer(1, 0, 4, "left", "release", false, 1);
    sent.lock().unwrap().clear();
    app.pointer_hover(1, 0, 1);
    assert_eq!(
        pointer_kinds(&sent),
        vec![(PointerKind::Move, PointerButton::None, 0, 1)]
    );
}

#[test]
fn a_release_on_an_unreported_cell_is_preceded_by_a_motion_report() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    app.pointer(1, 0, 0, "left", "press", false, 1);
    app.pointer_move(1, 0, 2);
    app.pointer(1, 0, 5, "left", "release", false, 1);
    use PointerButton::Left;
    assert_eq!(
        pointer_kinds(&sent),
        vec![
            (PointerKind::Press, Left, 0, 0),
            (PointerKind::Move, Left, 0, 2),
            (PointerKind::Move, Left, 0, 5),
            (PointerKind::Release, Left, 0, 5),
        ]
    );
}

#[test]
fn press_only_apps_get_no_motion_and_shift_drag_still_selects_locally() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::PressRelease);
    app.pointer(1, 0, 0, "left", "press", false, 1);
    app.pointer_move(1, 0, 3);
    app.pointer(1, 0, 3, "left", "release", false, 1);
    assert!(
        pointer_kinds(&sent)
            .iter()
            .all(|(kind, ..)| *kind != PointerKind::Move)
    );
    sent.lock().unwrap().clear();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    assert!(app.pointer(1, 0, 0, "left", "press", true, 1));
    assert!(app.pointer_move(1, 0, 3));
    assert!(app.pointer(1, 0, 3, "left", "release", true, 1));
    assert!(app.selection.is_some());
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn hover_reaches_only_any_motion_apps_once_per_cell() {
    let (mut app, sent) = app();
    set_mouse(&mut app, MouseProtocol::ButtonMotion);
    app.pointer_hover(1, 0, 1);
    assert!(sent.lock().unwrap().is_empty());
    set_mouse(&mut app, MouseProtocol::AnyMotion);
    app.pointer_hover(1, 0, 1);
    app.pointer_hover(1, 0, 1);
    app.pointer_hover(1, 0, 2);
    assert_eq!(
        pointer_kinds(&sent),
        vec![
            (PointerKind::Move, PointerButton::None, 0, 1),
            (PointerKind::Move, PointerButton::None, 0, 2),
        ]
    );
}

fn frame_pane(app: &App) -> PaneGrid {
    app.state.frame.as_ref().unwrap().panes[0].clone()
}

#[test]
fn drag_selects_and_ctrl_c_copies_then_interrupts() {
    let (mut app, sent) = app();
    assert!(app.pointer(1, 0, 0, "left", "press", false, 1));
    assert!(app.pointer_move(1, 0, 3));
    assert!(app.pointer(1, 0, 3, "left", "release", false, 1));
    let expected = app.selection.unwrap().text(&frame_pane(&app));
    assert!(!expected.is_empty());
    assert!(app.key(KeyInput::Text("c"), true, false, false, false));
    assert_eq!(app.copy_request.take(), Some(expected));
    assert!(app.selection.is_none());
    assert!(
        sent.lock().unwrap().is_empty(),
        "a copy must not reach the PTY"
    );
    // Without a selection Ctrl+C is the terminal interrupt again.
    assert!(app.key(KeyInput::Text("c"), true, false, false, false));
    assert!(matches!(&sent.lock().unwrap()[0], GuiAction::Key { .. }));
}

#[test]
fn a_shell_image_on_the_clipboard_is_read_off_thread() {
    let (mut app, _) = app();
    Arc::make_mut(app.state.frame.as_mut().unwrap()).pane_metadata[0].agent = None;
    app.clipboard_probe = || ClipboardKind::Image;
    assert!(app.key(KeyInput::Text("v"), true, false, false, false));
    assert!(matches!(
        app.paste_request,
        Some(PasteRequest::Agent(_, ClipboardKind::Image))
    ));
    app.paste_agent_ready(app.active().unwrap(), ClipboardKind::Image, Ok(None));
    assert!(matches!(app.paste_request, Some(PasteRequest::Paths(ref t, _)) if t.pane_id == 1));
    app.paths_ready(app.active().unwrap(), Ok(None));
    assert_eq!(
        app.paste_request,
        Some(PasteRequest::Text(app.active().unwrap())),
        "no image: fall back to text"
    );
}

#[test]
fn image_paste_uses_verified_agent_key_without_bracketed_text() {
    for (agent, control, alt, sequence) in [
        ("claude", false, true, b"\x1bv".as_slice()),
        ("codex", true, false, b"\x16".as_slice()),
        ("agy", true, false, b"\x16".as_slice()),
        ("opencode", true, false, b"\x16".as_slice()),
        ("qwen", false, true, b"\x1bv".as_slice()),
        ("copilot", true, false, b"\x16".as_slice()),
    ] {
        let (mut app, sent) = app();
        let frame = std::sync::Arc::make_mut(app.state.frame.as_mut().unwrap());
        frame.pane_metadata[0].agent = Some(format!("display alias for {agent}"));
        app.clipboard_probe = || ClipboardKind::Image;
        let target = app.active().unwrap();
        app.request_paste(target.clone());
        assert!(matches!(
            app.paste_request,
            Some(PasteRequest::Agent(_, ClipboardKind::Image))
        ));
        assert!(
            sent.lock().unwrap().is_empty(),
            "wait for canonical identity"
        );
        Arc::make_mut(app.state.frame.as_mut().unwrap()).active_pane = Some(2);
        app.paste_agent_ready(target.clone(), ClipboardKind::Image, Ok(Some(agent.into())));
        assert!(
            app.paste_request.is_none(),
            "native route must not read/save paths"
        );
        let actions = sent.lock().unwrap();
        let [
            GuiAction::Key {
                target: actual,
                key,
                modifiers,
                repeat,
            },
        ] = actions.as_slice()
        else {
            panic!("expected exactly one native key for {agent}: {actions:?}");
        };
        assert_eq!(actual, &target);
        assert_eq!(*key, crate::desktop_protocol::TerminalKey::Character('v'));
        assert_eq!(modifiers.control, control);
        assert_eq!(modifiers.alt, alt);
        assert!(!modifiers.shift && !repeat);
        assert_eq!(
            crate::desktop_protocol::key_bytes(*key, *modifiers, false).unwrap(),
            sequence
        );
        assert!(app.local_notice.as_deref().unwrap().contains(if alt {
            "Alt+V"
        } else {
            "Ctrl+V"
        }));
    }
}

#[test]
fn a_click_without_drag_selects_nothing() {
    let (mut app, _) = app();
    app.pointer(1, 1, 1, "left", "press", false, 1);
    app.pointer(1, 1, 1, "left", "release", false, 1);
    assert!(app.selection.is_none());
    assert!(
        app.key(KeyInput::Text("C"), true, false, true, false),
        "Ctrl+Shift+C is always handled"
    );
    assert!(app.copy_request.is_none());
}

#[test]
fn double_and_triple_click_select_word_and_line() {
    let (mut app, _) = app();
    app.pointer(1, 0, 1, "left", "press", false, 3);
    app.pointer(1, 0, 1, "left", "release", false, 3);
    let line = app.selection.unwrap().text(&frame_pane(&app));
    assert!(!line.is_empty(), "triple click selects the row");
    app.pointer(1, 0, 1, "left", "press", false, 2);
    let word = app.selection.unwrap().text(&frame_pane(&app));
    assert!(!word.contains(' ') && line.contains(word.as_str()));
}

#[test]
fn clipboard_text_and_path_fallback_keep_the_requested_pane() {
    let (mut app, _) = app();
    app.clipboard_probe = || ClipboardKind::Text;
    let target = app.pane(2).unwrap().0;
    assert_eq!(app.active().unwrap().pane_id, 1);
    app.request_paste(target.clone());
    assert_eq!(
        app.paste_request.take(),
        Some(PasteRequest::Text(target.clone()))
    );
    app.paths_ready(target.clone(), Ok(None));
    assert_eq!(app.paste_request.take(), Some(PasteRequest::Text(target)));
}

#[test]
fn pasted_text_is_sent_as_a_bracketed_paste() {
    let (mut app, sent) = app();
    app.clipboard_probe = || ClipboardKind::Text;
    assert!(app.key(KeyInput::Text("v"), true, false, false, false));
    assert_eq!(
        app.paste_request.take(),
        Some(PasteRequest::Text(app.active().unwrap()))
    );
    app.text("ab");
    assert!(matches!(&sent.lock().unwrap()[0], GuiAction::Paste { text, .. } if text == "ab"));
    // The arm lasts for one commit only.
    app.text("x");
    assert!(
        sent.lock()
            .unwrap()
            .iter()
            .any(|a| matches!(a, GuiAction::TextCommit { text, .. } if text == "x"))
    );
}

#[test]
fn copied_files_are_quoted_and_pasted_into_the_requested_pane() {
    let (mut app, sent) = app();
    let target = app.active().unwrap();
    app.paths_ready(
        target.clone(),
        Ok(Some(vec![
            PathBuf::from(r"C:\copied files\one.png"),
            PathBuf::from(r"\\?\UNC\server\share\two.png"),
        ])),
    );
    assert!(matches!(&sent.lock().unwrap()[0],
        GuiAction::Paste { target: actual, text } if actual == &target
            && text == "\"C:/copied files/one.png\" \"//server/share/two.png\" "));
}

#[test]
fn dollar_and_backtick_in_file_paths_are_powershell_literals() {
    let (mut app, sent) = app();
    app.paths_ready(
        app.active().unwrap(),
        Ok(Some(vec![PathBuf::from(
            r"C:\copied files\$price`one's.png",
        )])),
    );
    assert!(matches!(&sent.lock().unwrap()[0],
        GuiAction::Paste { text, .. } if text == "'C:/copied files/$price`one''s.png' "));
}

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// PowerShell treats typographic quotes as delimiters too. The displayed
    /// file paths must remain literal through the chosen quoting form (fd2afb0).
    #[test]
    fn prop_desktop_path_quoting_keeps_typographic_quotes_literal(
        name in "[a-z]{1,12}",
        double in prop::sample::select(vec!['“', '”', '„']),
        single in prop::sample::select(vec!['\'', '‘', '’', '‚', '‛']),
    ) {
        let path = format!(r"C:\fixtures\{name}{double}{single}.txt");
        let expected = format!(r"'C:\fixtures\{name}{double}{single}{single}.txt'");
        prop_assert_eq!(quote_path(&path), expected);
    }
}

#[test]
fn pasted_paths_with_smart_quotes_cannot_leave_their_quotes() {
    // Follows PowerShell's tokenizer rules; not run against a live shell.
    assert_eq!(quote_path("C:/a b/c.png"), "\"C:/a b/c.png\"");
    assert_eq!(
        quote_path("C:/x\u{201D};calc;\u{201C}.png"),
        "'C:/x\u{201D};calc;\u{201C}.png'"
    );
    assert_eq!(quote_path("C:/\u{201E}a"), "'C:/\u{201E}a'");
    assert_eq!(
        quote_path("C:/$a'b\u{2018}c\u{2019}d\u{201A}e\u{201B}f"),
        "'C:/$a''b\u{2018}\u{2018}c\u{2019}\u{2019}d\u{201A}\u{201A}e\u{201B}\u{201B}f'"
    );
}

fn rename_state(id: u64, target: RenameTarget, reply: RenameReply) -> GuiState {
    GuiState {
        rename_outcome: Some(crate::desktop_model::RenameOutcome {
            attempt: crate::desktop_model::RenameAttempt {
                target,
                id,
                name: "n".into(),
            },
            reply,
        }),
        ..sample_state()
    }
}

fn deliver(app: &mut App, state: GuiState) {
    app.backend = Box::new(Fake {
        sent: Arc::new(Mutex::new(Vec::new())),
        next: Some(state),
    });
    assert!(app.poll());
}

fn first_tab(app: &App) -> u64 {
    app.state.frame.as_ref().unwrap().tabs[0].tab_id
}

#[test]
fn stale_rename_outcome_does_not_close_a_reopened_prompt() {
    let (mut app, _sent) = app();
    let tab = first_tab(&app);
    deliver(
        &mut app,
        rename_state(tab, RenameTarget::Window, RenameReply::Applied),
    );
    // The backend still holds the old outcome when the prompt is reopened.
    app.begin_rename(tab).unwrap();
    deliver(
        &mut app,
        rename_state(tab, RenameTarget::Window, RenameReply::Applied),
    );
    assert_eq!(app.rename_id, Some(tab));
}

#[test]
fn rename_outcome_for_a_workspace_does_not_settle_a_tab_prompt() {
    let (mut app, _sent) = app();
    let tab = first_tab(&app);
    app.begin_rename(tab).unwrap();
    app.submit_rename("new");
    deliver(
        &mut app,
        rename_state(tab, RenameTarget::Session, RenameReply::Applied),
    );
    assert_eq!(app.rename_id, Some(tab));
}

#[test]
fn rename_reply_after_submit_still_settles() {
    let (mut app, _sent) = app();
    let tab = first_tab(&app);
    app.begin_rename(tab).unwrap();
    app.submit_rename("new");
    deliver(
        &mut app,
        rename_state(tab, RenameTarget::Window, RenameReply::Applied),
    );
    assert_eq!(app.rename_id, None);
}

#[test]
fn a_workspace_rename_is_sent_and_settles_only_on_its_own_reply() {
    let (mut app, sent) = app();
    assert_eq!(app.begin_rename_workspace(2).as_deref(), Some("Luna"));
    app.submit_rename("Sol");
    assert!(matches!(&sent.lock().unwrap()[0],
        GuiAction::RenameWorkspace { workspace_id: 2, name } if name == "Sol"));
    // A tab that happens to have the same number does not answer for it.
    deliver(
        &mut app,
        rename_state(2, RenameTarget::Window, RenameReply::Applied),
    );
    assert_eq!(app.rename_id, Some(2));
    deliver(
        &mut app,
        rename_state(2, RenameTarget::Session, RenameReply::Applied),
    );
    assert_eq!(app.rename_id, None);
    assert_eq!(app.begin_rename_workspace(99), None);
}

#[test]
fn unreadable_clipboard_is_visible_and_does_not_arm_typed_text() {
    let (mut app, sent) = app();
    Arc::make_mut(app.state.frame.as_mut().unwrap()).pane_metadata[0].agent = None;
    app.zh = true;
    app.clipboard_probe = || ClipboardKind::Image;
    app.request_paste(app.active().unwrap());
    app.paste_agent_ready(app.active().unwrap(), ClipboardKind::Image, Ok(None));
    app.paths_ready(app.active().unwrap(), Ok(None));
    app.paste_finished(false);
    assert_eq!(
        app.local_notice.as_deref(),
        Some("剪貼簿沒有可貼上的文字、圖片或檔案")
    );
    app.text("x");
    assert!(matches!(&sent.lock().unwrap()[0],
        GuiAction::TextCommit { text, .. } if text == "x"));
}

#[test]
fn path_override_and_file_paste_keep_the_original_target_and_notice() {
    for kind in [ClipboardKind::Image, ClipboardKind::Files] {
        let (mut app, sent) = app();
        app.clipboard_probe = if kind == ClipboardKind::Image {
            || ClipboardKind::Image
        } else {
            || ClipboardKind::Files
        };
        app.paste_overrides
            .insert("codex".into(), PasteOverride::Path);
        let original = app.active().unwrap();
        app.request_paste(original.clone());
        app.paste_agent_ready(original.clone(), kind, Ok(Some("codex".into())));
        let Some(PasteRequest::Paths(target, notice)) = app.paste_request.take() else {
            panic!("path route expected");
        };
        assert!(notice.contains("Codex (path)"));
        Arc::make_mut(app.state.frame.as_mut().unwrap()).active_pane = Some(2);
        assert!(app.paths_ready(target, Ok(Some(vec![PathBuf::from("C:/one image.png")]))));
        assert!(
            matches!(&sent.lock().unwrap()[0], GuiAction::Paste {target, ..} if target == &original)
        );
    }
}

#[test]
fn text_keeps_bracketed_paste_even_with_a_native_override() {
    let (mut app, sent) = app();
    app.clipboard_probe = || ClipboardKind::Text;
    app.paste_overrides
        .insert("codex".into(), PasteOverride::Raw);
    app.request_paste(app.active().unwrap());
    assert_eq!(
        app.paste_request.take(),
        Some(PasteRequest::Text(app.active().unwrap()))
    );
    app.text("文字\ntext");
    assert!(
        matches!(&sent.lock().unwrap()[0], GuiAction::Paste {text, ..} if text == "文字\ntext")
    );
    assert!(app.local_notice.is_none());
}

#[test]
fn a_shell_display_label_cannot_select_a_native_profile() {
    let (mut app, sent) = app();
    Arc::make_mut(app.state.frame.as_mut().unwrap()).pane_metadata[0].agent = Some("claude".into());
    app.clipboard_probe = || ClipboardKind::Image;
    let target = app.active().unwrap();
    app.request_paste(target.clone());
    app.paste_agent_ready(target, ClipboardKind::Image, Ok(None));
    assert!(matches!(app.paste_request, Some(PasteRequest::Paths(_, _))));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn failed_identity_lookup_uses_paths_and_explains_the_fallback() {
    let (mut app, sent) = app();
    let target = app.active().unwrap();
    app.paste_agent_ready(
        target,
        ClipboardKind::Image,
        Err("API\n unavailable".into()),
    );
    let Some(PasteRequest::Paths(_, notice)) = app.paste_request else {
        panic!("path fallback")
    };
    assert!(notice.contains("path; agent: API unavailable"));
    assert!(!notice.contains('\n'));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn saved_image_path_has_a_portable_windows_prefix() {
    let (mut app, sent) = app();
    app.paths_ready(
        app.active().unwrap(),
        Ok(Some(vec![PathBuf::from(r"\\?\C:\shots\a shot.png")])),
    );
    assert!(matches!(&sent.lock().unwrap()[0],
        GuiAction::Paste { text, .. } if text == "\"C:/shots/a shot.png\" "));
}

#[test]
fn saved_image_pastes_a_quoted_path_and_right_click_pastes() {
    let (mut app, sent) = app();
    let target = app.active().unwrap();
    app.paths_ready(
        target.clone(),
        Ok(Some(vec![PathBuf::from(r"C:\x\shot.png")])),
    );
    assert!(matches!(&sent.lock().unwrap()[0],
        GuiAction::Paste { text, .. } if text == "\"C:/x/shot.png\" "));
    app.paths_ready(target, Err("denied\n  decoder error".into()));
    assert!(
        app.local_notice
            .as_deref()
            .is_some_and(|n| n.contains("denied decoder error") && !n.contains('\n'))
    );
    app.clipboard_probe = || ClipboardKind::Text;
    assert!(app.pointer(1, 0, 0, "right", "press", false, 1));
    assert!(
        app.paste_request.is_some(),
        "right click without selection pastes"
    );
}

#[test]
fn host_work_output_frames_do_not_recalculate_viewport() {
    let (mut app, sent) = app();
    app.cell_changed(8.0, 18.0);
    app.area_changed(1000.0, 600.0);
    let before = app.viewport_fits;
    let size = app.viewport;
    sent.lock().unwrap().clear();
    for revision in 2..=257 {
        let mut state = app.state.clone();
        let frame = Arc::make_mut(state.frame.as_mut().unwrap());
        frame.view_revision = revision;
        let pane = &mut frame.panes[0];
        pane.revision = revision;
        pane.row_data[0].cells[0].text = (revision % 10).to_string();
        feed(&mut app, &sent, state);
    }
    let last = app.state.frame.as_ref().unwrap();
    assert_eq!(last.view_revision, 257);
    assert_eq!(last.panes[0].row_data[0].cells[0].text, "7");
    assert_eq!(app.viewport, size);
    assert!(sent.lock().unwrap().is_empty());
    let fits = app.viewport_fits - before;
    eprintln!("256 output publications: {fits} viewport fits");
    assert_eq!(fits, 0);
}

#[test]
fn host_work_only_a_drawn_caret_requests_blink_frames() {
    let (mut app, sent) = app();
    app.wake_caret();
    assert!(app.caret_tick(), "a visible focused caret blinks");

    let mut hidden = app.state.clone();
    Arc::make_mut(hidden.frame.as_mut().unwrap()).panes[0]
        .cursor
        .visible = false;
    feed(&mut app, &sent, hidden);
    let hidden_ticks = (0..12).filter(|_| app.caret_tick()).count();

    let mut visible = app.state.clone();
    Arc::make_mut(visible.frame.as_mut().unwrap()).panes[0]
        .cursor
        .visible = true;
    feed(&mut app, &sent, visible);
    assert!(app.caret_tick(), "the visible cursor resumes blinking");
    app.scroll_to(1, 5);
    assert_eq!(app.history_offset(1), 5);
    let scrolled_ticks = (0..12).filter(|_| app.caret_tick()).count();
    assert_eq!(app.history_offset(1), 5);
    app.scroll_to(1, 0);
    assert!(app.caret_tick(), "returning to live output resumes blink");

    eprintln!("12 ticks per state: hidden redrew {hidden_ticks}, scrolled redrew {scrolled_ticks}");
    assert_eq!((hidden_ticks, scrolled_ticks), (0, 0));
}

#[test]
fn viewport_refits_for_moved_split_and_new_hub() {
    let (mut app, sent) = app();
    app.snap = false;
    app.cell_changed(8.0, 18.0);
    app.area_changed(1000.0, 600.0);
    let old = app.viewport.unwrap();

    let mut state = app.state.clone();
    let frame = Arc::make_mut(state.frame.as_mut().unwrap());
    frame.layouts[0].rows = frame.panes[0].rows;
    frame.layouts[1].rows = frame.panes[1].rows;
    frame.layouts[1].col = 0;
    frame.layouts[1].row = frame.layouts[0].rows;
    frame.viewport.rows = frame.layouts[0].rows + frame.layouts[1].rows;
    for pane in &mut frame.panes {
        let first_blank_row = u16::try_from(pane.row_data.len()).unwrap();
        for row in first_blank_row..pane.rows {
            pane.row_data.push(crate::desktop_protocol::GridRow {
                row,
                wrapped: false,
                cells: Vec::new(),
            });
        }
        for row in &mut pane.row_data {
            row.cells
                .resize_with(usize::from(pane.cols), Default::default);
        }
    }
    frame.validate(&Default::default()).unwrap();
    feed(&mut app, &sent, state);
    let moved = app.viewport.unwrap();
    assert_eq!(moved.0, old.0, "the same panel set can only shrink");
    assert!(moved.1 < old.1, "vertical stacking reserves another header");

    let state = GuiState {
        active_hub: "remote".into(),
        ..app.state.clone()
    };
    sent.lock().unwrap().clear();
    feed(&mut app, &sent, state);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::Resize { cols, rows }] if *cols > moved.0 && *rows == moved.1
    ));
}

#[test]
fn viewport_refits_window_changes_deferred_during_restart() {
    let (mut app, sent) = app();
    app.cell_changed(8.0, 18.0);
    app.area_changed(1000.0, 600.0);
    let old = app.viewport.unwrap();

    let restarting = GuiState {
        hub_restart: HubRestartStatus::Restarting,
        ..app.state.clone()
    };
    feed(&mut app, &sent, restarting);
    sent.lock().unwrap().clear();
    app.area_changed(1000.0, 480.0);
    assert!(sent.lock().unwrap().is_empty());

    let failed = GuiState {
        hub_restart: HubRestartStatus::Failed("did not stop".into()),
        ..app.state.clone()
    };
    feed(&mut app, &sent, failed);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::Resize { cols, rows }] if *cols == old.0 && *rows < old.1
    ));
}

#[test]
fn a_lost_connection_is_told_apart_from_a_first_one() {
    let (mut app, _sent) = app();
    let mut waiting = GuiState {
        connection: ConnectionState::Connecting,
        active_hub: "local".into(),
        ..GuiState::default()
    };
    waiting.frame = None;
    deliver(&mut app, waiting.clone());
    assert!(!app.connection_lost(), "not connected yet");
    let mut up = sample_state();
    up.connection = ConnectionState::Connected;
    up.active_hub = "local".into();
    deliver(&mut app, up.clone());
    assert!(!app.connection_lost());
    // A resync keeps the frame; a dropped connection starts over without one.
    let mut resync = up.clone();
    resync.connection = ConnectionState::Connecting;
    deliver(&mut app, resync);
    assert!(!app.connection_lost());
    deliver(&mut app, waiting.clone());
    assert!(app.connection_lost());
    let mut down = up.clone();
    down.connection = ConnectionState::Disconnected;
    deliver(&mut app, down);
    assert!(app.connection_lost());
    waiting.active_hub = "other".into();
    deliver(&mut app, waiting);
    assert!(!app.connection_lost(), "that hub never answered");
}

#[test]
fn an_error_stays_until_dismissed_or_replaced() {
    struct RefusesToggle;
    impl DesktopBackend for RefusesToggle {
        fn poll(&mut self) -> Option<GuiState> {
            None
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            match action {
                GuiAction::ToggleAutofocus => Err("toggle refused".into()),
                GuiAction::NewPane => Err("pane refused".into()),
                _ => Ok(()),
            }
        }
    }
    let mut app = App::new(Box::new(RefusesToggle), false);
    app.send(GuiAction::ToggleAutofocus);
    app.send(GuiAction::NewTab);
    app.inform("nothing to do".into());
    assert_eq!(app.local_notice.as_deref(), Some("toggle refused"));
    app.send(GuiAction::NewPane);
    assert_eq!(
        app.local_notice.as_deref(),
        Some("pane refused"),
        "replaced"
    );
    app.dismiss_notice("toggle refused");
    assert_eq!(
        app.local_notice.as_deref(),
        Some("pane refused"),
        "only what was read is cleared"
    );
    app.dismiss_notice("pane refused");
    assert_eq!(app.local_notice, None);
    // An informational message still goes away by itself.
    app.inform("nothing to do".into());
    assert_eq!(app.local_notice.as_deref(), Some("nothing to do"));
    app.send(GuiAction::NewTab);
    assert_eq!(app.local_notice, None);
}

#[test]
fn a_daemon_refusal_outlives_the_frame_that_clears_it() {
    let (mut app, _sent) = app();
    let mut state = sample_state();
    state.connection = ConnectionState::Connected;
    state.notice = Some("Desktop action rejected".into());
    deliver(&mut app, state.clone());
    state.notice = None;
    deliver(&mut app, state.clone());
    assert_eq!(app.local_notice.as_deref(), Some("Desktop action rejected"));
    // Losing the connection is a state, not an event: it is not kept after it ends.
    app.dismiss_notice("Desktop action rejected");
    state.connection = ConnectionState::Disconnected;
    state.notice = Some("Desktop connection lost".into());
    deliver(&mut app, state);
    assert_eq!(app.local_notice, None);
}

#[test]
fn scrollbar_redraws_when_a_send_error_first_becomes_visible() {
    struct RefusesHistory;
    impl DesktopBackend for RefusesHistory {
        fn poll(&mut self) -> Option<GuiState> {
            None
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            assert!(matches!(action, GuiAction::History { .. }));
            Err("history request could not be sent".into())
        }
    }

    let mut app = App::new(Box::new(RefusesHistory), false);
    app.state = sample_state();
    app.selection = Some(Selection::start(1, (0, 0)));
    assert!(app.scroll_to(1, 10));
    assert_eq!(
        app.local_notice.as_deref(),
        Some("history request could not be sent")
    );
    assert_eq!(app.history_offset(1), 0);
    assert!(app.selection.is_some());
    assert!(!app.scroll_to(1, 10));
}

#[test]
fn next_viewport_handles_area_change_and_monotonicity() {
    // Area changed -> candidate is requested
    assert_eq!(
        next_viewport(Some((80, 24)), (85, 26), true),
        Some((85, 26))
    );
    assert_eq!(
        next_viewport(Some((80, 24)), (75, 22), true),
        Some((75, 22))
    );
    assert_eq!(next_viewport(None, (80, 24), false), Some((80, 24)));

    // Same area, candidate smaller on some axis -> per-axis min
    assert_eq!(
        next_viewport(Some((87, 34)), (87, 32), false),
        Some((87, 32))
    );
    assert_eq!(
        next_viewport(Some((87, 34)), (83, 34), false),
        Some((83, 34))
    );
    assert_eq!(
        next_viewport(Some((87, 32)), (83, 34), false),
        Some((83, 32))
    );

    // Same area, candidate equal or larger -> None
    assert_eq!(next_viewport(Some((83, 32)), (83, 34), false), None);
    assert_eq!(next_viewport(Some((83, 32)), (87, 32), false), None);
    assert_eq!(next_viewport(Some((83, 32)), (87, 34), false), None);
    assert_eq!(next_viewport(Some((83, 32)), (83, 32), false), None);
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// A minimized rectangle and identical subsequent restore must not
    /// invalidate the PTY viewport (5e14dfe).
    #[test]
    fn prop_desktop_minimize_and_restore_preserve_the_viewport(
        width in 500u16..1700,
        height in 350u16..1050,
        states in prop::collection::vec(0u8..3, 1..12),
    ) {
        let (mut app, sent) = app();
        let area = (f32::from(width), f32::from(height));
        app.cell_changed(10.0, 18.0);
        app.area_changed(area.0, area.1);
        let viewport = app.viewport;
        prop_assert!(viewport.is_some());
        sent.lock().unwrap().clear();
        for state in states {
            let minimized = match state {
                0 => (0.0, 0.0),
                1 => (area.0, 0.0),
                _ => (0.0, area.1),
            };
            app.area_changed(minimized.0, minimized.1);
            prop_assert_eq!(app.viewport, viewport);
            prop_assert_eq!(app.area, Some(area));
            app.area_changed(area.0, area.1);
        }
        let resized = sent.lock().unwrap().iter().any(|action| matches!(action, GuiAction::Resize { .. }));
        prop_assert!(!resized);
    }
}

#[test]
fn minimizing_the_window_keeps_the_pane_size() {
    let (mut app, sent) = app();
    app.cell_changed(10.0, 18.0);
    app.area_changed(1000.0, 600.0);
    let normal = app.viewport;
    assert!(normal.is_some());
    let resizes = || {
        sent.lock()
            .unwrap()
            .iter()
            .filter(|a| matches!(a, GuiAction::Resize { .. }))
            .count()
    };
    let before = resizes();
    // Minimized: the client area collapses to nothing.
    app.area_changed(0.0, 0.0);
    app.area_changed(1000.0, 0.0);
    assert_eq!(app.viewport, normal, "no shrink to the minimum size");
    assert_eq!(app.area, Some((1000.0, 600.0)));
    assert_eq!(resizes(), before, "nothing is sent while minimized");
    // Restored to the same size: still nothing to send.
    app.area_changed(1000.0, 600.0);
    assert_eq!(app.viewport, normal);
    assert_eq!(resizes(), before);
}

#[test]
fn a_reconnected_hub_gets_the_viewport_again() {
    struct Scripted {
        sent: Arc<Mutex<Vec<GuiAction>>>,
        next: Arc<Mutex<Option<GuiState>>>,
    }
    impl DesktopBackend for Scripted {
        fn poll(&mut self) -> Option<GuiState> {
            self.next.lock().unwrap().take()
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            self.sent.lock().unwrap().push(action);
            Ok(())
        }
    }
    let state = |connection| GuiState {
        connection,
        ..sample_state()
    };
    let sent = Arc::new(Mutex::new(Vec::new()));
    let next = Arc::new(Mutex::new(Some(state(ConnectionState::Connected))));
    let mut app = App::new(
        Box::new(Scripted {
            sent: sent.clone(),
            next: next.clone(),
        }),
        false,
    );
    app.cell = Some((10.0, 18.0));
    app.area = Some((1000.0, 600.0));
    let resizes = || {
        sent.lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                GuiAction::Resize { cols, rows } => Some((*cols, *rows)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(app.poll());
    let first = resizes();
    assert_eq!(first.len(), 1, "the first connection gets the viewport");

    // The connection drops, then a new one comes up in the same window area.
    *next.lock().unwrap() = Some(state(ConnectionState::Disconnected));
    assert!(app.poll());
    *next.lock().unwrap() = Some(state(ConnectionState::Connecting));
    assert!(app.poll());
    assert_eq!(resizes(), first, "nothing is resent while not connected");
    *next.lock().unwrap() = Some(state(ConnectionState::Connected));
    assert!(app.poll());
    assert_eq!(
        resizes(),
        [first[0], first[0]],
        "the new connection gets the same viewport again"
    );

    // An ordinary frame on a live connection does not resend it.
    *next.lock().unwrap() = Some(state(ConnectionState::Connected));
    assert!(app.poll());
    assert_eq!(resizes().len(), 2);
}

#[test]
fn closing_a_pane_in_the_same_area_grows_the_viewport_again() {
    let (mut app, _sent) = app();
    app.cell = Some((10.0, 18.0));
    app.area = Some((1000.0, 600.0));
    assert!(app.refit());
    let initial_viewport = app.viewport.unwrap();

    // Initially tab 1 has 2 panes side-by-side (from sample_frame), deepest is (2, 1)
    // Now pane 2 is closed, leaving only pane 1 in tab 1
    let mut frame = super::super::snapshot::sample_frame();
    frame.layouts.retain(|r| r.pane_id == 1);
    frame.panes.retain(|p| p.pane_id == 1);
    app.state.frame = Some(Arc::new(frame));

    // Refit in the same window area must allow growth because the pane set changed
    assert!(app.refit());
    let new_viewport = app.viewport.unwrap();
    assert!(
        new_viewport.0 > initial_viewport.0,
        "viewport columns must grow when a pane is closed: {} > {}",
        new_viewport.0,
        initial_viewport.0
    );
}

#[test]
fn switching_to_a_tab_with_fewer_panes_grows_the_viewport() {
    let (mut app, _sent) = app();
    app.cell = Some((10.0, 18.0));
    app.area = Some((1000.0, 600.0));

    // In sample_frame, tab 1 has 2 panes (pane 1 and pane 2)
    // Add tab 2 layout with only 1 pane (pane 3)
    let mut frame = super::super::snapshot::sample_frame();
    frame.layouts.push(crate::desktop_protocol::PaneRect {
        pane_id: 3,
        tab_id: 2,
        row: 0,
        col: 0,
        rows: 36,
        cols: 120,
    });
    app.state.frame = Some(Arc::new(frame.clone()));
    assert!(app.refit());
    let tab1_viewport = app.viewport.unwrap();

    // Switch to tab 2 (which has only 1 pane instead of 2 side-by-side)
    frame.active_tab = Some(2);
    app.state.frame = Some(Arc::new(frame));

    // Refit in the same window area must allow growth because the active tab changed
    assert!(app.refit());
    let tab2_viewport = app.viewport.unwrap();
    assert!(
        tab2_viewport.0 > tab1_viewport.0,
        "viewport columns must grow when switching to tab with fewer panes: {} > {}",
        tab2_viewport.0,
        tab1_viewport.0
    );
}

#[test]
fn snap_and_plain_refit_converge_for_seven_pane_tree() {
    use crate::layout::{Dir, Node, Rect};
    // Review round 6: H(0.49, H(0.40, p1, V(0.20, H(0.33,p2,p3), H(0.25,p4,p5))), V(0.25,p6,p7))
    // with area (967, 707) and cell (10, 18).
    let inner_v = Node::Split {
        dir: Dir::V,
        ratio: 0.20,
        a: Box::new(Node::Split {
            dir: Dir::H,
            ratio: 0.33,
            a: Box::new(Node::Leaf(2)),
            b: Box::new(Node::Leaf(3)),
        }),
        b: Box::new(Node::Split {
            dir: Dir::H,
            ratio: 0.25,
            a: Box::new(Node::Leaf(4)),
            b: Box::new(Node::Leaf(5)),
        }),
    };
    let left = Node::Split {
        dir: Dir::H,
        ratio: 0.40,
        a: Box::new(Node::Leaf(1)),
        b: Box::new(inner_v),
    };
    let right = Node::Split {
        dir: Dir::V,
        ratio: 0.25,
        a: Box::new(Node::Leaf(6)),
        b: Box::new(Node::Leaf(7)),
    };
    let tree = Node::Split {
        dir: Dir::H,
        ratio: 0.49,
        a: Box::new(left),
        b: Box::new(right),
    };

    let cell = (10.0, 18.0);
    let area = (967.0, 707.0);

    for snap in [false, true] {
        for start in [(87, 34), (80, 30), (120, 40)] {
            let mut current = start;
            let mut requested = vec![current];
            // Run loop driving Node::layout -> view::viewport -> next_viewport
            for _ in 0..16 {
                let mut out = Vec::new();
                tree.layout(
                    Rect {
                        x: 0,
                        y: 0,
                        w: current.0,
                        h: current.1,
                    },
                    &mut out,
                );
                let layouts: Vec<_> = out
                    .into_iter()
                    .map(|(id, r)| crate::desktop_protocol::PaneRect {
                        pane_id: id as u64,
                        tab_id: 1,
                        row: r.y,
                        col: r.x,
                        rows: r.h,
                        cols: r.w,
                    })
                    .collect();
                let dummy_frame = crate::desktop_protocol::GridFrame {
                    daemon_epoch: "test".into(),
                    view_revision: 1,
                    viewport: crate::desktop_protocol::Viewport {
                        cols: current.0,
                        rows: current.1,
                    },
                    workspaces: vec![],
                    tabs: vec![],
                    pane_metadata: vec![],
                    active_workspace: None,
                    active_tab: None,
                    active_pane: None,
                    focus: Default::default(),
                    layouts,
                    panes: vec![],
                };
                let candidate = crate::desktop_acme::view::viewport(&dummy_frame, area, cell, snap);
                if let Some(next) = next_viewport(Some(current), candidate, false) {
                    current = next;
                    requested.push(current);
                } else {
                    break;
                }
            }
            let fixed = *requested.last().unwrap();
            // Drive 8 more steps to assert it stays firmly at the fixed point
            for _ in 0..8 {
                let mut out = Vec::new();
                tree.layout(
                    Rect {
                        x: 0,
                        y: 0,
                        w: fixed.0,
                        h: fixed.1,
                    },
                    &mut out,
                );
                let layouts: Vec<_> = out
                    .into_iter()
                    .map(|(id, r)| crate::desktop_protocol::PaneRect {
                        pane_id: id as u64,
                        tab_id: 1,
                        row: r.y,
                        col: r.x,
                        rows: r.h,
                        cols: r.w,
                    })
                    .collect();
                let dummy_frame = crate::desktop_protocol::GridFrame {
                    daemon_epoch: "test".into(),
                    view_revision: 1,
                    viewport: crate::desktop_protocol::Viewport {
                        cols: fixed.0,
                        rows: fixed.1,
                    },
                    workspaces: vec![],
                    tabs: vec![],
                    pane_metadata: vec![],
                    active_workspace: None,
                    active_tab: None,
                    active_pane: None,
                    focus: Default::default(),
                    layouts,
                    panes: vec![],
                };
                let candidate = crate::desktop_acme::view::viewport(&dummy_frame, area, cell, snap);
                assert_eq!(
                    next_viewport(Some(fixed), candidate, false),
                    None,
                    "must stay at fixed point for snap={snap}, start={start:?}"
                );
            }
        }
    }
}
