//! Toolkit-neutral controller: turns UI intents into backend actions against the
//! current frame. The AcmeUI host calls these methods; tests drive them directly.
use super::caret::Blink;
use super::input::{self, Clip, KeyEvent, KeyInput};
use super::selection::Selection;

/// A caret that has not been touched for this long stops blinking: a full CPU repaint
/// every half second is not worth it while nobody is typing.
const BLINK_IDLE: std::time::Duration = std::time::Duration::from_secs(10);
use crate::desktop_model::{DesktopBackend, GuiAction, GuiState, RenameReply};
use crate::desktop_protocol::{GridTarget, MouseProtocol, PaneGrid, PointerButton, PointerKind};
use std::collections::HashMap;
use std::path::PathBuf;

/// A clipboard read the UI must perform; the controller cannot touch the clipboard itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteRequest {
    /// Paste the clipboard text through the IME field.
    Text,
    /// The clipboard holds an image: save it off the UI thread, then paste its path here.
    Image(GridTarget),
}

pub struct App {
    backend: Box<dyn DesktopBackend>,
    pub state: GuiState,
    pub zh: bool,
    pub local_notice: Option<String>,
    viewport: Option<(u16, u16)>,
    history: HashMap<u64, u32>,
    pub rename_tab: Option<u64>,
    pub rename_error: String,
    /// Measured size of one terminal cell in logical pixels, from the UI probe.
    pub cell: Option<(f32, f32)>,
    /// Pixel area available to the panes, i.e. the window minus the shell chrome.
    pub area: Option<(f32, f32)>,
    /// Caret blink phase; it only runs while a pane holds the keyboard.
    pub blink: Blink,
    /// The window has keyboard focus. An unfocused window never blinks.
    pub window_focused: bool,
    /// Last keystroke or click; the caret stops blinking (steady on) after `BLINK_IDLE`.
    last_input: std::time::Instant,
    /// A modal dialog is open, so the terminal does not own the keyboard.
    pub modal: bool,
    /// Mouse selection in one pane, highlighted until it is copied or input arrives.
    pub selection: Option<Selection>,
    /// Text the UI must place on the clipboard.
    pub copy_request: Option<String>,
    /// A clipboard read the UI must perform.
    pub paste_request: Option<PasteRequest>,
    /// The next IME commit is clipboard text, so it is sent as a bracketed paste.
    paste_armed: bool,
    /// Last left press (pane, row, col, time, count), for double and triple clicks.
    last_click: Option<(u64, i32, i32, std::time::Instant, i32)>,
    /// Whether the clipboard holds an image; replaced in tests so the host clipboard
    /// cannot change their outcome.
    pub image_probe: fn() -> bool,
}

impl App {
    pub fn new(backend: Box<dyn DesktopBackend>, zh: bool) -> Self {
        Self {
            backend,
            state: GuiState::default(),
            zh,
            local_notice: None,
            viewport: None,
            history: HashMap::new(),
            rename_tab: None,
            rename_error: String::new(),
            cell: None,
            area: None,
            blink: Blink::default(),
            window_focused: true,
            last_input: std::time::Instant::now(),
            modal: false,
            selection: None,
            copy_request: None,
            paste_request: None,
            paste_armed: false,
            last_click: None,
            image_probe: crate::clipboard::image_available,
        }
    }

    /// Pull a new state if the backend published one. Returns true when the view changed.
    pub fn poll(&mut self) -> bool {
        let Some(state) = self.backend.poll() else {
            return false;
        };
        self.state = state;
        if let (Some(outcome), Some(tab)) = (&self.state.rename_outcome, self.rename_tab)
            && outcome.attempt.id == tab
        {
            match &outcome.reply {
                RenameReply::Applied => {
                    self.rename_tab = None;
                    self.rename_error.clear();
                }
                RenameReply::Rejected(e) => self.rename_error = format!("{e:?}"),
                RenameReply::Uncertain => self.rename_error = "uncertain".into(),
            }
        }
        // A new frame can change the layout, so re-derive the viewport before painting.
        self.refit_if_needed();
        // Focus can arrive or leave with a frame; keep the caret phase in step.
        self.sync_caret();
        true
    }

    /// Whether a pane holds the keyboard, which is what makes the caret blink. A modal
    /// dialog owns the keyboard while it is open, so the caret stops then.
    fn focused(&self) -> bool {
        let Some(frame) = self.state.frame.as_ref() else {
            return false;
        };
        !self.modal
            && frame.active_pane.is_some()
            && self.window_focused
            && self.last_input.elapsed() < BLINK_IDLE
    }

    /// One caret blink tick from the UI timer. Returns true when a repaint is needed.
    pub fn caret_tick(&mut self) -> bool {
        // Idle or unfocused: stop the phase (steady caret) so the window stops repainting.
        if !self.focused() {
            return self.blink.set_running(false);
        }
        self.blink.tick()
    }

    /// Restart the caret's "on" phase after a keystroke or a click.
    pub fn wake_caret(&mut self) -> bool {
        self.last_input = std::time::Instant::now();
        let started = self.sync_caret();
        self.blink.restart() || started
    }

    /// Start or stop the blink to match the current focus.
    pub fn sync_caret(&mut self) -> bool {
        let focused = self.focused();
        self.blink.set_running(focused)
    }

    pub fn send(&mut self, action: GuiAction) {
        self.local_notice = self.backend.send(action).err();
    }

    fn pane(&self, pane_id: u64) -> Option<(GridTarget, &PaneGrid)> {
        let frame = self.state.frame.as_ref()?;
        let pane = frame.panes.iter().find(|p| p.pane_id == pane_id)?;
        let target = GridTarget {
            daemon_epoch: frame.daemon_epoch.clone(),
            pane_id: pane.pane_id,
            grid_epoch: pane.grid_epoch,
        };
        Some((target, pane))
    }

    fn active(&self) -> Option<GridTarget> {
        let id = self.state.frame.as_ref()?.active_pane?;
        Some(self.pane(id)?.0)
    }

    /// Returns true when the key was a terminal chord and has been forwarded, or a
    /// clipboard shortcut the shell handled.
    pub fn key(
        &mut self,
        key: KeyInput<'_>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        repeat: bool,
    ) -> bool {
        let event = KeyEvent {
            key,
            ctrl,
            alt,
            shift,
        };
        self.paste_armed = false;
        match input::clip(&event) {
            Some(Clip::Copy) => {
                self.copy_selection();
                return true;
            }
            Some(Clip::CopyOrInterrupt) if self.copy_selection() => return true,
            Some(Clip::Paste) => {
                if let Some(target) = self.active() {
                    self.request_paste(target);
                }
                return true;
            }
            _ => {}
        }
        let Some((key, modifiers)) = input::map(&event) else {
            return false;
        };
        let Some(target) = self.active() else {
            return false;
        };
        self.selection = None;
        self.send(GuiAction::Key {
            target,
            key,
            modifiers,
            repeat,
        });
        self.wake_caret();
        true
    }

    /// Committed text from the IME field. Multi-line or long text is treated as a paste.
    pub fn text(&mut self, text: &str) {
        self.selection = None;
        if std::mem::take(&mut self.paste_armed) {
            if let Some(target) = self.active() {
                self.send(GuiAction::Paste {
                    target,
                    text: text.to_string(),
                });
                self.wake_caret();
            }
            return;
        }
        // A lone control character committed as text is a key identity, not text.
        if input::control_key(text).is_some() {
            self.key(KeyInput::Text(text), false, false, false, false);
            return;
        }
        let Some(target) = self.active() else { return };
        let text = text.to_string();
        let paste = text.contains(['\n', '\r']) || text.chars().count() > 32;
        self.send(if paste {
            GuiAction::Paste { target, text }
        } else {
            GuiAction::TextCommit { target, text }
        });
        self.wake_caret();
    }

    /// Copy the selection to the clipboard and clear it. False when nothing is selected.
    pub fn copy_selection(&mut self) -> bool {
        let Some(sel) = self.selection.take() else {
            return false;
        };
        let text = self
            .pane(sel.pane_id)
            .map(|(_, pane)| sel.text(pane))
            .unwrap_or_default();
        if text.is_empty() {
            return false;
        }
        self.copy_request = Some(text);
        true
    }

    /// The UI ran a text paste. Its commit, if any, already arrived; an empty clipboard
    /// must not turn the next typed character into a paste.
    pub fn paste_finished(&mut self) {
        self.paste_armed = false;
    }

    /// Ask the UI to paste into `target`: an image becomes its saved PNG path.
    pub fn request_paste(&mut self, target: GridTarget) {
        self.selection = None;
        if (self.image_probe)() {
            self.paste_request = Some(PasteRequest::Image(target));
        } else {
            self.paste_request = Some(PasteRequest::Text);
            self.paste_armed = true;
        }
    }

    /// The image read requested by [`PasteRequest::Image`] finished.
    pub fn image_saved(&mut self, target: GridTarget, result: Result<Option<PathBuf>, String>) {
        match result {
            Ok(Some(path)) => {
                // Same form as the terminal client; forward slashes suit agent path parsers.
                let path = path.to_string_lossy().replace('\\', "/");
                self.send(GuiAction::Paste {
                    target,
                    text: format!("\"{path}\" "),
                });
                self.wake_caret();
            }
            // The image vanished between the check and the read: paste text instead.
            Ok(None) => {
                self.paste_request = Some(PasteRequest::Text);
                self.paste_armed = true;
            }
            Err(error) => {
                self.local_notice = Some(if self.zh {
                    format!("貼上剪貼簿圖片失敗：{error}")
                } else {
                    format!("Clipboard image paste failed: {error}")
                });
            }
        }
    }

    /// Count rapid left presses on the same cell: 1, 2 (word), 3 (line), then wrap to 1.
    pub fn clicks(&mut self, pane_id: u64, row: i32, col: i32, button: &str, kind: &str) -> i32 {
        const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(500);
        if button != "left" || kind != "press" {
            return self.last_click.map_or(1, |c| c.4);
        }
        let now = std::time::Instant::now();
        let count = match self.last_click {
            Some((p, r, c, at, n))
                if p == pane_id && r == row && c == col && now - at < DOUBLE_CLICK =>
            {
                n % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((pane_id, row, col, now, count));
        count
    }

    fn cell_of(pane: &PaneGrid, row: i32, col: i32) -> (u16, u16) {
        let clamp = |v: i32, max: u16| v.clamp(0, i32::from(max.saturating_sub(1))) as u16;
        (clamp(row, pane.rows), clamp(col, pane.cols))
    }

    /// Mouse press/release. Without a mouse-aware app (or with Shift held) the left button
    /// selects text and the right button copies the selection, or pastes when there is
    /// none. `clicks` counts rapid presses: 2 selects a word, 3 a line. Returns true when
    /// the selection changed and the view must repaint.
    #[allow(clippy::too_many_arguments)]
    pub fn pointer(
        &mut self,
        pane_id: u64,
        row: i32,
        col: i32,
        button: &str,
        kind: &str,
        shift: bool,
        clicks: i32,
    ) -> bool {
        let Some((target, pane)) = self.pane(pane_id) else {
            return false;
        };
        let cell = Self::cell_of(pane, row, col);
        if pane.modes.mouse_protocol == MouseProtocol::None || shift {
            return match (button, kind) {
                ("left", "press") => {
                    self.selection = Some(match clicks {
                        2 => Selection::word(pane, pane_id, cell),
                        n if n >= 3 => Selection::line(pane, pane_id, cell.0),
                        _ => Selection::start(pane_id, cell),
                    });
                    true
                }
                ("left", _) => {
                    if let Some(sel) = self.selection.as_mut()
                        && sel.dragging
                    {
                        if sel.pane_id == pane_id {
                            sel.head = cell;
                        }
                        sel.dragging = false;
                        if sel.is_empty() {
                            self.selection = None;
                        }
                    }
                    true
                }
                ("right", "press") => {
                    if !self.copy_selection() {
                        self.request_paste(target);
                    }
                    true
                }
                _ => false,
            };
        }
        let button = match button {
            "left" => PointerButton::Left,
            "right" => PointerButton::Right,
            _ => PointerButton::Middle,
        };
        let kind = if kind == "press" {
            PointerKind::Press
        } else {
            PointerKind::Release
        };
        let (row, col) = cell;
        self.send(GuiAction::Pointer {
            target,
            row,
            col,
            button,
            kind,
            modifiers: Default::default(),
        });
        false
    }

    /// Pointer motion while a button is down: extend a drag selection.
    pub fn pointer_move(&mut self, pane_id: u64, row: i32, col: i32) -> bool {
        let Some((_, pane)) = self.pane(pane_id) else {
            return false;
        };
        let cell = Self::cell_of(pane, row, col);
        match self.selection.as_mut() {
            Some(sel) if sel.dragging && sel.pane_id == pane_id && sel.head != cell => {
                sel.head = cell;
                true
            }
            _ => false,
        }
    }

    /// Wheel: forward to mouse-aware apps, otherwise scroll daemon history.
    pub fn scroll(&mut self, pane_id: u64, lines: i32) {
        let Some((target, pane)) = self.pane(pane_id) else {
            return;
        };
        if pane.modes.mouse_protocol != MouseProtocol::None {
            let button = if lines > 0 {
                PointerButton::WheelUp
            } else {
                PointerButton::WheelDown
            };
            self.send(GuiAction::Pointer {
                target,
                row: 0,
                col: 0,
                button,
                kind: PointerKind::Press,
                modifiers: Default::default(),
            });
            return;
        }
        let max = pane.history.available_rows;
        let current = self.history.get(&pane_id).copied().unwrap_or(0);
        let next = if lines > 0 {
            current.saturating_add(lines as u32).min(max)
        } else {
            current.saturating_sub(lines.unsigned_abs())
        };
        if next != current {
            self.history.insert(pane_id, next);
            self.selection = None;
            self.send(GuiAction::History {
                target,
                offset: next,
            });
        }
    }

    pub fn viewport(&mut self, cols: i32, rows: i32) {
        let size = (cols.clamp(20, 1000) as u16, rows.clamp(5, 500) as u16);
        if self.viewport != Some(size) {
            self.viewport = Some(size);
            self.send(GuiAction::Resize {
                cols: size.0,
                rows: size.1,
            });
        }
    }

    /// The measured cell size, from the UI's font probe.
    pub fn cell_changed(&mut self, width: f32, height: f32) {
        self.cell = Some((width.max(0.1), height.max(0.1)));
        self.refit();
    }

    /// The pixel area the panes may use, from the workspace view.
    pub fn area_changed(&mut self, width: f32, height: f32) {
        self.area = Some((width.max(0.0), height.max(0.0)));
        self.refit();
    }

    /// Size the PTY viewport from the layout and the real area, so the cell grid always fits
    /// the pane bodies that are painted. Returns true when the viewport changed.
    fn refit(&mut self) -> bool {
        let (Some(area), Some(cell), Some(frame)) =
            (self.area, self.cell, self.state.frame.clone())
        else {
            return false;
        };
        let (cols, rows) = super::view::viewport(&frame, area, cell);
        let changed = self.viewport != Some((cols, rows));
        self.viewport(i32::from(cols), i32::from(rows));
        changed
    }

    /// Recompute the viewport after a new frame arrives, since a layout change alters how
    /// much room the frames need.
    pub fn refit_if_needed(&mut self) {
        self.refit();
    }

    pub fn begin_rename(&mut self, tab_id: u64) -> Option<String> {
        let frame = self.state.frame.as_ref()?;
        let tab = frame.tabs.iter().find(|t| t.tab_id == tab_id)?;
        self.rename_tab = Some(tab_id);
        self.rename_error.clear();
        Some(tab.title.clone())
    }

    pub fn submit_rename(&mut self, name: &str) {
        let Some(tab_id) = self.rename_tab else {
            return;
        };
        let name = name.trim();
        if name.is_empty() || name.len() > 64 {
            self.rename_error = if self.zh {
                "名稱需為 1 到 64 位元組".into()
            } else {
                "Name must be 1 to 64 bytes".into()
            };
            return;
        }
        self.send(GuiAction::RenameTab {
            tab_id,
            name: name.into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn an_image_on_the_clipboard_is_read_off_thread() {
        let (mut app, _) = app();
        app.image_probe = || true;
        assert!(app.key(KeyInput::Text("v"), true, false, false, false));
        assert!(matches!(app.paste_request, Some(PasteRequest::Image(ref t)) if t.pane_id == 1));
        app.image_saved(app.active().unwrap(), Ok(None));
        assert_eq!(
            app.paste_request,
            Some(PasteRequest::Text),
            "no image: fall back to text"
        );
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
    fn pasted_text_is_sent_as_a_bracketed_paste() {
        let (mut app, sent) = app();
        app.image_probe = || false;
        assert!(app.key(KeyInput::Text("v"), true, false, false, false));
        assert_eq!(app.paste_request.take(), Some(PasteRequest::Text));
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
    fn saved_image_pastes_a_quoted_path_and_right_click_pastes() {
        let (mut app, sent) = app();
        let target = app.active().unwrap();
        app.image_saved(target.clone(), Ok(Some(PathBuf::from(r"C:\x\shot.png"))));
        assert!(matches!(&sent.lock().unwrap()[0],
            GuiAction::Paste { text, .. } if text == "\"C:/x/shot.png\" "));
        app.image_saved(target, Err("denied".into()));
        assert!(
            app.local_notice
                .as_deref()
                .is_some_and(|n| n.contains("denied"))
        );
        app.image_probe = || false;
        assert!(app.pointer(1, 0, 0, "right", "press", false, 1));
        assert!(
            app.paste_request.is_some(),
            "right click without selection pastes"
        );
    }
}
