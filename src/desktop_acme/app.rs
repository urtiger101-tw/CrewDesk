//! Toolkit-neutral controller: turns UI intents into backend actions against the
//! current frame. The AcmeUI host calls these methods; tests drive them directly.
use super::caret::Blink;
use super::input::{self, Clip, KeyEvent, KeyInput};
use super::paste::{self, ClipboardKind, NativePasteKey, PasteOverride, PasteRoute};
use super::selection::Selection;

/// A caret that has not been touched for this long stops blinking: a full CPU repaint
/// every half second is not worth it while nobody is typing.
const BLINK_IDLE: std::time::Duration = std::time::Duration::from_secs(10);
use crate::desktop_model::{
    ConnectionState, DesktopBackend, GuiAction, GuiState, HubRestartStatus, RESIZE_QUEUE_FULL,
    RenameReply,
};
use crate::desktop_protocol::{
    GridTarget, MouseProtocol, PaneGrid, PointerButton, PointerKind, RenameTarget,
};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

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

/// See [`App::visual_state`].
#[derive(Clone, Debug, PartialEq)]
pub(super) struct VisualState {
    selection: Option<Selection>,
    history: HashMap<u64, u32>,
    caret_on: bool,
    caret_running: bool,
    notice: Option<String>,
    copy: bool,
    paste: bool,
}

pub struct App {
    backend: Box<dyn DesktopBackend>,
    pub state: GuiState,
    pub zh: bool,
    /// The status-bar message from this side. An error stays until the user dismisses it
    /// or a newer one replaces it; only [`App::inform`] messages go away by themselves.
    pub local_notice: Option<String>,
    /// `local_notice` while it only informs: the next accepted send clears it.
    notice_info: Option<String>,
    /// The notice the user cleared, so a source that still reports it stays quiet.
    pub dismissed_notice: Option<String>,
    /// Hubs that have been connected since the window opened.
    connected_hubs: std::collections::BTreeSet<String>,
    viewport: Option<(u16, u16)>,
    history: HashMap<u64, u32>,
    /// Last grid epoch and history row count seen per pane, so the local offset can follow
    /// the rows the hub's scroll pin adds as new output pushes rows into history.
    history_seen: HashMap<u64, (u64, u32)>,
    /// The tab or workspace being renamed, as `rename_target` says.
    pub rename_id: Option<u64>,
    rename_target: RenameTarget,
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
    #[cfg(test)]
    viewport_fits: usize,
}

impl App {
    pub fn new(backend: Box<dyn DesktopBackend>, zh: bool) -> Self {
        Self {
            backend,
            state: GuiState::default(),
            zh,
            local_notice: None,
            notice_info: None,
            dismissed_notice: None,
            connected_hubs: Default::default(),
            viewport: None,
            history: HashMap::new(),
            history_seen: HashMap::new(),
            rename_id: None,
            rename_target: RenameTarget::Window,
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
            #[cfg(test)]
            viewport_fits: 0,
        }
    }

    /// Pull a new state if the backend published one. Returns true when the view changed.
    pub fn poll(&mut self) -> bool {
        let Some(state) = self.backend.poll() else {
            return false;
        };
        let previous_frame = self.state.frame.as_ref();
        let next_frame = state.frame.as_ref();
        let scope_changed = self.state.active_hub != state.active_hub
            || previous_frame.map(|f| &f.daemon_epoch) != next_frame.map(|f| &f.daemon_epoch);
        let layout_changed = match (previous_frame, next_frame) {
            (Some(previous), Some(next)) => {
                !Arc::ptr_eq(previous, next)
                    && (previous.active_tab != next.active_tab || previous.layouts != next.layouts)
            }
            (None, Some(_)) => true,
            _ => false,
        };
        if scope_changed {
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
        // The remembered size belongs to one connection and hub. A reconnect or
        // change of hub/epoch must reapply it even when the rectangles look identical.
        let reset_viewport = scope_changed
            || (self.state.connection != ConnectionState::Connected
                && state.connection == ConnectionState::Connected);
        let refit_after_restart = self.state.active_hub == "local"
            && self.state.hub_restart == HubRestartStatus::Restarting
            && state.hub_restart != HubRestartStatus::Restarting;
        if reset_viewport {
            self.viewport = None;
            self.viewport_area = None;
            self.viewport_layout = None;
        }
        // A refused action is reported once and the next frame clears it, so keep it.
        let refused = state.notice.clone().filter(|notice| {
            state.connection == ConnectionState::Connected
                && self.state.notice.as_ref() != Some(notice)
        });
        // A source that moved on may say the same thing again, as news.
        if state.notice != self.state.notice || state.hub_restart != self.state.hub_restart {
            self.dismissed_notice = None;
        }
        self.state = state;
        if self.state.connection == ConnectionState::Connected {
            self.connected_hubs.insert(self.state.active_hub.clone());
        }
        if let (Some(outcome), Some(id)) = (&self.state.rename_outcome, self.rename_id)
            && self.rename_sent
            && outcome.attempt.target == self.rename_target
            && outcome.attempt.id == id
        {
            match &outcome.reply {
                RenameReply::Applied => {
                    self.rename_id = None;
                    self.rename_sent = false;
                    self.rename_error.clear();
                }
                RenameReply::Rejected(e) => self.rename_error = format!("{e:?}"),
                RenameReply::Uncertain => self.rename_error = "uncertain".into(),
            }
        }
        self.take_app_clipboard();
        // Area, font metrics and snap changes refit at their own entry points.
        // Output-only publications do not change any input to the geometry solver.
        if layout_changed || reset_viewport || refit_after_restart {
            self.refit_if_needed();
        }
        if restart_finished {
            self.local_notice = None;
        }
        if refused.is_some() {
            self.local_notice = refused;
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

    /// The active hub was connected and is not any more, as opposed to not yet.
    pub fn connection_lost(&self) -> bool {
        self.connected_hubs.contains(&self.state.active_hub)
            && match self.state.connection {
                ConnectionState::Connected => false,
                // A resync keeps its panes on screen; a reconnect starts from nothing.
                ConnectionState::Connecting => self.state.frame.is_none(),
                _ => true,
            }
    }

    fn pane_on_screen(&self, pane_id: u64) -> bool {
        self.state.frame.as_ref().is_some_and(|frame| {
            frame.layouts.iter().any(|rect| {
                rect.pane_id == pane_id && frame.active_tab.is_none_or(|tab| rect.tab_id == tab)
            })
        })
    }

    /// Everything a terminal key can change on screen locally; compared before and after a
    /// key to tell whether it needs a repaint of its own (the echo repaints on arrival).
    pub(super) fn visual_state(&self) -> VisualState {
        VisualState {
            selection: self.selection,
            history: self.history.clone(),
            caret_on: self.blink.on(),
            caret_running: self.blink.running(),
            notice: self.local_notice.clone(),
            copy: self.copy_request.is_some(),
            paste: self.paste_request.is_some(),
        }
    }

    /// The timer can change what is drawn only for a visible, live, focused caret.
    fn should_blink(&self) -> bool {
        if self.modal || !self.window_focused || self.last_input.elapsed() >= BLINK_IDLE {
            return false;
        }
        self.state.frame.as_ref().is_some_and(|frame| {
            frame.active_pane.is_some_and(|id| {
                self.pane_on_screen(id)
                    && frame.panes.iter().any(|pane| {
                        pane.pane_id == id
                            && pane.cursor.visible
                            && self.pane_history_offset(pane) == 0
                    })
            })
        })
    }

    /// One caret blink tick from the UI timer. Returns true when a repaint is needed.
    pub fn caret_tick(&mut self) -> bool {
        // Idle or unfocused: stop the phase (steady caret) so the window stops repainting.
        if !self.should_blink() {
            return self.blink.set_running(false);
        }
        self.blink.tick()
    }

    /// Restart the caret's "on" phase after a keystroke or a click.
    pub fn wake_caret(&mut self) -> bool {
        self.last_input = std::time::Instant::now();
        let started = self.sync_caret();
        (self.blink.running() && self.blink.restart()) || started
    }

    /// Start or stop the blink to match focus and cursor visibility.
    pub fn sync_caret(&mut self) -> bool {
        let running = self.should_blink();
        self.blink.set_running(running)
    }

    pub fn send(&mut self, action: GuiAction) {
        // A refusal is already in the notice.
        let _ = self.deliver(action);
    }

    /// Hand `action` to the backend. A refusal becomes the notice and is returned.
    pub fn deliver(&mut self, action: GuiAction) -> Result<(), String> {
        // The daemon returns to live output when it accepts terminal input.
        let input_pane = match &action {
            GuiAction::Key { target, .. }
            | GuiAction::TextCommit { target, .. }
            | GuiAction::Paste { target, .. }
            | GuiAction::Pointer { target, .. } => Some(target.pane_id),
            _ => None,
        };
        if let Err(error) = self.backend.send(action) {
            // A full resize queue only means "later": the next accepted send clears it.
            if error == RESIZE_QUEUE_FULL {
                self.inform(error.clone());
            } else {
                self.local_notice = Some(error.clone());
            }
            return Err(error);
        }
        self.clear_info();
        if let Some(pane_id) = input_pane
            && self.history.remove(&pane_id).is_some()
        {
            self.sync_caret();
        }
        Ok(())
    }

    /// Show a message that needs no answer. An unread error keeps its place.
    pub fn inform(&mut self, text: String) {
        if self.local_notice.is_none() || self.local_notice == self.notice_info {
            self.notice_info = Some(text.clone());
            self.local_notice = Some(text);
        }
    }

    /// Remove an informational message; an error stays.
    pub(super) fn clear_info(&mut self) {
        if let Some(info) = self.notice_info.take()
            && self.local_notice.as_ref() == Some(&info)
        {
            self.local_notice = None;
        }
    }

    /// The user read `shown` and cleared it. A newer message is left alone.
    pub fn dismiss_notice(&mut self, shown: &str) {
        if self.local_notice.as_deref() == Some(shown) {
            self.local_notice = None;
            self.notice_info = None;
        }
        self.dismissed_notice = Some(shown.to_owned());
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
            self.inform(if self.zh {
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
        self.clear_info();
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
                let sent = self.deliver(GuiAction::Key {
                    target,
                    key: crate::desktop_protocol::TerminalKey::Character('v'),
                    modifiers: crate::desktop_protocol::KeyModifiers {
                        control: key == NativePasteKey::CtrlV,
                        alt: key == NativePasteKey::AltV,
                        shift: false,
                    },
                    repeat: false,
                });
                if sent.is_ok() {
                    self.inform(notice);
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
                let sent = self.deliver(GuiAction::Paste {
                    target,
                    text: format!("{text} "),
                });
                self.wake_caret();
                sent.is_ok()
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
        self.state
            .frame
            .as_ref()
            .and_then(|frame| frame.panes.iter().find(|p| p.pane_id == pane_id))
            .map_or(0, |pane| self.pane_history_offset(pane))
    }

    fn pane_history_offset(&self, pane: &PaneGrid) -> u32 {
        if pane.modes.alternate_screen {
            return 0;
        }
        self.history
            .get(&pane.pane_id)
            .copied()
            .unwrap_or(0)
            .min(pane.history.available_rows)
    }

    /// Absolute scrollback navigation, including when the application captures the wheel.
    /// The return value reports whether the offset, selection or status notice changed.
    pub(super) fn scroll_to(&mut self, pane_id: u64, offset: u32) -> bool {
        let Some((target, pane)) = self.pane(pane_id) else {
            return false;
        };
        if pane.modes.alternate_screen {
            return false;
        }
        let next = offset.min(pane.history.available_rows);
        if next == self.pane_history_offset(pane) {
            return false;
        }
        let previous_notice = self.local_notice.clone();
        let sent = self.deliver(GuiAction::History {
            target,
            offset: next,
        });
        if sent.is_err() {
            return self.local_notice != previous_notice;
        }
        self.history.insert(pane_id, next);
        self.selection = None;
        self.sync_caret();
        true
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
        // A minimized window has an empty client area. Sizing the PTYs for it would shrink
        // every pane to the minimum and grow it back on restore; a shell waiting at a prompt
        // (PSReadLine 2.0 in Windows PowerShell) then echoes typed text at a stale row. Keep
        // the last real size until the window has room again.
        if width < 1.0 || height < 1.0 {
            return;
        }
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
            (self.area, self.cell, self.state.frame.as_deref())
        else {
            return false;
        };
        #[cfg(test)]
        {
            self.viewport_fits += 1;
        }
        let layout_key = tab_pane_key(frame);
        let area_or_layout_changed =
            self.viewport_area != Some(area) || self.viewport_layout.as_ref() != Some(&layout_key);
        let candidate = super::view::viewport(frame, area, cell, self.snap);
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
        let title = tab.title.clone();
        self.start_rename(RenameTarget::Window, tab_id);
        Some(title)
    }

    pub fn begin_rename_workspace(&mut self, workspace_id: u64) -> Option<String> {
        let frame = self.state.frame.as_ref()?;
        let mut workspaces = frame.workspaces.iter();
        let found = workspaces.find(|w| w.workspace_id == workspace_id)?;
        let name = found.name.clone();
        self.start_rename(RenameTarget::Session, workspace_id);
        Some(name)
    }

    fn start_rename(&mut self, target: RenameTarget, id: u64) {
        self.rename_target = target;
        self.rename_id = Some(id);
        self.rename_sent = false;
        self.rename_error.clear();
    }

    pub fn submit_rename(&mut self, name: &str) {
        let Some(id) = self.rename_id else {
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
        let name = name.to_owned();
        let sent = self.deliver(match self.rename_target {
            RenameTarget::Window => GuiAction::RenameTab { tab_id: id, name },
            RenameTarget::Session => GuiAction::RenameWorkspace {
                workspace_id: id,
                name,
            },
        });
        self.rename_sent = sent.is_ok();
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
mod tests;
