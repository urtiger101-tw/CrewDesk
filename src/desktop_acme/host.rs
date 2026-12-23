//! The AcmeUI `Application`: owns the controller, paints each frame and routes platform
//! events to it. Runs on the UI thread; other threads reach it only through the `Waker`.
mod actions;
mod clipboard;
mod keyboard;
mod layout;
mod pacer;
mod panes;
mod pointer;
mod resize;
mod taskbar;
#[cfg(test)]
mod tests;

use super::agent_session_float;
use super::app::{App, PasteRequest, tab_pane_key};
use super::attention_flash::AttentionFlash;
use super::canvas::{self, Canvas, Direction, Hit, Pointer, UiAction};
use super::chrome;
use super::controller;
use super::drag::HeaderDrag;
use super::frame;
use super::image_float;
use super::input::KeyInput;
use super::lan;
use super::launch;
use super::model::{
    AgentModel, ChromeModel, ContextTarget, Dialog, HostBadge, MenuKind, MenuState, NewTabMenu,
    NodeKey, RecentGroup, RenameField, SidebarMode, TabModel,
};
use super::paint::{Fonts, Painter, TextSpec};
use super::pane_resize::{ResizeDrag, ResizeState};
use super::prefs::{self, Prefs};
use super::shortcuts;
use super::sidebar;
use super::subagent_float;
use super::terminal;
use super::theme;
use super::tree;
use super::view::{self, PaneView};
use crate::desktop_model::{ConnectionState, GuiAction, HubRestartStatus};
use crate::desktop_protocol::{GridTarget, PaneState, TerminalKey};
use acme_core::{PreeditCursor, Scene};
use acme_platform::{
    Application, Clipboard, CursorIcon, FrameContext, PlatformEvent, PlatformKey,
    RenderBackendPreference, Waker, WindowConfig, WindowId, WindowRequest,
};
use acme_theme::Theme;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;

const CARET_PERIOD: Duration = Duration::from_millis(530);
/// Event, frame and clipboard work slower than this is logged (see [`log_slow`]).
const SLOW: Duration = Duration::from_millis(50);
/// Drag-select repaints are coalesced to about 60 Hz: a frame for every mouse message (up
/// to 1000 Hz with some mice) only keeps the UI thread busy.
const DRAG_FRAME: Duration = Duration::from_millis(16);
/// Focus lost at least this long ago restarts the glyph atlas; see `FocusChanged`.
const ATLAS_STALE_AFTER: Duration = Duration::from_secs(2);

/// Log `what` when it has taken at least [`SLOW`] since `start`. Costs one clock read
/// otherwise, and the log writes nowhere unless `CREWDESK_LOG` names a file.
fn log_slow(what: &str, start: Instant) {
    let took = start.elapsed();
    if took >= SLOW {
        crate::log!("desktop: slow {what}: {} ms", took.as_millis());
    }
}

/// Regaining focus after losing it at `unfocused_at` must re-upload every glyph.
fn atlas_stale(unfocused_at: Option<Instant>) -> bool {
    unfocused_at.is_none_or(|at| at.elapsed() >= ATLAS_STALE_AFTER)
}

/// The byte range in `text` of an IME cursor given in grapheme clusters. A reversed
/// selection stays reversed; an index past the end means the end.
fn preedit_bytes(text: &str, cursor: PreeditCursor) -> Option<(usize, usize)> {
    let PreeditCursor::Range { start, end } = cursor else {
        return None;
    };
    let byte = |index: usize| {
        text.grapheme_indices(true)
            .nth(index)
            .map_or(text.len(), |(at, _)| at)
    };
    Some((byte(start), byte(end)))
}

/// A short name for the slow-event log.
fn event_name(event: &PlatformEvent) -> &'static str {
    match event {
        PlatformEvent::Resized { .. } => "event Resized",
        PlatformEvent::Moved { .. } => "event Moved",
        PlatformEvent::MaximizedChanged { .. } => "event MaximizedChanged",
        PlatformEvent::PointerMoved { .. } => "event PointerMoved",
        PlatformEvent::PointerButton { .. } => "event PointerButton",
        PlatformEvent::Scroll { .. } => "event Scroll",
        PlatformEvent::Key { .. } => "event Key",
        PlatformEvent::ImePreedit { .. } => "event ImePreedit",
        PlatformEvent::ImeCommit { .. } => "event ImeCommit",
        PlatformEvent::FocusChanged { .. } => "event FocusChanged",
        _ => "event",
    }
}

enum ClipboardResult {
    Agent(
        GridTarget,
        crate::clipboard::ClipboardKind,
        Result<Option<String>, String>,
    ),
    Paths(GridTarget, String, Result<Option<Vec<PathBuf>>, String>),
    /// The clipboard worker placed the copied text, or could not.
    Copied(Result<(), String>),
    /// The clipboard worker read text for read `id` (see `clipboard::ClipboardWorker`).
    Text(u64, Result<String, String>),
}

/// State shared with other threads: the waker and pending activation.
#[derive(Clone, Default)]
pub struct Remote {
    waker: Arc<Mutex<Option<Waker>>>,
    activate: Arc<AtomicBool>,
}

impl Remote {
    pub fn wake(&self) {
        if let Ok(slot) = self.waker.lock()
            && let Some(waker) = slot.as_ref()
        {
            waker.wake();
        }
    }

    /// Ask the window to come forward (second launch).
    pub fn activate(&self) {
        self.activate.store(true, Ordering::SeqCst);
        self.wake();
    }
}

/// A pointer press waiting for its release.
enum Press {
    Chrome(UiAction),
    /// Pane id and the button name that was pressed.
    Pane(u64, &'static str),
    /// Left press on a pane frame outside its grid: focus, and maybe a drag to move it.
    Header(HeaderDrag),
    /// Captured divider press, independent of later hit-test/daemon frames.
    Resize(ResizeDrag),
    Scrollbar {
        target: GridTarget,
        bar: terminal::Scrollbar,
        grab: f32,
    },
    SubagentMove {
        hub: String,
        key: subagent_float::FloatKey,
        grab: (f32, f32),
    },
    SubagentScroll {
        hub: String,
        key: subagent_float::FloatKey,
        bar: terminal::Scrollbar,
        grab: f32,
    },
    /// Left press on the titlebar's drag area: a click (maximize on double click) or, once
    /// the pointer travels past the threshold, a window move.
    Caption(frame::TitlePress),
}

pub struct Host {
    app: App,
    painter: Painter,
    theme: Theme,
    remote: Remote,
    config: WindowConfig,
    window: Option<WindowId>,
    size: (f32, f32),
    pointer: Pointer,
    cursor: CursorIcon,
    shift: bool,
    /// Enter went to a menu or dialog and has not been released, so its repeats are dead.
    enter_held: bool,
    /// The dialog button that Enter and Space press; `None` in a text field.
    dialog_focus: Option<UiAction>,
    /// How far a dialog that is only text (the full notice, About) is scrolled.
    dialog_scroll: f32,
    hits: Vec<Hit>,
    /// Grid rects of the panes painted last frame, for pointer -> cell mapping.
    bodies: Vec<(u64, [f32; 4])>,
    /// Sidebar scroll areas painted last frame; the wheel scrolls the one it is over.
    sidebar: Option<sidebar::SidebarMetrics>,
    press: Option<Press>,
    pane_resize: ResizeState,
    last_tab_click: Option<(u64, Instant)>,
    sidebar_mode: SidebarMode,
    /// The user opened the sidebar in a window too narrow to keep it open by itself.
    sidebar_peek: bool,
    dialog: Dialog,
    /// Bumped whenever a different dialog (or none) opens, so a late clipboard read for a
    /// closed dialog never reaches a reopened one of the same kind.
    dialog_generation: u64,
    lan_jobs: lan::Jobs,
    preedit: String,
    /// The IME's cursor inside `preedit` (byte range), for the focused pane.
    preedit_cursor: Option<(usize, usize)>,
    ime_rect: Option<[f32; 4]>,
    recent_scroll: f32,
    tree_scroll: f32,
    /// Fractional wheel lines not yet scrolled (a notch is 32 px = 3 lines).
    wheel_carry: f32,
    agent_scroll: f32,
    recent_collapsed: bool,
    /// Workspaces start collapsed; tabs/recent groups retain their existing defaults.
    expanded_workspaces: BTreeSet<u64>,
    collapsed: BTreeSet<NodeKey>,
    /// Local observations, scoped to this daemon epoch and currently visible agents.
    agent_observations: (Option<String>, BTreeMap<u64, (PaneState, Instant)>),
    last_agent_tick: Instant,
    /// Row runs of the previous frame, reused for rows that did not change.
    run_cache: view::RunCache,
    /// Where preferences are saved; `None` when the CrewDesk home is unavailable.
    prefs_path: Option<PathBuf>,
    /// The user picked the language (saved prefs or the toggle); otherwise it follows
    /// the system and is not written to the preferences file.
    zh_chosen: bool,
    requests: Vec<WindowRequest>,
    /// The FIFO clipboard worker; the UI thread never opens the clipboard itself.
    clipboard: clipboard::ClipboardWorker,
    clipboard_paths: (Sender<ClipboardResult>, Receiver<ClipboardResult>),
    clipboard_reader: fn() -> Result<Option<Vec<PathBuf>>, String>,
    /// The window is maximized, as last reported by `PlatformEvent::MaximizedChanged`.
    maximized: bool,
    /// The open `▾` new-tab menu or `⋯` overflow menu, with its keyboard selection.
    menu: Option<MenuState>,
    /// Recent titlebar clicks, for double-click to maximize.
    title_clicks: frame::TitleClicks,
    /// CrewDesk owns the caption and resize edges (true on Windows, `custom_caption`).
    own_caption: bool,
    floats: subagent_float::Floats,
    agent_cards: agent_session_float::Cards,
    image_floats: image_float::ImageFloats,
    controller_jobs: controller::Jobs,
    /// The controller dialog's state while it is closed; a run continues behind it.
    controller_panel: Option<Box<controller::Panel>>,
    launches: launch::Launches,
    /// When the window last lost keyboard focus; decides whether regaining it resets the
    /// glyph atlas.
    unfocused_at: Option<Instant>,
    /// When the last frame was built, for coalescing drag-select repaints.
    last_frame: Option<Instant>,
    /// A repaint was skipped to coalesce motion; `pacer` wakes the loop to paint it.
    redraw_deferred: bool,
    pacer: pacer::Pacer,
    attention_flash: AttentionFlash,
    taskbar: taskbar::Taskbar,
}

impl Host {
    pub fn new(app: App, remote: Remote, config: WindowConfig) -> Self {
        let zh = app.zh;
        Self {
            app,
            painter: Painter::new(Fonts::platform(zh)),
            theme: theme::theme(),
            remote,
            config,
            window: None,
            size: (0.0, 0.0),
            pointer: Pointer::default(),
            cursor: CursorIcon::Default,
            shift: false,
            enter_held: false,
            dialog_focus: None,
            dialog_scroll: 0.0,
            hits: Vec::new(),
            bodies: Vec::new(),
            sidebar: None,
            press: None,
            pane_resize: ResizeState::default(),
            last_tab_click: None,
            sidebar_mode: SidebarMode::Expanded,
            sidebar_peek: false,
            dialog: Dialog::None,
            dialog_generation: 0,
            lan_jobs: lan::Jobs::default(),
            preedit: String::new(),
            preedit_cursor: None,
            ime_rect: None,
            recent_scroll: 0.0,
            tree_scroll: 0.0,
            wheel_carry: 0.0,
            agent_scroll: 0.0,
            recent_collapsed: false,
            expanded_workspaces: BTreeSet::new(),
            collapsed: BTreeSet::new(),
            agent_observations: (None, BTreeMap::new()),
            last_agent_tick: Instant::now(),
            run_cache: view::RunCache::default(),
            prefs_path: None,
            zh_chosen: false,
            requests: Vec::new(),
            clipboard: clipboard::ClipboardWorker::platform(),
            clipboard_paths: channel(),
            clipboard_reader: || crate::clipboard::read_paths().map_err(|e| format!("{e:#}")),
            maximized: false,
            menu: None,
            title_clicks: frame::TitleClicks::default(),
            own_caption: cfg!(windows),
            floats: subagent_float::Floats::default(),
            agent_cards: agent_session_float::Cards::default(),
            image_floats: image_float::ImageFloats::default(),
            controller_jobs: controller::Jobs::default(),
            controller_panel: None,
            launches: launch::Launches::default(),
            unfocused_at: None,
            last_frame: None,
            redraw_deferred: false,
            pacer: pacer::Pacer::default(),
            attention_flash: AttentionFlash::default(),
            taskbar: taskbar::Taskbar::default(),
        }
    }

    /// Repaint at `at` rather than now. False (repaint now) when no wake can be scheduled.
    fn schedule_frame(&mut self, at: Instant) -> bool {
        if self.redraw_deferred || self.pacer.wake_at(at, &self.remote) {
            self.redraw_deferred = true;
            return true;
        }
        false
    }

    /// Drag-select motion repaints at most every [`DRAG_FRAME`]; the selection itself is
    /// updated on every move, and a deferred repaint follows within one frame interval.
    fn defer_drag_redraw(&mut self) -> bool {
        if !self.app.selecting() {
            return false;
        }
        match self.last_frame.map(|at| at + DRAG_FRAME) {
            Some(next) if Instant::now() < next => self.schedule_frame(next),
            _ => false,
        }
    }
}

/// Actions that leave an open popup menu open: its own toggles and its rows.
fn keeps_menu_open(action: &UiAction) -> bool {
    matches!(
        action,
        UiAction::ToggleNewTabMenu
            | UiAction::ToggleOverflowMenu
            | UiAction::NewTabFrom(_)
            | UiAction::SelectMenuItem(_)
    )
}

fn offset(r: [f32; 4], (x, y): (f32, f32)) -> [f32; 4] {
    [r[0] + x, r[1] + y, r[2], r[3]]
}

/// Edit the rename field. The caret is a char index, never a byte offset.
fn rename_key(field: &mut RenameField, key: PlatformKey, text: Option<&str>) {
    let len = field.text.chars().count();
    field.caret = field.caret.min(len);
    let byte = |s: &str, chars: usize| s.char_indices().nth(chars).map_or(s.len(), |(i, _)| i);
    match key {
        PlatformKey::ArrowLeft => field.caret = field.caret.saturating_sub(1),
        PlatformKey::ArrowRight => field.caret = (field.caret + 1).min(len),
        PlatformKey::Home => field.caret = 0,
        PlatformKey::End => field.caret = len,
        PlatformKey::Backspace if field.caret > 0 => {
            let start = byte(&field.text, field.caret - 1);
            let end = byte(&field.text, field.caret);
            field.text.replace_range(start..end, "");
            field.caret -= 1;
        }
        PlatformKey::Delete if field.caret < len => {
            let start = byte(&field.text, field.caret);
            let end = byte(&field.text, field.caret + 1);
            field.text.replace_range(start..end, "");
        }
        _ => {
            if let Some(text) = text.filter(|t| t.chars().all(|c| !c.is_control())) {
                insert(field, text);
            }
        }
    }
}

fn insert(field: &mut RenameField, text: &str) {
    let at = field
        .text
        .char_indices()
        .nth(field.caret)
        .map_or(field.text.len(), |(i, _)| i);
    field.text.insert_str(at, text);
    field.caret += text.chars().count();
}

/// The pane whose frame is under `point` (header or grid), if any.
fn pane_under(hits: &[Hit], point: (f32, f32)) -> Option<u64> {
    hits.iter()
        .rev()
        .filter(|h| canvas::contains(h.rect, point))
        .find_map(|h| match h.action {
            UiAction::FocusPane(id) | UiAction::PaneBody(id) => Some(id),
            _ => None,
        })
}

impl Application for Host {
    fn window_config(&self) -> WindowConfig {
        self.config.clone()
    }

    /// The owner prefers the CPU renderer; `ACME_RENDER_BACKEND` still overrides it.
    fn render_backend(&self) -> RenderBackendPreference {
        RenderBackendPreference::Cpu
    }

    fn on_waker(&mut self, waker: Waker) {
        // A backend publish or second launch that raced ahead of the waker is pending;
        // one wake makes the UI thread poll it as soon as the loop runs.
        waker.wake();
        if let Ok(mut slot) = self.remote.waker.lock() {
            *slot = Some(waker);
        }
    }

    fn wake(&mut self) -> bool {
        let start = Instant::now();
        let mut changed = self.handle_wake();
        // The last frame dropped glyphs (atlas full); host/layout.rs already woke the loop, so
        // repaint once the deferred eviction has made room.
        changed |= self.painter.needs_repaint();
        log_slow("wake", start);
        changed
    }

    fn take_window_requests(&mut self, _window: WindowId) -> Vec<WindowRequest> {
        std::mem::take(&mut self.requests)
    }

    fn event(&mut self, event: PlatformEvent) -> bool {
        let start = Instant::now();
        let name = event_name(&event);
        let changed = self.handle_event(event);
        log_slow(name, start);
        changed
    }

    fn ime_cursor_area(&self, _window: WindowId) -> Option<[f32; 4]> {
        self.ime_rect
    }

    fn on_gpu_recovered(&mut self, _window: WindowId) {
        self.painter.reset_atlas();
    }

    fn background_poll_interval(&self) -> Option<Duration> {
        if self.app.blink.running() {
            Some(CARET_PERIOD)
        } else if matches!(self.dialog, Dialog::Lan(_)) {
            Some(Duration::from_secs(1))
        } else {
            if self.agent_cards.arming_pending(Instant::now()) {
                // Permission buttons arm after a short delay; repaint when it ends.
                Some(Duration::from_millis(100))
            } else {
                (self.agent_timer_running() || self.floats.auto_hide_pending())
                    .then_some(Duration::from_secs(1))
            }
        }
    }

    fn background_tick(&mut self) -> bool {
        let caret = self.app.caret_tick();
        let agents =
            self.agent_timer_running() && self.last_agent_tick.elapsed() >= Duration::from_secs(1);
        if agents {
            self.last_agent_tick = Instant::now();
        }
        let lan_changed = self
            .lan_jobs
            .tick(&mut self.dialog, self.remote.clone(), self.app.zh);
        let folded = self.floats.auto_hide(Instant::now());
        let arming = self.agent_cards.arming_pending(Instant::now());
        caret || agents || lan_changed || folded || arming
    }

    fn frame(&mut self, context: FrameContext) -> Scene {
        if self.window.is_none() {
            self.window = Some(context.window);
            self.requests.push(WindowRequest::SetImeAllowed(true));
        }
        self.size = (context.logical_width, context.logical_height);
        // This frame paints whatever a deferred repaint was waiting for.
        self.redraw_deferred = false;
        let start = Instant::now();
        self.last_frame = Some(start);
        self.painter.begin_frame(context.scale_factor);
        let scene = self.paint(context.logical_width, context.logical_height);
        log_slow("paint", start);
        scene
    }
}

impl Host {
    fn handle_wake(&mut self) -> bool {
        // A repaint deferred to coalesce motion is due (the pacer woke us), or another wake
        // came first; either way this wake paints it.
        let mut changed = std::mem::take(&mut self.redraw_deferred);
        if self.remote.activate.swap(false, Ordering::SeqCst) {
            self.requests.push(WindowRequest::Focus);
        }
        while let Ok(result) = self.clipboard_paths.1.try_recv() {
            match result {
                ClipboardResult::Copied(Ok(())) => {}
                ClipboardResult::Copied(Err(error)) => {
                    self.app.local_notice = Some(format!("clipboard: {error}"));
                }
                ClipboardResult::Text(id, result) => self.clipboard_text_ready(id, result),
                ClipboardResult::Agent(target, kind, result) => {
                    self.app.paste_agent_ready(target, kind, result);
                }
                ClipboardResult::Paths(target, notice, result) => {
                    if self.app.paths_ready(target, result) {
                        self.app.inform(notice);
                    }
                }
            }
            changed = true;
            // Dispatch this resolved request before another result can replace its slot.
            if self.clipboard_requested() {
                self.serve_clipboard();
            }
        }
        let (lan_changed, refresh_hubs) = self.lan_jobs.poll(&mut self.dialog, self.app.zh);
        if refresh_hubs {
            self.painter.set_families(Fonts::platform(self.app.zh));
            self.app.send(GuiAction::RefreshHubs);
        }
        changed |= lan_changed;
        let zh = self.app.zh;
        changed |= match &mut self.dialog {
            Dialog::Controller(panel) => self.controller_jobs.poll(panel, zh),
            _ => self
                .controller_panel
                .as_mut()
                .is_some_and(|panel| self.controller_jobs.poll(panel, zh)),
        };
        changed |= self.agent_cards.poll();
        let (launched, notice) = self.launches.poll(zh);
        changed |= launched;
        if notice.is_some() {
            self.app.local_notice = notice;
        }
        changed |= self.app.poll();
        self.sync_attention_flash(Instant::now());
        self.retry_resize();
        if let Some(Press::Resize(drag)) = &self.press
            && !drag.valid(&self.app.state, self.resize_blocked())
        {
            changed |= self.cancel_drag();
        }
        self.sync_rename();
        if self.clipboard_requested() {
            self.serve_clipboard();
        }
        changed
    }

    fn handle_event(&mut self, event: PlatformEvent) -> bool {
        let mut changed = false;
        if self.pane_resize.has_pending() {
            changed |= self.app.poll();
            self.retry_resize();
        }
        let redraw = match event {
            PlatformEvent::Resized { .. } => true,
            PlatformEvent::MaximizedChanged { maximized, .. } => {
                self.maximized = maximized;
                true
            }
            PlatformEvent::PointerMoved { x, y, .. } => {
                self.pointer_moved((x, y)) && !self.defer_drag_redraw()
            }
            PlatformEvent::PointerButton {
                pressed,
                x,
                y,
                button,
                shift,
                ..
            } => {
                self.shift = shift;
                self.pointer_button(pressed, (x, y), button)
            }
            PlatformEvent::Scroll { delta_y, x, y, .. } => self.scroll((x, y), delta_y),
            PlatformEvent::Key {
                key,
                pressed: true,
                shift,
                ctrl,
                alt,
                repeat,
                text,
                character,
                ..
            } => {
                self.shift = shift;
                let mut key_redraw = true;
                if key == PlatformKey::Enter && !repeat {
                    self.enter_held = false;
                }
                if key == PlatformKey::Enter
                    && repeat
                    && (self.enter_held || self.menu.is_some() || self.modal())
                {
                    // A held Enter must neither confirm a dialog (quit, restart, ...) nor
                    // reach the terminal once the dialog or menu it went to is gone.
                } else if self.menu.is_some() {
                    // An open menu takes every key, so none reaches the terminal or the dialog.
                    self.enter_held |= key == PlatformKey::Enter;
                    self.menu_key(key);
                } else if key == PlatformKey::Escape && self.cancel_drag() {
                    // Escape only cancels the drag; it does not reach the terminal.
                } else if !self.modal()
                    && self.press.is_none()
                    && self.preedit.is_empty()
                    && let Some(action) =
                        shortcuts::shortcut(key, character.as_deref(), ctrl, alt, shift)
                    && self.shortcut_key(action, repeat)
                {
                    // Handled by the shell.
                } else if self.modal() {
                    self.enter_held |= key == PlatformKey::Enter;
                    self.dialog_key(key, text.as_deref(), character.as_deref(), ctrl);
                } else if self.agent_cards.typing() {
                    // The prompt field of an agent-session card has the keyboard. Enter
                    // sends the prompt; nothing here can answer a permission request.
                    self.card_key(key, text.as_deref(), character.as_deref(), ctrl);
                } else {
                    // The forwarded key changes nothing on screen by itself; the echo frame
                    // repaints when it arrives. Repaint now only if local state changed.
                    // Fall through to the clipboard service below (copy and paste run on
                    // key-down) and keep `changed`.
                    key_redraw = self.terminal_key(
                        key,
                        text.as_deref(),
                        character.as_deref(),
                        (ctrl, alt, shift),
                        repeat,
                    );
                }
                key_redraw
            }
            PlatformEvent::Key { key, shift, .. } => {
                if key == PlatformKey::Enter {
                    self.enter_held = false;
                }
                self.shift = shift;
                false
            }
            // While a menu is open no composition starts and no committed text is typed; the
            // guards fall through to `_ => false`, so there is no redraw either.
            PlatformEvent::ImePreedit { text, cursor, .. } if self.menu.is_none() => {
                let cursor = preedit_bytes(&text, cursor);
                match &mut self.dialog {
                    Dialog::Rename(field) | Dialog::RenameWorkspace(field) => field.preedit = text,
                    Dialog::Machines(state) if !state.busy => state.field.preedit = text,
                    Dialog::Controller(panel) if panel.editing() => {
                        panel.field_mut().preedit = text;
                    }
                    Dialog::Launch(state) => state.field.preedit = text,
                    Dialog::None if self.agent_cards.typing() => {
                        if let Some(field) = self.agent_cards.field_mut() {
                            field.preedit = text;
                        }
                    }
                    Dialog::None => {
                        // Tell the daemon while a composition is open, so AutoFocus does
                        // not move the pane away mid-word.
                        let composing = !text.is_empty();
                        if composing == self.preedit.is_empty() {
                            self.app.composition(composing);
                        }
                        self.preedit = text;
                        self.preedit_cursor = cursor;
                    }
                    _ => {}
                }
                true
            }
            PlatformEvent::ImeCommit { text, .. } if self.menu.is_none() => {
                match &mut self.dialog {
                    Dialog::Rename(field) | Dialog::RenameWorkspace(field) => {
                        field.preedit.clear();
                        insert(field, &text);
                    }
                    Dialog::Machines(state) if !state.busy => {
                        state.field.preedit.clear();
                        insert(&mut state.field, &text);
                    }
                    Dialog::Controller(panel) if panel.editing() => {
                        let field = panel.field_mut();
                        field.preedit.clear();
                        insert(field, &text);
                    }
                    Dialog::Launch(state) => {
                        state.field.preedit.clear();
                        insert(&mut state.field, &text);
                    }
                    Dialog::None if self.agent_cards.typing() => {
                        if let Some(field) = self.agent_cards.field_mut() {
                            field.preedit.clear();
                            insert(field, &text);
                        }
                    }
                    Dialog::None => {
                        if !self.preedit.is_empty() {
                            self.app.composition(false);
                        }
                        self.preedit.clear();
                        self.preedit_cursor = None;
                        self.app.text(&text);
                    }
                    _ => {}
                }
                true
            }
            PlatformEvent::CursorLeft { .. } => {
                self.pointer.pos = None;
                true
            }
            // A composition never survives the IME turning off or the window losing focus.
            PlatformEvent::ImeDisabled(_) => {
                self.clear_preedit();
                true
            }
            // Losing focus also drops a header drag whose release may never arrive.
            PlatformEvent::FocusChanged { gained: false, .. } => {
                self.unfocused_at = Some(Instant::now());
                self.app.window_focused = false;
                self.app.sync_caret();
                self.clear_preedit();
                self.cancel_drag();
                if matches!(self.press, Some(Press::Caption(_))) {
                    self.press = None;
                }
                self.menu = None;
                true
            }
            PlatformEvent::FocusChanged { .. } => {
                // Coming back from a minimized, occluded or locked state: a safety net
                // against stale atlas slots (garbled text, black blocks). AcmeUI keeps the
                // uploads of frames it does not present, so this should find nothing to
                // heal; a shorter absence (Alt+Tab and back, a popup, a rapid focus toggle)
                // skips it, as re-rasterizing every glyph stalls the first frame. The
                // first focus (no loss seen yet) resets as before.
                if atlas_stale(self.unfocused_at.take()) {
                    self.painter.reset_atlas();
                }
                self.app.window_focused = true;
                self.stop_attention_flash();
                self.app.wake_caret();
                true
            }
            _ => false,
        };
        if self.clipboard_requested() {
            self.serve_clipboard();
        }
        changed | redraw
    }
}

impl Host {
    fn can_restart_hub(&self) -> bool {
        self.app.state.active_hub == "local"
            && self.app.state.connection == ConnectionState::Connected
            && self.app.state.frame.is_some()
            && self.app.state.hub_restart != HubRestartStatus::Restarting
    }

    fn run_app_action(&mut self, action: UiAction) {
        match action {
            UiAction::ToggleSidebar => {
                if self.sidebar_mode == SidebarMode::Expanded
                    && chrome::too_narrow_for_sidebar(self.size.0)
                {
                    // Folded by the window: open or fold it without touching the choice.
                    self.sidebar_peek = !self.sidebar_peek;
                } else {
                    self.sidebar_mode = self.sidebar_mode.toggled();
                    self.sidebar_peek = self.sidebar_mode == SidebarMode::Expanded;
                    self.save_prefs();
                }
            }
            UiAction::SetSidebar(mode) => {
                self.sidebar_mode = mode;
                self.sidebar_peek = mode == SidebarMode::Expanded;
                self.save_prefs();
            }
            UiAction::ToggleLanguage => {
                self.app.zh = !self.app.zh;
                self.painter.set_families(Fonts::platform(self.app.zh));
                self.zh_chosen = true;
                self.save_prefs();
            }
            UiAction::OpenAbout => self.set_dialog(Dialog::About),
            UiAction::OpenSettings => self.set_dialog(Dialog::Settings),
            UiAction::OpenMachines => self.set_dialog(Dialog::Machines(Default::default())),
            UiAction::OpenLan => {
                self.set_dialog(Dialog::Lan(Default::default()));
                self.lan_jobs.start(
                    &mut self.dialog,
                    lan::Action::Status,
                    self.remote.clone(),
                    self.app.zh,
                );
            }
            UiAction::Lan(lan::Action::Copy) => {
                // A rare explicit button, still synchronous: `lan::copy_invite` takes the
                // platform clipboard itself. The handle is opened only for this click.
                let clipboard = Clipboard::new().ok();
                lan::copy_invite(&mut self.dialog, clipboard.as_ref(), self.app.zh);
            }
            UiAction::Lan(action) => {
                self.lan_jobs
                    .start(&mut self.dialog, action, self.remote.clone(), self.app.zh);
            }
            UiAction::OpenQuit => self.set_dialog(Dialog::Quit),
            UiAction::OpenRestartHub => {
                if self.can_restart_hub() {
                    let expected_epoch =
                        self.app.state.frame.as_ref().unwrap().daemon_epoch.clone();
                    self.set_dialog(Dialog::RestartHub { expected_epoch });
                }
            }
            UiAction::ConfirmRestartHub => {
                if let Dialog::RestartHub { expected_epoch } = &self.dialog {
                    let expected_epoch = expected_epoch.clone();
                    let valid = self.can_restart_hub()
                        && self
                            .app
                            .state
                            .frame
                            .as_ref()
                            .is_some_and(|frame| frame.daemon_epoch == expected_epoch);
                    self.set_dialog(Dialog::None);
                    if valid {
                        if self
                            .app
                            .deliver(GuiAction::RestartHub { expected_epoch })
                            .is_ok()
                        {
                            self.app.poll();
                        }
                    } else {
                        self.app.local_notice = Some(
                            chrome::pick(
                                self.app.zh,
                                "Hub connection changed. Restart cancelled.",
                                "Hub 連線已變更，已取消重新啟動。",
                            )
                            .into(),
                        );
                    }
                }
            }
            UiAction::CloseDialog => {
                self.app.rename_id = None;
                self.set_dialog(Dialog::None);
            }
            UiAction::ShowNotice => {
                let notice = self.chrome_model(false).notice;
                if !notice.is_empty() {
                    self.set_dialog(Dialog::Notice(notice));
                }
            }
            UiAction::DismissNotice => {
                if let Dialog::Notice(shown) = &self.dialog {
                    let shown = shown.clone();
                    self.app.dismiss_notice(&shown);
                    self.set_dialog(Dialog::None);
                }
            }
            UiAction::QuitAll => {
                self.set_dialog(Dialog::None);
                self.app.send(GuiAction::QuitAll);
                self.requests.push(WindowRequest::Close);
            }
            UiAction::ToggleSnap => {
                self.app.snap = !self.app.snap;
                // Snapped frames share consistent edges, which can need a different grid.
                self.app.refit_if_needed();
                self.save_prefs();
            }
            UiAction::ToggleRecent => {
                self.recent_collapsed = !self.recent_collapsed;
                self.recent_scroll = 0.0;
            }
            UiAction::ToggleNode(key) => {
                if let NodeKey::Workspace(id) = key {
                    if !self.expanded_workspaces.remove(&id) {
                        self.expanded_workspaces.insert(id);
                    }
                } else {
                    let persistent = matches!(key, NodeKey::RecentGroup(_));
                    tree::toggle(&mut self.collapsed, key);
                    if persistent {
                        self.save_prefs();
                    }
                }
            }
            UiAction::FontZoom(step) => {
                self.painter.mono_size = prefs::zoom(self.painter.mono_size, step);
                self.save_prefs();
            }
            UiAction::PaneBody(_)
            | UiAction::PaneScrollbar(_)
            | UiAction::Swallow
            | UiAction::TitleDrag => {}
            UiAction::DismissSubagent(key) => {
                self.floats.dismiss(&self.app.state.active_hub, &key);
            }
            UiAction::SubagentCard { .. }
            | UiAction::SubagentDrag(_)
            | UiAction::SubagentScrollbar { .. } => {}
            UiAction::AgentSession(action) => self.run_card_action(action),
            UiAction::DismissImagePreview { pane, id, revision } => {
                self.image_floats
                    .dismiss(&self.app.state.active_hub, pane, id, revision);
            }
            UiAction::ImagePreviewPage { pane, page } => {
                self.image_floats
                    .set_page(&self.app.state.active_hub, pane, page);
            }
            UiAction::ImagePreviewCard { .. } => {}
            UiAction::CancelSubagent(key) => self.launches.cancel(&key),
            UiAction::OpenController => self.open_controller(),
            UiAction::Controller(action) => {
                if let Dialog::Controller(panel) = &mut self.dialog {
                    self.controller_jobs
                        .run(panel, action, self.remote.clone(), self.app.zh);
                }
            }
            UiAction::OpenLaunch => {
                self.set_dialog(Dialog::Launch(launch::opened(
                    self.app.state.frame.as_ref().and_then(|f| f.active_pane),
                    &self.app.state.active_hub,
                )));
            }
            UiAction::SubmitLaunch => self.submit_launch(),
            UiAction::SubagentPage { group, start } => {
                self.floats
                    .set_page(&self.app.state.active_hub, group, start);
            }
            UiAction::SubagentExpand(group) => {
                self.floats
                    .toggle_expanded(&self.app.state.active_hub, group);
            }
            UiAction::WindowMinimize => self.requests.push(WindowRequest::Minimize),
            UiAction::WindowToggleMaximize => self.requests.push(WindowRequest::ToggleMaximize),
            // Same as the native close button: the window closes, the daemon keeps running.
            UiAction::WindowClose => {
                self.set_dialog(Dialog::None);
                self.requests.push(WindowRequest::Close);
            }
            UiAction::ToggleNewTabMenu => {
                if self.menu.is_none_or(|menu| menu.kind != MenuKind::NewTab) {
                    self.app.send(GuiAction::RefreshHubs);
                }
                self.toggle_menu(MenuKind::NewTab);
            }
            UiAction::ToggleOverflowMenu => self.toggle_menu(MenuKind::Overflow),
            // The top of run_action already dismissed the menu.
            UiAction::CloseMenu => {}
            UiAction::SelectMenuItem(index) => self.select_menu_item(index),
            // Routed to run_session_action by run_action; never reaches this match. Listed
            // explicitly so that a new `UiAction` variant is a compile error here.
            UiAction::NewTab
            | UiAction::NewPane
            | UiAction::NewPaneAt(_)
            | UiAction::CopyPane(_)
            | UiAction::PastePane(_)
            | UiAction::RenameTab(_)
            | UiAction::RenameWorkspace(_)
            | UiAction::ToggleAutofocus
            | UiAction::SwitchTab(_)
            | UiAction::SelectWorkspace(_)
            | UiAction::Layout(_)
            | UiAction::FocusAgent { .. }
            | UiAction::Resume(_)
            | UiAction::RefreshSessions
            | UiAction::FocusPane(_)
            | UiAction::ClosePane(_)
            | UiAction::ConfirmClosePane(_)
            | UiAction::NextAttention
            | UiAction::FocusDirection(_)
            | UiAction::ResizeDirection(_)
            | UiAction::CloseFocusedPane
            | UiAction::CycleTab(_)
            | UiAction::CloseTab(_)
            | UiAction::ConfirmCloseTab(_)
            | UiAction::NewTabFrom(_)
            | UiAction::SubmitRename => {}
        }
    }
}
