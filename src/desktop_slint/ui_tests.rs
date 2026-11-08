//! Headless UI tests: drive the real `ui/main.slint` scene with synthetic window events and
//! assert what reaches the backend. The fake backend re-lays-out the panes when the shell
//! resizes the viewport, like the daemon does, so these are end-to-end checks of the shell.
#![cfg(test)]

use super::Shell;
use super::test_support;
use super::ui::AppState;
use crate::desktop_model::{ConnectionState, DesktopBackend, GuiAction, GuiState};
use crate::desktop_protocol::GridFrame;
use slint::ComponentHandle;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::platform::{PointerEventButton, WindowEvent};
use std::sync::{Arc, Mutex};

/// A backend that keeps the frame's panes as a vertical two-pane split of whatever viewport
/// the shell asks for, so a resize has a visible effect like in the daemon.
struct Fake {
    sent: Arc<Mutex<Vec<GuiAction>>>,
    next: Option<GuiState>,
    frame: GridFrame,
    recent: Vec<crate::desktop_model::RecentRow>,
}

impl Fake {
    fn relayout(&mut self, cols: u16, rows: u16) {
        let mut frame = self.frame.clone();
        frame.viewport = crate::desktop_protocol::Viewport { cols, rows };
        let top = rows / 2;
        let (first, second) = frame.layouts.split_at_mut(1);
        first[0].row = 0;
        first[0].col = 0;
        first[0].rows = top;
        first[0].cols = cols;
        second[0].row = top;
        second[0].col = 0;
        second[0].rows = rows - top;
        second[0].cols = cols;
        for pane in &mut frame.panes {
            pane.cols = cols;
            pane.rows = if pane.pane_id == frame.layouts[0].pane_id {
                top
            } else {
                rows - top
            };
        }
        self.next = Some(GuiState {
            frame: Some(Arc::new(frame)),
            connection: ConnectionState::Connected,
            recent: self.recent.clone(),
            ..Default::default()
        });
    }
}

impl DesktopBackend for Fake {
    fn poll(&mut self) -> Option<GuiState> {
        self.next.take()
    }
    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        match action {
            GuiAction::Resize { cols, rows } => {
                self.sent
                    .lock()
                    .unwrap()
                    .push(GuiAction::Resize { cols, rows });
                self.relayout(cols, rows);
            }
            other => self.sent.lock().unwrap().push(other),
        }
        Ok(())
    }
}

type Sent = Arc<Mutex<Vec<GuiAction>>>;

struct Harness {
    shell: Shell,
    window: std::rc::Rc<MinimalSoftwareWindow>,
    sent: Sent,
    buffer: Vec<slint::Rgb8Pixel>,
    width: u32,
}

impl Harness {
    fn new(width: u32, height: u32) -> Self {
        Self::with_recent(width, height, Vec::new())
    }

    fn with_recent(width: u32, height: u32, recent: Vec<crate::desktop_model::RecentRow>) -> Self {
        let sent: Sent = Arc::new(Mutex::new(Vec::new()));
        let frame = super::snapshot::sample_frame();
        let backend = Fake {
            sent: sent.clone(),
            next: Some(GuiState {
                frame: Some(Arc::new(frame.clone())),
                connection: ConnectionState::Connected,
                recent: recent.clone(),
                ..Default::default()
            }),
            frame,
            recent,
        };
        let shell = Shell::new(Box::new(backend), false).expect("shell");
        let window = test_support::window();
        window.set_size(slint::PhysicalSize::new(width, height));
        shell.ui.show().expect("show");
        let mut harness = Self {
            shell,
            window,
            sent,
            buffer: vec![slint::Rgb8Pixel::default(); (width * height) as usize],
            width,
        };
        // The winit backend tells the scene the window became active; focus uses it.
        harness
            .window
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        harness.advance();
        harness.advance();
        harness
    }

    /// Pick up anything the fake daemon published, then render a frame and run animations.
    fn settle(&mut self) {
        // The repaint hook is driven by the backend's worker thread; drive it here instead.
        let app = super::APP.with(|slot| slot.borrow().clone());
        if let Some(app) = app
            && app.borrow_mut().poll()
        {
            super::bridge::apply(&self.shell.ui, &app.borrow());
        }
        test_support::settle(&self.window, &mut self.buffer, self.width);
    }

    /// Wait for the focus watchdog and any published state, then settle.
    fn advance(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(40));
        self.settle();
    }

    fn press(&mut self, x: f32, y: f32) {
        use slint::LogicalPosition;
        let position = LogicalPosition::new(x, y);
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position });
        self.settle();
        self.window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        self.window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        self.settle();
    }

    fn key(&mut self, text: &str) {
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        self.settle();
    }

    /// True while the hidden IME field owns the keyboard.
    fn keyboard_focus(&self) -> bool {
        self.shell.ui.global::<AppState>().get_keyboard_focus()
    }

    fn set_about(&self, open: bool) {
        self.shell.ui.global::<AppState>().set_about_open(open);
    }

    /// Every resize action so far, in order.
    fn resize_actions(&self) -> Vec<(u16, u16)> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|a| match a {
                GuiAction::Resize { cols, rows } => Some((*cols, *rows)),
                _ => None,
            })
            .collect()
    }

    /// Actions seen since the last call, as stable strings. Resize traffic is noise here.
    fn take(&self) -> Vec<String> {
        let mut sent = self.sent.lock().unwrap();
        let out: Vec<String> = sent
            .iter()
            .map(|a| match a {
                GuiAction::Key { key, .. } => format!("key:{key:?}"),
                GuiAction::TextCommit { text, .. } => format!("text:{text}"),
                GuiAction::Paste { text, .. } => format!("paste:{text}"),
                GuiAction::FocusPane { pane_id } => format!("focus:{pane_id}"),
                GuiAction::Resize { cols, rows } => format!("resize:{cols}x{rows}"),
                other => format!("{other:?}"),
            })
            .filter(|a| !a.starts_with("resize:"))
            .collect();
        sent.clear();
        out
    }
}

/// Regression: the viewport the PTY is sized to must fit inside the painted pane bodies, all
/// the way to the bottom. The pre-fix arithmetic reserved a fixed 36px for rows however many
/// panes were stacked and painted panes at a different scale, so the last rows and the pane's
/// bottom border fell off the window.
#[test]
fn the_pty_grid_fits_inside_the_painted_panes() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        // The first resize follows the frame the shell started with; the fake daemon then
        // re-lays-out, so the loop settles on the viewport that matches the new layout.
        for _ in 0..4 {
            h.advance();
        }

        let sizes = h.resize_actions();
        let (cols, rows) = *sizes.last().expect("a viewport was sent");
        // Once the layout has settled the viewport must stop changing, or the shell and the
        // daemon would resize each other forever.
        let settled = sizes.len();
        for _ in 0..3 {
            h.advance();
        }
        assert_eq!(
            h.resize_actions().len(),
            settled,
            "the viewport must be stable once the layout settles: {:?}",
            h.resize_actions()
        );

        let state = h.shell.ui.global::<AppState>();
        let model = state.get_panes();
        let cell = (state.get_cell_width(), state.get_cell_height());
        let area_h = state.get_area_height();
        let panes: Vec<_> = (0..slint::Model::row_count(&model))
            .filter_map(|i| slint::Model::row_data(&model, i))
            .collect();
        assert_eq!(panes.len(), 2, "the sample frame has two panes");
        for pane in &panes {
            assert_eq!(pane.cols, i32::from(cols), "pane fills the viewport width");
            // The body inset is the pane frame chrome the host subtracts.
            let body = (pane.pw - 16.0, pane.ph - 36.0);
            assert!(
                body.0 + 0.001 >= pane.cols as f32 * cell.0,
                "pane {} body {} is narrower than {} columns",
                pane.pane_id,
                body.0,
                pane.cols
            );
            assert!(
                body.1 + 0.001 >= pane.rows as f32 * cell.1,
                "pane {} body {} is shorter than {} rows",
                pane.pane_id,
                body.1,
                pane.rows
            );
            assert!(
                pane.py + pane.ph <= area_h + 0.5,
                "pane {} bottom {} exceeds the {area_h}px pane area",
                pane.pane_id,
                pane.py + pane.ph
            );
        }
        assert_eq!(
            panes.iter().map(|p| p.rows).sum::<i32>(),
            i32::from(rows),
            "the stacked panes must together span the viewport height"
        );
    });
}

/// Regression: a taller window must yield a taller grid, so no space is wasted and nothing is
/// cut off at either size.
#[test]
fn the_grid_follows_the_window_size() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        for _ in 0..4 {
            h.advance();
        }
        let small = *h.resize_actions().last().expect("an initial viewport");

        h.window.set_size(slint::PhysicalSize::new(1280, 1000));
        h.buffer = vec![slint::Rgb8Pixel::default(); 1280 * 1000];
        for _ in 0..4 {
            h.advance();
        }
        let large = *h.resize_actions().last().expect("a resized viewport");
        assert!(
            large.1 > small.1,
            "a taller window must give the PTY more rows: {small:?} -> {large:?}"
        );
        assert_eq!(large.0, small.0, "the width did not change");
    });
}

/// Regression: printable text depends on the hidden IME field, so every interaction must
/// leave the terminal owning the keyboard. Chrome clicks only add their own action.
#[test]
fn clicks_keep_the_keyboard_on_the_terminal() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        assert!(h.keyboard_focus(), "startup focus is the terminal");

        h.press(400.0, 300.0);
        h.advance();
        assert!(
            h.keyboard_focus(),
            "clicking the terminal body must leave the keyboard on the terminal"
        );
        h.press(1100.0, 30.0);
        h.advance();
        assert!(
            h.keyboard_focus(),
            "clicking chrome must not take the keyboard from the terminal"
        );
        h.press(120.0, 300.0);
        h.advance();
        assert!(
            h.keyboard_focus(),
            "clicking the sidebar must not take the keyboard from the terminal"
        );
        for active in [false, true] {
            h.window
                .dispatch_event(WindowEvent::WindowActiveChanged(active));
            h.advance();
        }
        assert!(
            h.keyboard_focus(),
            "re-activating the window must keep the keyboard on the terminal"
        );
    });
}

/// Regression: keys typed after chrome clicks still reach the PTY, and chrome buttons keep
/// working (the focus fix must not swallow them).
#[test]
fn clicked_chrome_still_acts_and_typing_still_reaches_the_pty() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        h.take();

        h.press(1100.0, 30.0);
        h.advance();
        let clicked = h.take();
        assert!(
            clicked.iter().any(|a| a == "ToggleAutofocus"),
            "the title-bar button must still act: {clicked:?}"
        );

        h.key("q");
        assert_eq!(
            h.take(),
            vec!["text:q".to_string()],
            "typing after a chrome click must reach the PTY"
        );
        h.key("\n");
        assert_eq!(
            h.take(),
            vec!["key:Enter".to_string()],
            "Enter after a chrome click must reach the PTY"
        );
    });
}

/// Regression: the caret was a single non-blinking rectangle that also disappeared whenever
/// the pane lost focus. It must blink while focused and stay steady when unfocused.
#[test]
fn the_caret_blinks_while_focused_and_is_steady_when_not() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        h.advance();

        let caret_of = |h: &Harness, id: i32| {
            let model = h.shell.ui.global::<AppState>().get_panes();
            (0..slint::Model::row_count(&model))
                .filter_map(|i| slint::Model::row_data(&model, i))
                .find(|pane| pane.pane_id == id)
                .map(|pane| pane.caret.to_string())
                .expect("the pane is in the frame")
        };

        // The focused pane blinks: over a few half-periods both phases must be painted.
        let mut seen = std::collections::HashSet::new();
        for _ in 0..4 {
            seen.insert(h.shell.ui.global::<AppState>().get_caret_on());
            h.advance();
        }
        assert!(
            seen.contains(&true) && seen.contains(&false),
            "the caret phase must oscillate, saw {seen:?}"
        );
        assert!(
            ["solid", "off"].contains(&caret_of(&h, 1).as_str()),
            "the focused pane must draw a blinking bar, got {}",
            caret_of(&h, 1)
        );

        // The unfocused pane draws a steady caret, never a blink.
        assert_eq!(
            caret_of(&h, 2),
            "unfocused",
            "an unfocused pane must draw a steady caret"
        );
    });
}

/// Regression: the caret must sit on the PTY cursor cell, inside the grid.
#[test]
fn the_caret_sits_on_the_pty_cursor() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        h.advance();
        let model = h.shell.ui.global::<AppState>().get_panes();
        let panes: Vec<_> = (0..slint::Model::row_count(&model))
            .filter_map(|i| slint::Model::row_data(&model, i))
            .collect();
        let pane = panes.first().expect("a pane");
        // The sample frame puts the cursor at row 3, col 2.
        assert_eq!((pane.cursor_row, pane.cursor_col), (3, 2));
        assert!(pane.cursor_visible, "the PTY cursor is visible");
        assert!(pane.focused, "the first pane is focused");
    });
}

/// Regression: a dialog takes the keyboard while it is open and gives it back on close.
#[test]
fn dialogs_take_and_return_the_keyboard() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        h.set_about(true);
        h.advance();
        h.take();
        h.key("z");
        assert!(
            !h.take().iter().any(|a| a.starts_with("text:")),
            "an open dialog must not leak typing into the PTY"
        );
        h.set_about(false);
        h.advance();
        assert!(
            h.keyboard_focus(),
            "closing a dialog must return the keyboard to the terminal"
        );
        h.key("x");
        assert_eq!(h.take(), vec!["text:x".to_string()]);
    });
}

/// Regression: once several agents had run, the recent-session list made the sidebar taller
/// than the window. The whole layout grew with it, pushing the status bar and the pane
/// bottoms (and the PTY rows sized from them) below the window.
#[test]
fn many_recent_sessions_do_not_push_the_layout_off_the_window() {
    test_support::on_ui_thread(|| {
        let area = |recent: Vec<crate::desktop_model::RecentRow>| {
            let mut h = Harness::with_recent(1280, 800, recent);
            for _ in 0..4 {
                h.advance();
            }
            let state = h.shell.ui.global::<AppState>();
            (
                state.get_area_height(),
                slint::Model::row_count(&state.get_recent()),
            )
        };
        let sessions = (0..40)
            .map(|i| crate::desktop_model::RecentRow {
                id: format!("s{i}"),
                title: "Conversation".into(),
                agent: "Claude".into(),
                project: "Crew".into(),
                activity: String::new(),
                activity_source: crate::desktop_sessions::ActivitySource::Unknown,
                message_count: None,
                resume_unavailable: None,
                generic_title: false,
                activity_at: None,
                stale: false,
            })
            .collect();
        let (before, _) = area(Vec::new());
        let (after, shown) = area(sessions);
        // The bridge shows the newest 12; that alone is taller than an 800px window's rail.
        assert_eq!(shown, 12, "the sessions reached the sidebar");
        assert!(before > 0.0, "the pane area was measured");
        assert!(
            (after - before).abs() < 0.5,
            "12 recent sessions changed the pane area from {before} to {after}px"
        );
    });
}

/// Regression: the hidden IME field sat at the window origin, so Zhuyin/Pinyin candidate
/// windows opened in the corner instead of at the terminal caret.
#[test]
fn the_ime_field_follows_the_focused_caret() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        for _ in 0..4 {
            h.advance();
        }
        let state = h.shell.ui.global::<AppState>();
        let model = state.get_panes();
        let focused = (0..slint::Model::row_count(&model))
            .filter_map(|i| slint::Model::row_data(&model, i))
            .find(|p| p.focused)
            .expect("the sample frame has a focused pane");
        let (x, y) = (state.get_ime_x(), state.get_ime_y());
        let cell = (state.get_cell_width(), state.get_cell_height());
        // The sidebar and title bar sit before the pane, so the caret is well inside.
        assert!(
            x > 280.0 && y > 40.0,
            "IME anchor ({x}, {y}) is not at a caret"
        );
        // Moving the cursor by whole cells moves the anchor by the same distance.
        let x0 = x - focused.cursor_col as f32 * cell.0;
        let y0 = y - focused.cursor_row as f32 * cell.1;
        assert!(
            x0 > 0.0 && y0 > 0.0,
            "pane origin ({x0}, {y0}) is outside the window"
        );
    });
}

impl Harness {
    fn chord(&mut self, modifier: slint::platform::Key, text: &str) {
        let m: slint::SharedString = char::from(modifier).into();
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
        self.window
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        self.window
            .dispatch_event(WindowEvent::KeyReleased { text: m });
        self.settle();
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        use slint::LogicalPosition;
        let (from, to) = (
            LogicalPosition::new(from.0, from.1),
            LogicalPosition::new(to.0, to.1),
        );
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position: from });
        self.settle();
        self.window.dispatch_event(WindowEvent::PointerPressed {
            position: from,
            button: PointerEventButton::Left,
        });
        self.window
            .dispatch_event(WindowEvent::PointerMoved { position: to });
        self.window.dispatch_event(WindowEvent::PointerReleased {
            position: to,
            button: PointerEventButton::Left,
        });
        self.settle();
    }

    fn app(&self) -> std::rc::Rc<std::cell::RefCell<super::app::App>> {
        super::APP.with(|slot| slot.borrow().clone()).expect("app")
    }
}

/// Drag-select in a pane, copy with Ctrl+C, then paste multi-line clipboard text with
/// Ctrl+V: the text reaches the PTY whole, line breaks included, as one bracketed paste.
#[test]
fn drag_copy_and_paste_round_trip_through_the_clipboard() {
    test_support::on_ui_thread(|| {
        let mut h = Harness::new(1280, 800);
        h.app().borrow_mut().image_probe = || false;
        h.take();

        h.drag((330.0, 140.0), (1200.0, 300.0));
        let selection = h.app().borrow().selection.expect("a drag selects text");
        let frame = h.app().borrow().state.frame.clone().unwrap();
        let pane = frame
            .panes
            .iter()
            .find(|p| p.pane_id == selection.pane_id)
            .unwrap();
        let expected = selection.text(pane);
        assert!(
            !expected.trim().is_empty(),
            "the sample frame has text there"
        );
        let painted = h.shell.ui.global::<AppState>().get_panes();
        let highlighted = (0..slint::Model::row_count(&painted)).any(|i| {
            slint::Model::row_data(&painted, i)
                .is_some_and(|p| slint::Model::row_count(&p.selection) > 0)
        });
        assert!(highlighted, "the selection is painted");

        test_support::CLIPBOARD.with(|c| c.borrow_mut().clear());
        h.chord(slint::platform::Key::Control, "c");
        h.advance();
        assert_eq!(
            test_support::CLIPBOARD.with(|c| c.borrow().clone()),
            expected
        );
        let sent = h.take();
        assert!(
            sent.iter().all(|a| a.starts_with("focus:")),
            "a copy must not send ^C to the PTY: {sent:?}"
        );
        assert!(h.app().borrow().selection.is_none());

        test_support::CLIPBOARD.with(|c| *c.borrow_mut() = "hello\nworld".into());
        h.chord(slint::platform::Key::Control, "v");
        h.advance();
        h.advance();
        assert_eq!(h.take(), vec!["paste:hello\nworld".to_string()]);

        // An empty clipboard pastes nothing, and the next keystroke is plain typing.
        test_support::CLIPBOARD.with(|c| c.borrow_mut().clear());
        h.chord(slint::platform::Key::Control, "v");
        h.advance();
        h.key("q");
        assert_eq!(h.take(), vec!["text:q".to_string()]);

        // Without a selection, Ctrl+C is still the interrupt.
        h.chord(slint::platform::Key::Control, "c");
        assert!(h.take().iter().any(|a| a.starts_with("key:Character('c')")));
    });
}
