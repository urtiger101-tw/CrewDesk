//! Toolkit-neutral controller: turns UI intents into backend actions against the
//! current frame. The AcmeUI host calls these methods; tests drive them directly.
use super::caret::Blink;
use super::input::{self, Clip, KeyEvent, KeyInput};
use super::paste::{self, ClipboardKind, NativePasteKey, PasteOverride, PasteRoute};
use super::selection::Selection;

/// A caret that has not been touched for this long stops blinking: a full CPU repaint
/// every half second is not worth it while nobody is typing.
const BLINK_IDLE: std::time::Duration = std::time::Duration::from_secs(10);
use crate::desktop_model::{DesktopBackend, GuiAction, GuiState, HubRestartStatus, RenameReply};
use crate::desktop_protocol::{
    GridTarget, MouseProtocol, PaneGrid, PointerButton, PointerKind, RenameTarget,
};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// A clipboard read the UI must perform; the controller cannot touch the clipboard itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteRequest {
    /// Paste clipboard text to the pane that requested it.
    Text(GridTarget),
    /// Resolve the canonical occupant through the existing API off the UI thread.
    Agent(GridTarget, ClipboardKind),
    /// Read copied files or save an image off-thread, then paste their quoted paths here.
    Paths(GridTarget, String),
}

pub struct App {
    backend: Box<dyn DesktopBackend>,
    pub state: GuiState,
    pub zh: bool,
    pub local_notice: Option<String>,
    viewport: Option<(u16, u16)>,
    history: HashMap<u64, u32>,
    /// Last grid epoch and history row count seen per pane, so the local offset can follow
    /// the rows the hub's scroll pin adds as new output pushes rows into history.
    history_seen: HashMap<u64, (u64, u32)>,
    pub rename_tab: Option<u64>,
    pub rename_error: String,
    /// The open rename prompt has sent its request, so a backend outcome can answer it. The
    /// backend keeps the last outcome until the next send, so an earlier one must not settle
    /// a prompt that was just reopened.
    rename_sent: bool,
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
    /// Whether the clipboard holds files or an image; replaced in tests so the host clipboard
    /// cannot change their outcome.
    pub clipboard_probe: fn() -> ClipboardKind,
    /// Config-only native/path overrides; no GUI control changes this map.
    pub paste_overrides: BTreeMap<String, PasteOverride>,
    /// A button press forwarded to a mouse-aware app: (pane, button, last reported cell).
    /// Drag motion is reported to the app until the release, as xterm and Windows Terminal do.
    mouse_drag: Option<(u64, PointerButton, (u16, u16))>,
    /// Last hover cell reported to an any-motion (1003) app, so a still pointer sends nothing.
    mouse_hover: Option<(u64, (u16, u16))>,
    /// A left press that started a local selection in this pane. Its release finishes
    /// the selection locally even if Shift or the app's mouse mode changed meanwhile.
    local_drag: Option<u64>,
    /// `seq` of the last app clipboard copy this UI handled.
    /// Last handled sequence per hub and daemon, including while another hub is active.
    app_clipboard_sequences: HashMap<(String, String), u64>,
    app_clipboard_scope: Option<(String, String)>,
    /// Snap (magnetic) pane mode: frames touch, with no empty strip between panes.
    pub snap: bool,
    /// The pane area for which the viewport was last requested.
    viewport_area: Option<(f32, f32)>,
    /// The active tab and pane set for which the viewport was last requested.
    viewport_layout: Option<(Option<u64>, Vec<u64>)>,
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
            history_seen: HashMap::new(),
            rename_tab: None,
            rename_error: String::new(),
            rename_sent: false,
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
            clipboard_probe: crate::clipboard::paste_kind,
            paste_overrides: BTreeMap::new(),
            mouse_drag: None,
            mouse_hover: None,
            local_drag: None,
            app_clipboard_sequences: HashMap::new(),
            app_clipboard_scope: None,
            snap: true,
            viewport_area: None,
            viewport_layout: None,
        }
    }

    /// Pull a new state if the backend published one. Returns true when the view changed.
    pub fn poll(&mut self) -> bool {
        let Some(state) = self.backend.poll() else {
            return false;
        };
        if self.state.active_hub != state.active_hub
            || self.state.frame.as_ref().map(|f| &f.daemon_epoch)
                != state.frame.as_ref().map(|f| &f.daemon_epoch)
        {
            self.history.clear();
            self.history_seen.clear();
            self.selection = None;
            self.local_drag = None;
            self.mouse_drag = None;
            self.mouse_hover = None;
        }
        if let Some(frame) = &state.frame {
            let scope = (state.active_hub.clone(), frame.daemon_epoch.clone());
            self.app_clipboard_scope = Some(scope);
            self.pin_history(frame);
            self.history.retain(|id, offset| {
                let Some(pane) = frame.panes.iter().find(|p| p.pane_id == *id) else {
                    // Frames contain only visible panes; other tabs keep their scroll.
                    return true;
                };
                if pane.modes.alternate_screen {
                    return true;
                }
                *offset = (*offset).min(pane.history.available_rows);
                *offset > 0
            });
        }
        let restart_finished = state.hub_restart != self.state.hub_restart
            && matches!(
                state.hub_restart,
                HubRestartStatus::Completed | HubRestartStatus::Failed(_)
            );
        self.state = state;
        if let (Some(outcome), Some(tab)) = (&self.state.rename_outcome, self.rename_tab)
            && self.rename_sent
            && outcome.attempt.target == RenameTarget::Window
            && outcome.attempt.id == tab
        {
            match &outcome.reply {
                RenameReply::Applied => {
                    self.rename_tab = None;
                    self.rename_sent = false;
                    self.rename_error.clear();
                }
                RenameReply::Rejected(e) => self.rename_error = format!("{e:?}"),
                RenameReply::Uncertain => self.rename_error = "uncertain".into(),
            }
        }
        self.take_app_clipboard();
        // A new frame can change the layout, so re-derive the viewport before painting.
        self.refit_if_needed();
        if restart_finished {
            self.local_notice = None;
        }
        // Focus can arrive or leave with a frame; keep the caret phase in step.
        self.sync_caret();
        true
    }

    /// An app copied text with OSC 52. Like Windows Terminal, only a focused window may
    /// change the clipboard, and only for a pane that is on screen; anything else is
    /// dropped, never queued for later.
    fn take_app_clipboard(&mut self) {
        let Some(copy) = self.state.app_clipboard.clone() else {
            return;
        };
        let Some(scope) = self
            .app_clipboard_scope
            .as_ref()
            .filter(|(hub, _)| hub == &self.state.active_hub)
        else {
            return;
        };
        if self.app_clipboard_sequences.get(scope) == Some(&copy.seq) {
            return;
        }
        self.app_clipboard_sequences.insert(scope.clone(), copy.seq);
        if self.window_focused && self.pane_on_screen(copy.pane_id) {
            self.copy_request = Some(copy.text.clone());
        }
    }

    fn pane_on_screen(&self, pane_id: u64) -> bool {
        self.state.frame.as_ref().is_some_and(|frame| {
            frame.layouts.iter().any(|rect| {
                rect.pane_id == pane_id && frame.active_tab.is_none_or(|tab| rect.tab_id == tab)
            })
        })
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
        // The daemon returns to live output when it accepts terminal input.
        let input_pane = match &action {
            GuiAction::Key { target, .. }
            | GuiAction::TextCommit { target, .. }
            | GuiAction::Paste { target, .. }
            | GuiAction::Pointer { target, .. } => Some(target.pane_id),
            _ => None,
        };
        self.local_notice = self.backend.send(action).err();
        if self.local_notice.is_none()
            && let Some(pane_id) = input_pane
        {
            self.history.remove(&pane_id);
        }
    }

    pub(super) fn pane(&self, pane_id: u64) -> Option<(GridTarget, &PaneGrid)> {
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

    /// An IME composition opened (`true`) or closed in the active pane. The daemon holds
    /// AutoFocus while it is open, so the pane is not switched away mid-word.
    pub fn composition(&mut self, active: bool) {
        if let Some(target) = self.active() {
            self.send(GuiAction::Composition { target, active });
        }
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

    /// Finish text paste without arming the next typed character on an empty clipboard.
    pub fn paste_finished(&mut self, pasted: bool) {
        self.paste_armed = false;
        if !pasted {
            self.local_notice = Some(if self.zh {
                "剪貼簿沒有可貼上的文字、圖片或檔案".into()
            } else {
                "No text, image or files could be read from the clipboard".into()
            });
        }
    }

    /// The text read is on the clipboard worker, which sends its text as a paste itself:
    /// the next committed text is typing again.
    pub fn paste_queued(&mut self) {
        self.paste_armed = false;
    }

    /// A clipboard text read finished after its pane went away: drop it quietly.
    pub fn paste_cancelled(&mut self) {
        self.paste_armed = false;
    }

    /// The pane `target` names is still in the current frame of the same daemon, so a
    /// paste that resolved late still has somewhere to go.
    pub fn target_live(&self, target: &GridTarget) -> bool {
        self.pane(target.pane_id)
            .is_some_and(|(current, _)| current.daemon_epoch == target.daemon_epoch)
    }

    /// A local mouse selection is being dragged out.
    pub fn selecting(&self) -> bool {
        self.selection.as_ref().is_some_and(|sel| sel.dragging)
    }

    /// Text stays local; other formats need the exact pane's canonical occupant.
    pub fn request_paste(&mut self, target: GridTarget) {
        self.selection = None;
        self.local_notice = None;
        self.paste_armed = false;
        let kind = (self.clipboard_probe)();
        if kind == ClipboardKind::Text {
            self.paste_request = Some(PasteRequest::Text(target));
            self.paste_armed = true;
        } else {
            self.paste_request = Some(PasteRequest::Agent(target, kind));
        }
    }

    pub fn paste_agent_ready(
        &mut self,
        target: GridTarget,
        kind: ClipboardKind,
        result: Result<Option<String>, String>,
    ) {
        let (agent, lookup_error) = match result {
            Ok(agent) => (agent, None),
            Err(error) => (
                None,
                Some(error.split_whitespace().collect::<Vec<_>>().join(" ")),
            ),
        };
        let agent = agent.as_deref();
        let route = paste::route(kind, agent, &self.paste_overrides);
        let profile = paste::profile(agent);
        let name = profile.map_or(
            agent.unwrap_or(if self.zh { "終端機" } else { "shell" }),
            |profile| profile.display_name,
        );
        let content = match (kind, self.zh) {
            (ClipboardKind::Image, true) => "圖片",
            (ClipboardKind::Files, true) => "檔案",
            (ClipboardKind::Image, false) => "image",
            (ClipboardKind::Files, false) => "files",
            (ClipboardKind::Text, _) => "text",
        };
        match route {
            PasteRoute::Text => {
                self.paste_request = Some(PasteRequest::Text(target));
                self.paste_armed = true;
            }
            PasteRoute::Path => {
                let method = if self.zh { "路徑" } else { "path" };
                let notice = match lookup_error {
                    Some(error) => format!("{content} → {name} ({method}; agent: {error})"),
                    None => format!("{content} → {name} ({method})"),
                };
                self.paste_request = Some(PasteRequest::Paths(target, notice));
            }
            PasteRoute::Raw(key) => {
                let notice = format!("{content} → {name} ({})", key.shortcut());
                self.paste_request = None;
                self.send(GuiAction::Key {
                    target,
                    key: crate::desktop_protocol::TerminalKey::Character('v'),
                    modifiers: crate::desktop_protocol::KeyModifiers {
                        control: key == NativePasteKey::CtrlV,
                        alt: key == NativePasteKey::AltV,
                        shift: false,
                    },
                    repeat: false,
                });
                if self.local_notice.is_none() {
                    self.local_notice = Some(notice);
                }
                self.wake_caret();
            }
        }
    }

    /// The clipboard read requested by [`PasteRequest::Paths`] finished.
    pub fn paths_ready(
        &mut self,
        target: GridTarget,
        result: Result<Option<Vec<PathBuf>>, String>,
    ) -> bool {
        match result {
            Ok(Some(paths)) if !paths.is_empty() => {
                let text = paths
                    .iter()
                    .map(|path| {
                        let path = path.to_string_lossy();
                        quote_path(&crate::api::display_cwd(&path).replace('\\', "/"))
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                self.send(GuiAction::Paste {
                    target,
                    text: format!("{text} "),
                });
                self.wake_caret();
                self.local_notice.is_none()
            }
            // The clipboard changed between the probe and read: try its current text.
            Ok(_) => {
                self.paste_request = Some(PasteRequest::Text(target));
                self.paste_armed = true;
                false
            }
            Err(error) => {
                let error = error.split_whitespace().collect::<Vec<_>>().join(" ");
                self.local_notice = Some(if self.zh {
                    format!("貼上剪貼簿圖片或檔案失敗：{error}")
                } else {
                    format!("Clipboard image or file paste failed: {error}")
                });
                false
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
        // The press decides who owns the gesture. A release always goes to the owner,
        // even if Shift changed or the app switched mouse modes mid-drag.
        let releasing = kind != "press";
        let app_owns_release =
            releasing && self.mouse_drag.is_some_and(|(drag, ..)| drag == pane_id);
        let local_owns_release = releasing && button == "left" && self.local_drag == Some(pane_id);
        if local_owns_release
            || (!app_owns_release && (pane.modes.mouse_protocol == MouseProtocol::None || shift))
        {
            return match (button, kind) {
                ("left", "press") => {
                    self.selection = Some(match clicks {
                        2 => Selection::word(pane, pane_id, cell),
                        n if n >= 3 => Selection::line(pane, pane_id, cell.0),
                        _ => Selection::start(pane_id, cell),
                    });
                    // A release lost outside the window must not leave a stale app drag.
                    self.mouse_drag = None;
                    self.local_drag = Some(pane_id);
                    true
                }
                ("left", _) => {
                    self.local_drag = None;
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
                    self.mouse_drag = None;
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
        let motion = Self::reports_motion(pane.modes.mouse_protocol);
        // The app has now seen the pointer at this cell; hover dedupe must start here.
        self.mouse_hover = Some((pane_id, cell));
        let kind = if kind == "press" {
            self.mouse_drag = Some((pane_id, button, cell));
            self.local_drag = None;
            PointerKind::Press
        } else {
            // A fast drag can end on a cell the app never heard about; report it first
            // so the app's selection ends where the button was released.
            if let Some((drag_pane, drag_button, last)) = self.mouse_drag.take()
                && drag_pane == pane_id
                && last != cell
                && motion
            {
                self.send_motion(target.clone(), cell, drag_button);
            }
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

    /// Pointer motion while a button is down: report the drag to a mouse-aware app that
    /// asked for motion (1002/1003), so its own selection works; otherwise extend the
    /// local drag selection.
    pub fn pointer_move(&mut self, pane_id: u64, row: i32, col: i32) -> bool {
        let Some((target, pane)) = self.pane(pane_id) else {
            return false;
        };
        let cell = Self::cell_of(pane, row, col);
        if let Some((drag_pane, button, last)) = self.mouse_drag
            && drag_pane == pane_id
        {
            if last != cell && Self::reports_motion(pane.modes.mouse_protocol) {
                self.mouse_drag = Some((pane_id, button, cell));
                self.mouse_hover = Some((pane_id, cell));
                self.send_motion(target, cell, button);
            }
            return false;
        }
        match self.selection.as_mut() {
            Some(sel) if sel.dragging && sel.pane_id == pane_id && sel.head != cell => {
                sel.head = cell;
                true
            }
            _ => false,
        }
    }

    /// Pointer motion with no button down: only any-motion (1003) apps want hover.
    pub fn pointer_hover(&mut self, pane_id: u64, row: i32, col: i32) {
        let Some((target, pane)) = self.pane(pane_id) else {
            return;
        };
        if pane.modes.mouse_protocol != MouseProtocol::AnyMotion {
            self.mouse_hover = None;
            return;
        }
        let cell = Self::cell_of(pane, row, col);
        if self.mouse_hover == Some((pane_id, cell)) {
            return;
        }
        self.mouse_hover = Some((pane_id, cell));
        self.send_motion(target, cell, PointerButton::None);
    }

    fn reports_motion(protocol: MouseProtocol) -> bool {
        matches!(
            protocol,
            MouseProtocol::ButtonMotion | MouseProtocol::AnyMotion
        )
    }

    fn send_motion(&mut self, target: GridTarget, (row, col): (u16, u16), button: PointerButton) {
        self.send(GuiAction::Pointer {
            target,
            row,
            col,
            button,
            kind: PointerKind::Move,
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
        let current = self.history_offset(pane_id);
        let next = if lines > 0 {
            current.saturating_add(lines as u32).min(max)
        } else {
            current.saturating_sub(lines.unsigned_abs())
        };
        self.scroll_to(pane_id, next);
    }

    /// The hub counts the history offset in rows above the live screen and pins it: while a
    /// pane's grid epoch is unchanged, it grows the offset by the rows new output pushed
    /// into history, in the same frame that brings them, so a scrolled-back view stays on
    /// its content. Mirror that here so the scrollbar and wheel math use the offset the hub
    /// shows. Nothing is sent: re-sending would re-anchor the hub's pin one frame late.
    ///
    /// A live view (offset 0) stays live. A new grid epoch (reset, resize or alternate
    /// screen switch) is not growth, so only the cap applies, as on the hub. The history
    /// epoch is not the reference: it advances with every output. Once the hub's scrollback
    /// is full, `available_rows` stops growing while old rows are dropped, so the content
    /// still shifts; neither side can see that from the row count.
    fn pin_history(&mut self, frame: &crate::desktop_protocol::GridFrame) {
        // Frames list only visible panes. A pane on a hidden tab (or zoomed away) that is
        // scrolled back keeps its baseline, like its offset in `history` and its pin on the
        // hub, so the growth while it was hidden is applied when it shows again.
        let history = &self.history;
        self.history_seen.retain(|id, _| {
            history.contains_key(id)
                || frame.panes.iter().any(|p| p.pane_id == *id)
                || frame.layouts.iter().any(|r| r.pane_id == *id)
                || frame.pane_metadata.iter().any(|m| m.pane_id == *id)
        });
        for pane in &frame.panes {
            if pane.modes.alternate_screen {
                self.history_seen.remove(&pane.pane_id);
                continue;
            }
            let rows = pane.history.available_rows;
            let before = self
                .history_seen
                .insert(pane.pane_id, (pane.grid_epoch, rows));
            let Some((_, before)) = before.filter(|(grid, _)| *grid == pane.grid_epoch) else {
                continue;
            };
            let grown = rows.saturating_sub(before);
            if let Some(offset) = self.history.get_mut(&pane.pane_id)
                && *offset != 0
            {
                *offset = offset.saturating_add(grown).min(rows);
            }
        }
    }

    pub(super) fn history_offset(&self, pane_id: u64) -> u32 {
        self.pane(pane_id).map_or(0, |(_, pane)| {
            if pane.modes.alternate_screen {
                return 0;
            }
            self.history
                .get(&pane_id)
                .copied()
                .unwrap_or(0)
                .min(pane.history.available_rows)
        })
    }

    /// Absolute scrollback navigation, including when the application captures the wheel.
    pub(super) fn scroll_to(&mut self, pane_id: u64, offset: u32) {
        let Some((target, pane)) = self.pane(pane_id) else {
            return;
        };
        if pane.modes.alternate_screen {
            return;
        }
        let next = offset.min(pane.history.available_rows);
        if next == self.history_offset(pane_id) {
            return;
        }
        self.send(GuiAction::History {
            target,
            offset: next,
        });
        if self.local_notice.is_none() {
            self.history.insert(pane_id, next);
            self.selection = None;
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
        self.viewport_area = None;
        self.viewport_layout = None;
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
        if self.state.active_hub == "local"
            && self.state.hub_restart == HubRestartStatus::Restarting
        {
            return false;
        }
        let (Some(area), Some(cell), Some(frame)) =
            (self.area, self.cell, self.state.frame.clone())
        else {
            return false;
        };
        let layout_key = tab_pane_key(&frame);
        let area_or_layout_changed =
            self.viewport_area != Some(area) || self.viewport_layout.as_ref() != Some(&layout_key);
        let candidate = super::view::viewport(&frame, area, cell, self.snap);
        let Some(target) = next_viewport(self.viewport, candidate, area_or_layout_changed) else {
            return false;
        };
        self.viewport_area = Some(area);
        self.viewport_layout = Some(layout_key);
        let changed = self.viewport != Some(target);
        self.viewport(i32::from(target.0), i32::from(target.1));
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
        self.rename_sent = false;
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
        self.rename_sent = self.local_notice.is_none();
    }
}

/// Quote one pasted path for PowerShell. PowerShell also treats U+201C/201D/201E as double
/// quotes, so a path containing them (or `$` / a backtick) uses the literal single-quote
/// form, where `'` and its typographic look-alikes are doubled.
fn quote_path(path: &str) -> String {
    const DOUBLE_LOOKALIKES: [char; 3] = ['\u{201C}', '\u{201D}', '\u{201E}'];
    const SINGLE_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];
    if path.contains(['$', '`']) || path.contains(DOUBLE_LOOKALIKES) {
        let mut out = String::with_capacity(path.len() + 2);
        out.push('\'');
        for c in path.chars() {
            out.push(c);
            if SINGLE_QUOTES.contains(&c) {
                out.push(c);
            }
        }
        out.push('\'');
        out
    } else {
        format!("\"{path}\"")
    }
}

/// Key identifying the active tab and its sorted set of panes.
pub fn tab_pane_key(frame: &crate::desktop_protocol::GridFrame) -> (Option<u64>, Vec<u64>) {
    let mut panes: Vec<u64> = frame
        .layouts
        .iter()
        .filter(|rect| frame.active_tab.is_none_or(|t| rect.tab_id == t))
        .map(|r| r.pane_id)
        .collect();
    panes.sort_unstable();
    panes.dedup();
    (frame.active_tab, panes)
}

/// Decide whether to request a new viewport given the current size, candidate size,
/// and whether the window area changed since the last request.
///
/// When the area is unchanged, a new viewport is requested only if it is strictly
/// smaller on some axis than the current one (meaning the current layout would overflow),
/// and the new viewport per axis is `min(current, candidate)`. This ensures monotonicity
/// and guaranteed termination without resize cycling.
pub fn next_viewport(
    current: Option<(u16, u16)>,
    candidate: (u16, u16),
    area_changed: bool,
) -> Option<(u16, u16)> {
    match current {
        Some(cur) if !area_changed => {
            if candidate.0 < cur.0 || candidate.1 < cur.1 {
                Some((candidate.0.min(cur.0), candidate.1.min(cur.1)))
            } else {
                None
            }
        }
        _ => Some(candidate),
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(app.rename_tab, Some(tab));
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
        assert_eq!(app.rename_tab, Some(tab));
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
        assert_eq!(app.rename_tab, None);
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
        Arc::make_mut(app.state.frame.as_mut().unwrap()).pane_metadata[0].agent =
            Some("claude".into());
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
                    let candidate =
                        crate::desktop_acme::view::viewport(&dummy_frame, area, cell, snap);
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
                    let candidate =
                        crate::desktop_acme::view::viewport(&dummy_frame, area, cell, snap);
                    assert_eq!(
                        next_viewport(Some(fixed), candidate, false),
                        None,
                        "must stay at fixed point for snap={snap}, start={start:?}"
                    );
                }
            }
        }
    }
}
