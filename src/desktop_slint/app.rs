//! Toolkit-neutral controller: turns UI intents into backend actions against the
//! current frame. Slint callbacks call these methods; tests drive them directly.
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
        true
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
        true
    }

    /// Committed text from the IME field. Multi-line or long text is treated as a paste.
    pub fn text(&mut self, text: &str) {
        let Some(target) = self.active() else { return };
        let text = text.to_string();
        let paste = text.contains(['\n', '\r']) || text.chars().count() > 32;
        self.send(if paste {
            GuiAction::Paste { target, text }
        } else {
            GuiAction::TextCommit { target, text }
        });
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

    #[test]
    fn pointer_is_dropped_without_mouse_protocol() {
        let (mut app, sent) = app();
        app.pointer(1, 2, 3, "left", "press");
        assert!(sent.lock().unwrap().is_empty());
    }
}
