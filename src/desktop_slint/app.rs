//! Toolkit-neutral controller: turns UI intents into backend actions against the
//! current frame. Slint callbacks call these methods; tests drive them directly.
use super::caret::Blink;
use super::input::{self, KeyEvent};
use crate::desktop_model::{DesktopBackend, GuiAction, GuiState, RenameReply};
use crate::desktop_protocol::{GridTarget, MouseProtocol, PaneGrid, PointerButton, PointerKind};
use std::collections::HashMap;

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
    /// A modal dialog is open, so the terminal does not own the keyboard.
    pub modal: bool,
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
            modal: false,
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
        !self.modal && frame.active_pane.is_some()
    }

    /// One caret blink tick from the UI timer. Returns true when a repaint is needed.
    pub fn caret_tick(&mut self) -> bool {
        self.blink.tick()
    }

    /// Restart the caret's "on" phase after a keystroke or a click.
    pub fn wake_caret(&mut self) -> bool {
        self.blink.restart()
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

    /// Returns true when the key was a terminal chord and has been forwarded.
    pub fn key(&mut self, text: &str, ctrl: bool, alt: bool, shift: bool, repeat: bool) -> bool {
        let Some((key, modifiers)) = input::map(&KeyEvent {
            text,
            ctrl,
            alt,
            shift,
        }) else {
            return false;
        };
        let Some(target) = self.active() else {
            return false;
        };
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
        // The view's fallback path forwards whatever key arrives while focus is elsewhere,
        // and Slint encodes special keys as private-use characters. Those are key
        // identities, not text, so encode them as the key instead of pasting them.
        let single = {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Some(c),
                _ => None,
            }
        };
        if let Some(c) = single
            && (c.is_control() || input::is_private_use(c))
        {
            self.key(text, false, false, false, false);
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

    pub fn pointer(&mut self, pane_id: u64, row: i32, col: i32, button: &str, kind: &str) {
        let Some((target, pane)) = self.pane(pane_id) else {
            return;
        };
        if pane.modes.mouse_protocol == MouseProtocol::None {
            return;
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
        let clamp = |v: i32, max: u16| v.clamp(0, i32::from(max.saturating_sub(1))) as u16;
        let (row, col) = (clamp(row, pane.rows), clamp(col, pane.cols));
        self.send(GuiAction::Pointer {
            target,
            row,
            col,
            button,
            kind,
            modifiers: Default::default(),
        });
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
        let (cols, rows) = super::bridge::viewport(&frame, area, cell);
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
        assert!(app.key("\n", false, false, false, false));
        assert!(
            !app.key("a", false, false, false, false),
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

    /// The view's focus fallback forwards every key as text. A key identity (an arrow, an
    /// F-key) must become the key, not bytes pasted into the PTY.
    #[test]
    fn fallback_text_encodes_key_identities_as_keys() {
        let (mut app, sent) = app();
        let up: String = char::from(slint::platform::Key::UpArrow).into();
        app.text(&up);
        app.text("\t");
        app.text("注");
        let sent = sent.lock().unwrap();
        assert!(
            matches!(&sent[0], GuiAction::Key { key, .. } if *key == crate::desktop_protocol::TerminalKey::Up),
            "an arrow key must be forwarded as a key: {:?}",
            sent[0]
        );
        assert!(
            matches!(&sent[1], GuiAction::Key { key, .. } if *key == crate::desktop_protocol::TerminalKey::Tab),
            "Tab must be forwarded as a key"
        );
        assert!(
            matches!(&sent[2], GuiAction::TextCommit { text, .. } if text == "注"),
            "composed text must still commit as text"
        );
    }

    #[test]
    fn pointer_is_dropped_without_mouse_protocol() {
        let (mut app, sent) = app();
        app.pointer(1, 2, 3, "left", "press");
        assert!(sent.lock().unwrap().is_empty());
    }
}
