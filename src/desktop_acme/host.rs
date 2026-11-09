//! The AcmeUI `Application`: owns the controller, paints each frame and routes platform
//! events to it. Runs on the UI thread; other threads reach it only through the `Waker`.
use super::app::{App, PasteRequest};
use super::canvas::{self, Canvas, Direction, Hit, Pointer, UiAction};
use super::chrome;
use super::drag::HeaderDrag;
use super::input::KeyInput;
use super::model::{AgentModel, ChromeModel, Dialog, NodeKey, RecentGroup, RenameField, TabModel};
use super::paint::{Fonts, Painter, TextSpec};
use super::prefs::{self, Prefs};
use super::shortcuts;
use super::sidebar;
use super::terminal;
use super::theme;
use super::tree;
use super::view::{self, PaneView};
use crate::desktop_model::GuiAction;
use crate::desktop_protocol::{GridTarget, PaneState, TerminalKey};
use acme_core::Scene;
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

const CARET_PERIOD: Duration = Duration::from_millis(530);
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

enum ClipboardResult {
    Agent(
        GridTarget,
        crate::clipboard::ClipboardKind,
        Result<Option<String>, String>,
    ),
    Paths(GridTarget, String, Result<Option<Vec<PathBuf>>, String>),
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
    hits: Vec<Hit>,
    /// Grid rects of the panes painted last frame, for pointer -> cell mapping.
    bodies: Vec<(u64, [f32; 4])>,
    /// Sidebar scroll areas painted last frame; the wheel scrolls the one it is over.
    sidebar: Option<sidebar::SidebarMetrics>,
    press: Option<Press>,
    last_tab_click: Option<(u64, Instant)>,
    sidebar_open: bool,
    dialog: Dialog,
    preedit: String,
    ime_rect: Option<[f32; 4]>,
    recent_scroll: f32,
    tree_scroll: f32,
    agent_scroll: f32,
    recent_collapsed: bool,
    /// Workspaces start collapsed; tabs/recent groups retain their existing defaults.
    expanded_workspaces: BTreeSet<u64>,
    collapsed: BTreeSet<NodeKey>,
    /// Local observations, scoped to this daemon epoch and currently visible agents.
    agent_observations: (Option<String>, BTreeMap<u64, (PaneState, Instant)>),
    last_agent_tick: Instant,
    /// Where preferences are saved; `None` when the CrewDesk home is unavailable.
    prefs_path: Option<PathBuf>,
    /// The user picked the language (saved prefs or the toggle); otherwise it follows
    /// the system and is not written to the preferences file.
    zh_chosen: bool,
    requests: Vec<WindowRequest>,
    clipboard: Option<Clipboard>,
    clipboard_paths: (Sender<ClipboardResult>, Receiver<ClipboardResult>),
    clipboard_reader: fn() -> Result<Option<Vec<PathBuf>>, String>,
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
            hits: Vec::new(),
            bodies: Vec::new(),
            sidebar: None,
            press: None,
            last_tab_click: None,
            sidebar_open: true,
            dialog: Dialog::None,
            preedit: String::new(),
            ime_rect: None,
            recent_scroll: 0.0,
            tree_scroll: 0.0,
            agent_scroll: 0.0,
            recent_collapsed: false,
            expanded_workspaces: BTreeSet::new(),
            collapsed: BTreeSet::new(),
            agent_observations: (None, BTreeMap::new()),
            last_agent_tick: Instant::now(),
            prefs_path: None,
            zh_chosen: false,
            requests: Vec::new(),
            clipboard: Clipboard::new().ok(),
            clipboard_paths: channel(),
            clipboard_reader: || crate::clipboard::read_paths().map_err(|e| format!("{e:#}")),
        }
    }

    /// Apply saved preferences (sidebar, language, font size, collapsed groups).
    pub fn with_prefs(mut self, path: Option<PathBuf>) -> Self {
        if let Some(path) = &path {
            let saved = Prefs::load(path);
            self.sidebar_open = saved.sidebar_open;
            self.app.snap = saved.snap;
            self.app.paste_overrides = saved.paste_overrides;
            if let Some(zh) = saved.zh {
                self.zh_chosen = true;
                self.app.zh = zh;
                self.painter.set_families(Fonts::platform(zh));
            }
            self.painter.mono_size = saved.font_size;
            self.collapsed = saved
                .collapsed_groups
                .into_iter()
                .map(NodeKey::RecentGroup)
                .collect();
        }
        self.prefs_path = path;
        self
    }

    fn save_prefs(&mut self) {
        let Some(path) = &self.prefs_path else {
            return;
        };
        let current = Prefs {
            sidebar_open: self.sidebar_open,
            snap: self.app.snap,
            zh: self.zh_chosen.then_some(self.app.zh),
            font_size: self.painter.mono_size,
            paste_overrides: self.app.paste_overrides.clone(),
            collapsed_groups: self
                .collapsed
                .iter()
                .filter_map(|key| match key {
                    NodeKey::RecentGroup(group) => Some(group.clone()),
                    _ => None,
                })
                .collect(),
        };
        if let Err(error) = current.save(path) {
            let label = if self.app.zh {
                "偏好設定無法儲存"
            } else {
                "Preferences not saved"
            };
            self.app.local_notice = Some(format!("{label}: {error}"));
        }
    }

    pub fn set_bounds(&mut self, position: (f64, f64), size: (f64, f64)) {
        self.config.position = Some(position);
        self.config.width = size.0;
        self.config.height = size.1;
    }

    fn clear_preedit(&mut self) {
        if !self.preedit.is_empty() {
            self.app.composition(false);
        }
        self.preedit.clear();
        if let Dialog::Rename(field) = &mut self.dialog {
            field.preedit.clear();
        }
    }

    fn modal(&self) -> bool {
        self.dialog != Dialog::None
    }

    fn set_dialog(&mut self, dialog: Dialog) {
        self.dialog = dialog;
        self.app.modal = self.modal();
        self.app.sync_caret();
    }

    // ── Model ───────────────────────────────────────────────────────────────────────

    fn chrome_model(&mut self, no_panes: bool) -> ChromeModel {
        let s = &self.app.state;
        let frame = s.frame.as_deref();
        let epoch = frame.map(|f| f.daemon_epoch.clone());
        if self.agent_observations.0 != epoch {
            self.agent_observations = (epoch, BTreeMap::new());
        }
        self.agent_observations
            .1
            .retain(|id, _| s.agents.iter().any(|a| a.pane_id == *id));
        let now = Instant::now();
        let agents = s
            .agents
            .iter()
            .map(|a| {
                let observation = self
                    .agent_observations
                    .1
                    .entry(a.pane_id)
                    .or_insert((a.state, now));
                if observation.0 != a.state {
                    *observation = (a.state, now);
                }
                let tab = frame.and_then(|f| f.tabs.iter().find(|t| t.tab_id == a.tab_id));
                AgentModel {
                    pane_id: a.pane_id,
                    tab_id: a.tab_id,
                    title: a.title.clone(),
                    state: a.state,
                    agent: frame
                        .and_then(|f| f.pane_metadata.iter().find(|p| p.pane_id == a.pane_id))
                        .and_then(|p| p.agent.clone()),
                    project: tab
                        .and_then(|t| {
                            frame?
                                .workspaces
                                .iter()
                                .find(|w| w.workspace_id == t.workspace_id)
                        })
                        .map_or_else(String::new, |w| w.name.clone()),
                    observed_secs: now.duration_since(observation.1).as_secs(),
                }
            })
            .collect();
        let mut tree = tree::workspaces(frame, &s.agents, &self.collapsed);
        for workspace in &mut tree {
            workspace.expanded = self.expanded_workspaces.contains(&workspace.workspace_id);
        }
        let notice = self
            .app
            .local_notice
            .clone()
            .or_else(|| s.notice.clone())
            .unwrap_or_default();
        let mut dialog = self.dialog.clone();
        if let Dialog::Rename(field) = &mut dialog {
            field.error = self.app.rename_error.clone();
        }
        ChromeModel {
            zh: self.app.zh,
            sidebar_open: self.sidebar_open,
            snap: self.app.snap,
            connection: view::connection_name(s.connection),
            autofocus: if s.autofocus.is_empty() {
                "off".into()
            } else {
                s.autofocus.clone()
            },
            notice,
            tabs: frame.map_or_else(Vec::new, |f| {
                f.tabs
                    .iter()
                    .filter(|t| f.active_workspace.is_none_or(|w| t.workspace_id == w))
                    .map(|t| TabModel {
                        tab_id: t.tab_id,
                        title: t.title.clone(),
                        state: t.state,
                        active: f.active_tab == Some(t.tab_id),
                        host: None,
                    })
                    .collect()
            }),
            agents,
            tree,
            recent_groups: self.recent_groups(),
            recent_scroll: self.recent_scroll,
            recent_collapsed: self.recent_collapsed,
            agent_scroll: self.agent_scroll,
            tree_scroll: self.tree_scroll,
            attention: self.attention_targets().len(),
            font_size: self.painter.mono_size,
            // r11 titlebar: wired by implementer B (spec-titlebar.md C2).
            maximized: false,
            window_focused: true,
            custom_caption: false,
            can_close_tab: false,
            menu: None,
            new_tab_menu: super::model::NewTabMenu::placeholder(),
            no_panes,
            dialog,
        }
    }

    fn recent_groups(&self) -> Vec<RecentGroup> {
        let s = &self.app.state;
        tree::recent_groups(&s.recent, &s.pending_resumes, &self.collapsed)
    }

    fn header_drag(&self) -> Option<&HeaderDrag> {
        match &self.press {
            Some(Press::Header(drag)) => Some(drag),
            _ => None,
        }
    }

    // ── Frame ───────────────────────────────────────────────────────────────────────

    /// Measure one monospace cell and hand it to the controller when it changes.
    fn sync_cell(&mut self) -> (f32, f32) {
        let size = self.painter.mono_size;
        let m = self.painter.measure("MMMMMMMMMM", TextSpec::mono(size));
        let cell = (m.width / 10.0, (m.height + 2.0).max(size + 2.0));
        if self.app.cell != Some(cell) {
            self.app.cell_changed(cell.0, cell.1);
        }
        cell
    }

    fn sync_area(&mut self, area: [f32; 4]) {
        let size = (area[2], area[3]);
        if self.app.area != Some(size) {
            self.app.area_changed(size.0, size.1);
        }
    }

    fn paint(&mut self, width: f32, height: f32) -> Scene {
        let cell = self.sync_cell();
        let layout = chrome::layout(width, height, self.sidebar_open);
        self.sync_area(layout.panes);
        // A stopped phase reads "on": idle and unfocused carets are steady, not dimmed.
        let on = self.app.blink.on();
        let mut panes: Vec<PaneView> = self.app.state.frame.as_deref().map_or_else(Vec::new, |f| {
            let snap = self.app.snap.then_some((layout.panes[2], layout.panes[3]));
            view::panes(f, cell, on, self.app.selection.as_ref(), snap)
        });
        if let Some(drag) = self.header_drag() {
            for pane in &mut panes {
                pane.drag = drag.role(pane.pane_id);
            }
        }
        let model = self.chrome_model(panes.is_empty());
        let mut scene = Scene::with_clear(theme::to_color(self.theme.colors.background));
        let mut canvas = Canvas {
            scene: &mut scene,
            painter: &mut self.painter,
            theme: &self.theme,
            pointer: self.pointer,
            zh: self.app.zh,
            hits: Vec::new(),
        };
        let metrics = layout
            .sidebar
            .map(|rect| sidebar::sidebar(&mut canvas, rect, &model));
        let origin = (layout.panes[0], layout.panes[1]);
        let mut bodies = Vec::with_capacity(panes.len());
        let mut ime = None;
        for pane in &panes {
            let preedit =
                (pane.focused && !self.preedit.is_empty()).then_some(self.preedit.as_str());
            terminal::pane(&mut canvas, origin, pane, cell, preedit);
            let frame = offset(pane.frame, origin);
            let body = terminal::body_rect(frame, pane, cell);
            if pane.focused {
                ime = Some(terminal::caret_rect(body, pane, cell));
            }
            bodies.push((pane.pane_id, body));
        }
        if panes.is_empty() {
            chrome::empty_panes(&mut canvas, layout.panes, &model);
        }
        chrome::statusbar(&mut canvas, layout.statusbar, &model);
        // Drawn after the panes so its tooltips sit on top; its hits do not overlap theirs.
        chrome::titlebar(&mut canvas, layout.titlebar, &model);
        if let Some(rect) = chrome::dialog(&mut canvas, [0.0, 0.0, width, height], &model) {
            ime = Some(rect);
        }
        self.hits = canvas.hits;
        self.sidebar = metrics;
        if let Some(m) = metrics {
            // Content can shrink (a collapsed group, a refresh): keep offsets in range so
            // the next frame never scrolls everything out of view.
            let tree = self.tree_scroll.min(m.tree_max());
            let recent = self.recent_scroll.min(m.recent_max());
            let agents = self.agent_scroll.min(m.agent_max());
            if (tree, recent, agents) != (self.tree_scroll, self.recent_scroll, self.agent_scroll) {
                self.tree_scroll = tree;
                self.recent_scroll = recent;
                self.agent_scroll = agents;
                self.remote.wake();
            }
        }
        self.bodies = bodies;
        self.ime_rect = ime;
        scene
    }

    // ── Actions ─────────────────────────────────────────────────────────────────────

    fn run_action(&mut self, action: UiAction) {
        match action {
            UiAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.save_prefs();
            }
            UiAction::NewTab => self.app.send(GuiAction::NewTab),
            UiAction::NewPane => self.app.send(GuiAction::NewPane),
            UiAction::ToggleAutofocus => self.app.send(GuiAction::ToggleAutofocus),
            UiAction::ToggleLanguage => {
                self.app.zh = !self.app.zh;
                self.painter.set_families(Fonts::platform(self.app.zh));
                self.zh_chosen = true;
                self.save_prefs();
            }
            UiAction::OpenAbout => self.set_dialog(Dialog::About),
            UiAction::OpenSettings => self.set_dialog(Dialog::Settings),
            UiAction::OpenMachines => self.set_dialog(Dialog::Machines),
            UiAction::OpenQuit => self.set_dialog(Dialog::Quit),
            UiAction::CloseDialog => {
                self.app.rename_tab = None;
                self.set_dialog(Dialog::None);
            }
            UiAction::QuitAll => {
                self.set_dialog(Dialog::None);
                self.app.send(GuiAction::QuitAll);
                self.requests.push(WindowRequest::Close);
            }
            UiAction::SubmitRename => self.submit_rename(),
            UiAction::SwitchTab(tab_id) => self.switch_tab(tab_id),
            UiAction::SelectWorkspace(workspace_id) => {
                if let Some(tab_id) = self
                    .app
                    .state
                    .frame
                    .as_deref()
                    .and_then(|frame| {
                        frame
                            .tabs
                            .iter()
                            .find(|tab| {
                                tab.workspace_id == workspace_id
                                    && Some(tab.tab_id) == frame.active_tab
                            })
                            .or_else(|| {
                                frame
                                    .tabs
                                    .iter()
                                    .find(|tab| tab.workspace_id == workspace_id)
                            })
                    })
                    .map(|tab| tab.tab_id)
                {
                    self.tree_scroll = 0.0;
                    self.app.send(GuiAction::SwitchTab { tab_id });
                } else {
                    self.app.local_notice = Some(if self.app.zh {
                        "此工作區沒有可切換的分頁".into()
                    } else {
                        "This workspace has no tab to select".into()
                    });
                }
            }
            UiAction::Layout(name) => self.app.send(GuiAction::Layout { name: name.into() }),
            UiAction::ToggleSnap => {
                self.app.snap = !self.app.snap;
                // Snapped frames share consistent edges, which can need a different grid.
                self.app.refit_if_needed();
                self.save_prefs();
            }
            UiAction::FocusAgent { tab_id, pane_id } => {
                self.app.send(GuiAction::SwitchTab { tab_id });
                self.app.send(GuiAction::FocusPane { pane_id });
            }
            UiAction::Resume(id) => self.app.send(GuiAction::Resume { id, new_tab: true }),
            UiAction::RefreshSessions => self.app.send(GuiAction::RefreshSessions),
            UiAction::ToggleRecent => {
                self.recent_collapsed = !self.recent_collapsed;
                self.recent_scroll = 0.0;
            }
            UiAction::FocusPane(pane_id) => self.focus_pane(pane_id),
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
            UiAction::ClosePane(pane_id) => self.ask_close_pane(pane_id),
            UiAction::ConfirmClosePane(pane_id) => {
                self.set_dialog(Dialog::None);
                self.app.send(GuiAction::ClosePane {
                    pane_id,
                    confirmed: true,
                });
            }
            UiAction::NextAttention => self.next_attention(),
            UiAction::FontZoom(step) => {
                self.painter.mono_size = prefs::zoom(self.painter.mono_size, step);
                self.save_prefs();
            }
            UiAction::FocusDirection(dir) => {
                self.focus_direction(dir);
            }
            UiAction::CloseFocusedPane => {
                if let Some(pane_id) = self.active_pane() {
                    self.ask_close_pane(pane_id);
                }
            }
            UiAction::CycleTab(forward) => {
                self.cycle_tab(forward);
            }
            UiAction::PaneBody(_) | UiAction::Swallow => {}
            // r11 titlebar: implemented by B (spec-titlebar.md B4).
            UiAction::WindowMinimize
            | UiAction::WindowToggleMaximize
            | UiAction::WindowClose
            | UiAction::TitleDrag
            | UiAction::CloseTab(_)
            | UiAction::ConfirmCloseTab(_)
            | UiAction::ToggleNewTabMenu
            | UiAction::ToggleOverflowMenu
            | UiAction::CloseMenu
            | UiAction::NewTabFrom(_)
            | UiAction::SelectMenuItem(_) => {}
        }
    }

    /// Drop a header drag without moving anything (Escape, focus loss, second button).
    fn cancel_drag(&mut self) -> bool {
        if !matches!(self.press, Some(Press::Header(_))) {
            return false;
        }
        self.press = None;
        self.set_cursor(CursorIcon::Default);
        true
    }

    fn active_pane(&self) -> Option<u64> {
        self.app.state.frame.as_ref()?.active_pane
    }

    /// Everything blocked on the user, as one ring in visiting order: panes of the active
    /// tab after the focused one (wrapping, the focused pane itself excluded), then other
    /// tabs after the active one (wrapping). Repeated presses therefore walk every target.
    fn attention_targets(&self) -> Vec<UiAction> {
        let s = &self.app.state;
        s.frame
            .as_deref()
            .map_or_else(Vec::new, |frame| tree::attention(frame, &s.agents))
    }

    /// Ctrl+Shift+A / the "needs you" chip: go to the next agent waiting for the user.
    fn next_attention(&mut self) {
        match self.attention_targets().into_iter().next() {
            Some(UiAction::SwitchTab(tab_id)) => self.app.send(GuiAction::SwitchTab { tab_id }),
            Some(action) => self.run_action(action),
            None => {
                let text = if self.app.zh {
                    "沒有代理在等你"
                } else {
                    "No agent is waiting for you"
                };
                self.app.local_notice = Some(text.into());
            }
        }
    }

    /// Returns false when there is no pane that way, so the key goes to the terminal.
    fn focus_direction(&mut self, dir: Direction) -> bool {
        let Some(from) = self.active_pane() else {
            return false;
        };
        match shortcuts::neighbor(&self.bodies, from, dir) {
            Some(pane_id) => {
                self.focus_pane(pane_id);
                true
            }
            None => false,
        }
    }

    /// Returns false with fewer than two tabs, so the key goes to the terminal.
    fn cycle_tab(&mut self, forward: bool) -> bool {
        let Some(frame) = self.app.state.frame.as_deref() else {
            return false;
        };
        let tabs: Vec<u64> = frame
            .tabs
            .iter()
            .filter(|t| frame.active_workspace.is_none_or(|w| t.workspace_id == w))
            .map(|t| t.tab_id)
            .collect();
        let Some(index) = tabs.iter().position(|id| Some(*id) == frame.active_tab) else {
            return false;
        };
        let n = tabs.len();
        if n < 2 {
            return false;
        }
        let next = if forward {
            (index + 1) % n
        } else {
            (index + n - 1) % n
        };
        self.app.send(GuiAction::SwitchTab { tab_id: tabs[next] });
        true
    }

    /// Run a keyboard shortcut. Returns false when it did nothing and the key should
    /// reach the terminal instead. Only navigation and zoom act on key repeat: holding a
    /// chord must never spawn tabs or panes, or flip the language back and forth.
    fn shortcut_key(&mut self, action: UiAction, repeat: bool) -> bool {
        let repeatable = matches!(
            action,
            UiAction::FontZoom(_) | UiAction::FocusDirection(_) | UiAction::CycleTab(_)
        );
        if repeat && !repeatable {
            return true;
        }
        match action {
            UiAction::FocusDirection(dir) => self.focus_direction(dir),
            UiAction::CycleTab(forward) => self.cycle_tab(forward),
            other => {
                self.run_action(other);
                true
            }
        }
    }

    fn ask_close_pane(&mut self, pane_id: u64) {
        let title = self
            .app
            .state
            .agents
            .iter()
            .find(|a| a.pane_id == pane_id)
            .map_or_else(
                || {
                    let word = if self.app.zh { "窗格" } else { "Pane" };
                    format!("{word} {pane_id}")
                },
                |a| a.title.clone(),
            );
        self.set_dialog(Dialog::ClosePane { pane_id, title });
    }

    /// A second click on the same tab within the double-click time renames it.
    fn switch_tab(&mut self, tab_id: u64) {
        let now = Instant::now();
        match self.last_tab_click {
            Some((id, at)) if id == tab_id && now - at < DOUBLE_CLICK => {
                self.last_tab_click = None;
                self.begin_rename(tab_id);
            }
            _ => {
                self.last_tab_click = Some((tab_id, now));
                self.app.send(GuiAction::SwitchTab { tab_id });
            }
        }
    }

    fn begin_rename(&mut self, tab_id: u64) {
        if let Some(title) = self.app.begin_rename(tab_id) {
            let caret = title.chars().count();
            self.set_dialog(Dialog::Rename(RenameField {
                text: title,
                caret,
                ..RenameField::default()
            }));
        }
    }

    fn submit_rename(&mut self) {
        let Dialog::Rename(field) = &self.dialog else {
            return;
        };
        let text = field.text.clone();
        self.app.submit_rename(&text);
        if self.app.rename_error.is_empty() {
            // The daemon's reply closes the dialog (see `wake`); keep it open meanwhile.
        }
    }

    // ── Pointer ─────────────────────────────────────────────────────────────────────

    fn body_of(&self, pane_id: u64) -> Option<[f32; 4]> {
        self.bodies
            .iter()
            .find(|(id, _)| *id == pane_id)
            .map(|(_, r)| *r)
    }

    fn cell_at(&self, pane_id: u64, point: (f32, f32)) -> Option<(i32, i32)> {
        let body = self.body_of(pane_id)?;
        let cell = self.app.cell?;
        Some(terminal::cell_at(body, cell, point))
    }

    fn pointer_button(&mut self, pressed: bool, (x, y): (f32, f32), button: u16) -> bool {
        self.pointer.pos = Some((x, y));
        self.pointer.pressed = pressed && button == 0;
        // Back/forward (3, 4) and anything else are not terminal buttons.
        let Some(name) = (match button {
            0 => Some("left"),
            1 => Some("right"),
            2 => Some("middle"),
            _ => None,
        }) else {
            return false;
        };
        if pressed {
            self.press_at((x, y), button, name);
            return true;
        }
        match self.press.take() {
            Some(Press::Pane(pane_id, pressed_name)) => {
                if let Some((row, col)) = self.cell_at(pane_id, (x, y)) {
                    self.app
                        .pointer(pane_id, row, col, pressed_name, "release", self.shift, 1);
                }
            }
            // Chrome controls are clicked with the left button only, like Slint's `clicked`.
            Some(Press::Chrome(action)) if button == 0 => {
                let still = canvas::hit_at(&self.hits, (x, y)).map(|h| &h.action) == Some(&action);
                if still {
                    self.run_action(action);
                }
            }
            Some(Press::Header(drag)) if button == 0 => {
                if let Some((pane_id, other_pane_id)) = drag.release().filter(|_| !self.modal()) {
                    self.app.send(GuiAction::SwapPanes {
                        pane_id,
                        other_pane_id,
                    });
                }
                self.sync_cursor((x, y));
            }
            // Another button released mid-drag: keep the drag.
            Some(Press::Header(drag)) => self.press = Some(Press::Header(drag)),
            Some(Press::Chrome(_)) | None => {}
        }
        true
    }

    fn press_at(&mut self, point: (f32, f32), button: u16, name: &'static str) {
        // A second button during a header drag cancels the drag instead of starting
        // something new under the pointer.
        if matches!(self.press, Some(Press::Header(_))) {
            self.cancel_drag();
            return;
        }
        let action = canvas::hit_at(&self.hits, point).map(|h| h.action.clone());
        self.press = match action {
            Some(UiAction::PaneBody(pane_id)) if !self.modal() => {
                self.pane_press(pane_id, point, name);
                Some(Press::Pane(pane_id, name))
            }
            Some(UiAction::FocusPane(pane_id)) if !self.modal() => {
                self.focus_pane(pane_id);
                (button == 0).then(|| Press::Header(HeaderDrag::new(pane_id, point)))
            }
            Some(action) if button == 0 => Some(Press::Chrome(action)),
            _ => None,
        };
    }

    fn focus_pane(&mut self, pane_id: u64) {
        let focused = self
            .app
            .state
            .frame
            .as_ref()
            .is_some_and(|f| f.active_pane == Some(pane_id));
        if !focused {
            self.app.send(GuiAction::FocusPane { pane_id });
        }
        self.app.wake_caret();
    }

    fn pane_press(&mut self, pane_id: u64, point: (f32, f32), button: &str) {
        self.focus_pane(pane_id);
        if let Some((row, col)) = self.cell_at(pane_id, point) {
            let clicks = self.app.clicks(pane_id, row, col, button, "press");
            self.app
                .pointer(pane_id, row, col, button, "press", self.shift, clicks);
        }
    }

    fn pointer_moved(&mut self, point: (f32, f32)) -> bool {
        let before = self.hovered();
        self.pointer.pos = Some(point);
        if let Some(Press::Header(drag)) = &mut self.press {
            let over = pane_under(&self.hits, point);
            let changed = drag.moved(point, over);
            let icon = if drag.live() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Default
            };
            self.set_cursor(icon);
            return changed;
        }
        self.sync_cursor(point);
        if let Some(Press::Pane(pane_id, _)) = self.press
            && let Some((row, col)) = self.cell_at(pane_id, point)
            && self.app.pointer_move(pane_id, row, col)
        {
            return true;
        }
        if self.press.is_none()
            && !self.modal()
            && let Some(UiAction::PaneBody(pane_id)) =
                canvas::hit_at(&self.hits, point).map(|h| h.action.clone())
            && let Some((row, col)) = self.cell_at(pane_id, point)
        {
            self.app.pointer_hover(pane_id, row, col);
        }
        before != self.hovered()
    }

    /// I-beam over a terminal grid (selection works there), arrow elsewhere.
    fn sync_cursor(&mut self, point: (f32, f32)) {
        let over_grid = !self.modal()
            && self
                .bodies
                .iter()
                .any(|(_, body)| canvas::contains(*body, point));
        let icon = if over_grid {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        };
        self.set_cursor(icon);
    }

    fn set_cursor(&mut self, icon: CursorIcon) {
        if self.cursor != icon {
            self.cursor = icon;
            self.requests.push(WindowRequest::SetCursor(icon));
        }
    }

    fn hovered(&self) -> Option<usize> {
        let p = self.pointer.pos?;
        self.hits.iter().rposition(|h| canvas::contains(h.rect, p))
    }

    /// `delta_y` is in logical pixels for both line and pixel wheels (a line is 32 px).
    fn scroll(&mut self, point: (f32, f32), delta_y: f32) -> bool {
        if delta_y == 0.0 || self.modal() {
            return false;
        }
        if let Some(UiAction::PaneBody(pane_id)) =
            canvas::hit_at(&self.hits, point).map(|h| h.action.clone())
        {
            self.app.scroll(pane_id, if delta_y > 0.0 { 3 } else { -3 });
            return false;
        }
        let Some(m) = self.sidebar else {
            return false;
        };
        let (offset, max) = if canvas::contains(m.tree, point) {
            (&mut self.tree_scroll, m.tree_max())
        } else if canvas::contains(m.recent, point) {
            (&mut self.recent_scroll, m.recent_max())
        } else if canvas::contains(m.agents, point) {
            (&mut self.agent_scroll, m.agent_max())
        } else {
            return false;
        };
        let next = (*offset - delta_y).clamp(0.0, max);
        let changed = next != *offset;
        *offset = next;
        changed
    }

    // ── Keyboard ────────────────────────────────────────────────────────────────────

    fn named(key: PlatformKey) -> Option<TerminalKey> {
        Some(match key {
            PlatformKey::Tab => TerminalKey::Tab,
            PlatformKey::Enter => TerminalKey::Enter,
            PlatformKey::Escape => TerminalKey::Escape,
            PlatformKey::ArrowLeft => TerminalKey::Left,
            PlatformKey::ArrowRight => TerminalKey::Right,
            PlatformKey::ArrowUp => TerminalKey::Up,
            PlatformKey::ArrowDown => TerminalKey::Down,
            PlatformKey::PageUp => TerminalKey::PageUp,
            PlatformKey::PageDown => TerminalKey::PageDown,
            PlatformKey::Insert => TerminalKey::Insert,
            PlatformKey::Backspace => TerminalKey::Backspace,
            PlatformKey::Delete => TerminalKey::Delete,
            PlatformKey::Home => TerminalKey::Home,
            PlatformKey::End => TerminalKey::End,
            PlatformKey::Function(n) => TerminalKey::Function(n),
            PlatformKey::Space | PlatformKey::Other => return None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn terminal_key(
        &mut self,
        key: PlatformKey,
        text: Option<&str>,
        character: Option<&str>,
        (ctrl, alt, shift): (bool, bool, bool),
        repeat: bool,
    ) {
        if let Some(named) = Self::named(key) {
            self.app
                .key(KeyInput::Named(named), ctrl, alt, shift, repeat);
            return;
        }
        if ctrl || alt {
            // Ctrl turns the key text into a control character; the chord needs the letter.
            if let Some(c) = character.or(text) {
                let c = if key == PlatformKey::Space { " " } else { c };
                self.app.key(KeyInput::Text(c), ctrl, alt, shift, repeat);
            }
            return;
        }
        // winit can drop `text` when another key message is queued ahead of WM_CHAR;
        // `character` still names the key, so the typed character is not lost.
        let space = (key == PlatformKey::Space && self.preedit.is_empty()).then_some(" ");
        if let Some(text) = super::input::fallback_text(text, character.or(space), shift) {
            self.app.text(&text);
        }
    }

    fn dialog_key(
        &mut self,
        key: PlatformKey,
        text: Option<&str>,
        character: Option<&str>,
        ctrl: bool,
    ) {
        let paste = ctrl && character.is_some_and(|c| c.eq_ignore_ascii_case("v"));
        if paste {
            let clip = self.clipboard.as_ref().and_then(|c| c.get_text().ok());
            if let (Dialog::Rename(field), Some(clip)) = (&mut self.dialog, clip) {
                let line = clip.lines().next().unwrap_or_default().to_owned();
                insert(field, &line);
            }
            return;
        }
        if key == PlatformKey::Escape {
            self.run_action(UiAction::CloseDialog);
            return;
        }
        match &mut self.dialog {
            Dialog::Rename(field) => {
                if key == PlatformKey::Enter {
                    self.submit_rename();
                } else {
                    rename_key(field, key, if ctrl { None } else { text });
                }
            }
            Dialog::Quit if key == PlatformKey::Enter => self.run_action(UiAction::QuitAll),
            Dialog::About | Dialog::Settings | Dialog::Machines if key == PlatformKey::Enter => {
                self.run_action(UiAction::CloseDialog);
            }
            Dialog::ClosePane { .. } if key == PlatformKey::Enter => {
                self.run_action(UiAction::CloseDialog);
            }
            _ => {}
        }
    }

    // ── Clipboard and background work ───────────────────────────────────────────────

    fn serve_clipboard(&mut self) {
        if let Some(text) = self.app.copy_request.take() {
            let result = match &self.clipboard {
                Some(clipboard) => clipboard.set_text(&text),
                None => Err("unavailable".into()),
            };
            if let Err(error) = result {
                self.app.local_notice = Some(format!("clipboard: {error}"));
            }
        }
        match self.app.paste_request.take() {
            Some(PasteRequest::Text) => {
                let text = self.clipboard.as_ref().and_then(|c| c.get_text().ok());
                let text = text.filter(|t| !t.is_empty());
                let pasted = text.is_some();
                if let Some(text) = text {
                    self.app.text(&text);
                }
                self.app.paste_finished(pasted);
            }
            Some(PasteRequest::Agent(target, kind)) => {
                let tx = self.clipboard_paths.0.clone();
                let remote = self.remote.clone();
                let spawned = std::thread::Builder::new()
                    .name("crewdesk-clipboard-agent".into())
                    .spawn(move || {
                        let result = crate::desktop_backend::clipboard_agent(&target);
                        let _ = tx.send(ClipboardResult::Agent(target, kind, result));
                        remote.wake();
                    });
                if let Err(error) = spawned {
                    self.app.local_notice = Some(format!("clipboard: {error}"));
                }
            }
            Some(PasteRequest::Paths(target, notice)) => self.read_clipboard_paths(target, notice),
            None => {}
        }
    }

    fn read_clipboard_paths(&mut self, target: GridTarget, notice: String) {
        let tx = self.clipboard_paths.0.clone();
        let remote = self.remote.clone();
        let read = self.clipboard_reader;
        let spawned = std::thread::Builder::new()
            .name("crewdesk-clipboard-paths".into())
            .spawn(move || {
                let result = read();
                let _ = tx.send(ClipboardResult::Paths(target, notice, result));
                remote.wake();
            });
        if let Err(error) = spawned {
            self.app.local_notice = Some(format!("clipboard: {error}"));
        }
    }

    /// Close the rename dialog once the daemon applied the new name.
    fn sync_rename(&mut self) {
        if matches!(self.dialog, Dialog::Rename(_)) && self.app.rename_tab.is_none() {
            self.set_dialog(Dialog::None);
        }
    }

    /// Animate working state in the sidebar, tabs and pane headers; idle, unfocused
    /// and modal windows do not acquire a state-animation poll.
    fn agent_timer_running(&self) -> bool {
        self.app.window_focused
            && !self.modal()
            && (self
                .app
                .state
                .agents
                .iter()
                .any(|a| a.state == PaneState::Working)
                || self.app.state.frame.as_deref().is_some_and(|f| {
                    f.tabs.iter().any(|t| {
                        f.active_workspace.is_none_or(|w| t.workspace_id == w)
                            && t.state == Some(crate::desktop_protocol::PaneState::Working)
                    })
                }))
    }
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
        let mut changed = false;
        if self.remote.activate.swap(false, Ordering::SeqCst) {
            self.requests.push(WindowRequest::Focus);
        }
        while let Ok(result) = self.clipboard_paths.1.try_recv() {
            match result {
                ClipboardResult::Agent(target, kind, result) => {
                    self.app.paste_agent_ready(target, kind, result);
                }
                ClipboardResult::Paths(target, notice, result) => {
                    if self.app.paths_ready(target, result) {
                        self.app.local_notice = Some(notice);
                    }
                }
            }
            changed = true;
            // Dispatch this resolved request before another result can replace its slot.
            self.serve_clipboard();
        }
        changed |= self.app.poll();
        self.sync_rename();
        self.serve_clipboard();
        changed
    }

    fn take_window_requests(&mut self, _window: WindowId) -> Vec<WindowRequest> {
        std::mem::take(&mut self.requests)
    }

    fn event(&mut self, event: PlatformEvent) -> bool {
        let redraw = match event {
            PlatformEvent::Resized { .. } => true,
            PlatformEvent::PointerMoved { x, y, .. } => self.pointer_moved((x, y)),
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
                if key == PlatformKey::Escape && self.cancel_drag() {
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
                    self.dialog_key(key, text.as_deref(), character.as_deref(), ctrl);
                } else {
                    let had = self.app.selection.is_some();
                    self.terminal_key(
                        key,
                        text.as_deref(),
                        character.as_deref(),
                        (ctrl, alt, shift),
                        repeat,
                    );
                    let _ = had;
                }
                true
            }
            PlatformEvent::Key { shift, .. } => {
                self.shift = shift;
                false
            }
            PlatformEvent::ImePreedit { text, .. } => {
                match &mut self.dialog {
                    Dialog::Rename(field) => field.preedit = text,
                    _ => {
                        // Tell the daemon while a composition is open, so AutoFocus does
                        // not move the pane away mid-word.
                        let composing = !text.is_empty();
                        if composing == self.preedit.is_empty() && self.dialog == Dialog::None {
                            self.app.composition(composing);
                        }
                        self.preedit = text;
                    }
                }
                true
            }
            PlatformEvent::ImeCommit { text, .. } => {
                match &mut self.dialog {
                    Dialog::Rename(field) => {
                        field.preedit.clear();
                        insert(field, &text);
                    }
                    Dialog::None => {
                        if !self.preedit.is_empty() {
                            self.app.composition(false);
                        }
                        self.preedit.clear();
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
                self.app.window_focused = false;
                self.app.sync_caret();
                self.clear_preedit();
                self.cancel_drag();
                true
            }
            PlatformEvent::FocusChanged { .. } => {
                self.app.window_focused = true;
                self.app.wake_caret();
                true
            }
            _ => false,
        };
        self.serve_clipboard();
        redraw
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
        } else {
            self.agent_timer_running().then_some(Duration::from_secs(1))
        }
    }

    fn background_tick(&mut self) -> bool {
        let caret = self.app.caret_tick();
        let agents =
            self.agent_timer_running() && self.last_agent_tick.elapsed() >= Duration::from_secs(1);
        if agents {
            self.last_agent_tick = Instant::now();
        }
        caret || agents
    }

    fn frame(&mut self, context: FrameContext) -> Scene {
        if self.window.is_none() {
            self.window = Some(context.window);
            self.requests.push(WindowRequest::SetImeAllowed(true));
        }
        self.size = (context.logical_width, context.logical_height);
        self.painter.begin_frame(context.scale_factor);
        self.paint(context.logical_width, context.logical_height)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_model::{AgentRow, DesktopBackend};

    struct FakeBackend(Arc<Mutex<Vec<GuiAction>>>);

    impl DesktopBackend for FakeBackend {
        fn poll(&mut self) -> Option<crate::desktop_model::GuiState> {
            None
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            self.0.lock().unwrap().push(action);
            Ok(())
        }
    }

    fn host() -> (Host, Arc<Mutex<Vec<GuiAction>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut app = App::new(Box::new(FakeBackend(sent.clone())), false);
        app.state.frame = Some(Arc::new(super::super::snapshot::sample_frame()));
        app.state.agents = vec![AgentRow {
            pane_id: 1,
            tab_id: 1,
            title: "Review changes".into(),
            state: PaneState::Working,
        }];
        (
            Host::new(app, Remote::default(), WindowConfig::default()),
            sent,
        )
    }

    #[test]
    fn chrome_projection_starts_collapsed_and_uses_existing_agent_metadata() {
        let (mut host, _) = host();
        let model = host.chrome_model(false);
        assert!(model.tree.iter().all(|w| !w.expanded));
        let agent = &model.agents[0];
        assert_eq!(agent.agent.as_deref(), Some("codex"));
        assert_eq!(agent.project, "CrewDesk");
        assert_eq!(agent.title, "Review changes");
        assert_eq!(agent.observed_secs, 0);
        host.run_action(UiAction::ToggleNode(NodeKey::Workspace(1)));
        assert!(host.chrome_model(false).tree[0].expanded);
        host.run_action(UiAction::ToggleNode(NodeKey::Workspace(1)));
        assert!(!host.chrome_model(false).tree[0].expanded);
    }

    #[test]
    fn resolved_agent_pastes_are_not_lost_in_one_wake() {
        for second_agent in [Some("codex"), None] {
            let (mut host, sent) = host();
            host.clipboard_reader = || Ok(Some(vec![PathBuf::from("C:/queued image.png")]));
            let frame = host.app.state.frame.as_ref().unwrap();
            let target = |index: usize| GridTarget {
                daemon_epoch: frame.daemon_epoch.clone(),
                pane_id: frame.panes[index].pane_id,
                grid_epoch: frame.panes[index].grid_epoch,
            };
            let first = target(0);
            let second = target(1);
            host.clipboard_paths
                .0
                .send(ClipboardResult::Agent(
                    first.clone(),
                    crate::clipboard::ClipboardKind::Image,
                    Ok(None),
                ))
                .unwrap();
            host.clipboard_paths
                .0
                .send(ClipboardResult::Agent(
                    second.clone(),
                    crate::clipboard::ClipboardKind::Image,
                    Ok(second_agent.map(str::to_owned)),
                ))
                .unwrap();
            host.wake();
            // A fast reader may already have been consumed by that same wake.
            while sent.lock().unwrap().len() < 2 {
                let result = host
                    .clipboard_paths
                    .1
                    .recv_timeout(Duration::from_secs(2))
                    .expect("every resolved path paste must reach its target");
                host.clipboard_paths.0.send(result).unwrap();
                host.wake();
            }
            let actions = sent.lock().unwrap();
            assert_eq!(
                actions.len(),
                2,
                "both user paste gestures must reach their original targets"
            );
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, GuiAction::Paste { target, .. } if target == &first))
            );
            if second_agent.is_some() {
                assert!(
                    actions
                        .iter()
                        .any(|a| matches!(a, GuiAction::Key { target, .. } if target == &second))
                );
            } else {
                assert!(
                    actions
                        .iter()
                        .any(|a| matches!(a, GuiAction::Paste { target, .. } if target == &second))
                );
            }
        }
    }

    #[test]
    fn local_elapsed_resets_on_state_change_absence_and_daemon_epoch() {
        let (mut host, _) = host();
        host.chrome_model(false);
        host.agent_observations.1.get_mut(&1).unwrap().1 = Instant::now() - Duration::from_secs(65);
        assert!(host.chrome_model(false).agents[0].observed_secs >= 65);
        host.app.state.agents[0].state = PaneState::Blocked;
        let blocked = host.chrome_model(false);
        assert_eq!(blocked.agents[0].state, PaneState::Blocked);
        assert_eq!(blocked.agents[0].observed_secs, 0);
        host.agent_observations.1.get_mut(&1).unwrap().1 = Instant::now() - Duration::from_secs(65);
        Arc::make_mut(host.app.state.frame.as_mut().unwrap()).daemon_epoch = "replacement".into();
        assert_eq!(host.chrome_model(false).agents[0].observed_secs, 0);
        host.app.state.agents.clear();
        host.chrome_model(false);
        assert!(host.agent_observations.1.is_empty());
    }

    #[test]
    fn moving_inside_a_header_repaints_state_hover_without_a_timer() {
        let (mut host, _) = host();
        host.app.window_focused = false;
        host.app.sync_caret();
        host.paint(1280.0, 800.0);
        assert!(host.background_poll_interval().is_none());
        let frame = host
            .hits
            .iter()
            .find(|h| h.action == UiAction::FocusPane(1))
            .unwrap()
            .rect;
        let close = host
            .hits
            .iter()
            .find(|h| h.action == UiAction::ClosePane(1))
            .unwrap()
            .rect;
        let title = (frame[0] + 70.0, frame[1] + 13.0);
        let state = (close[0] - 15.0, frame[1] + 13.0);
        host.pointer.pos = Some(title);
        assert!(
            host.pointer_moved(state),
            "entering the state glyph requests a frame"
        );
        assert!(
            host.pointer_moved(title),
            "leaving the state glyph removes its label"
        );
    }

    #[test]
    fn agent_timer_requires_visible_working_agent_and_stops_for_idle_or_modal() {
        let (mut host, _) = host();
        for tab in &mut Arc::make_mut(host.app.state.frame.as_mut().unwrap()).tabs {
            tab.state = None;
        }
        assert!(host.agent_timer_running());
        host.app.state.agents[0].state = PaneState::Blocked;
        assert!(!host.agent_timer_running());
        host.app.state.agents[0].state = PaneState::Idle;
        assert!(!host.agent_timer_running());
        host.app.state.agents[0].state = PaneState::Working;
        host.sidebar_open = false;
        assert!(
            host.agent_timer_running(),
            "header and tab animation remains visible without the sidebar"
        );
        host.app.state.agents[0].state = PaneState::Idle;
        Arc::make_mut(host.app.state.frame.as_mut().unwrap()).tabs[0].state =
            Some(PaneState::Working);
        assert!(
            host.agent_timer_running(),
            "a working tab also animates when its idle pane is zoomed"
        );
        host.sidebar_open = true;
        host.app.window_focused = false;
        assert!(!host.agent_timer_running());
        host.app.window_focused = true;
        host.set_dialog(Dialog::Settings);
        assert!(!host.agent_timer_running());
    }

    #[test]
    fn workspace_selection_uses_switch_tab_and_recent_toggle_is_local() {
        let (mut host, sent) = host();
        Arc::make_mut(host.app.state.frame.as_mut().unwrap()).active_tab = Some(2);
        host.run_action(UiAction::SelectWorkspace(1));
        assert!(matches!(
            sent.lock().unwrap().last(),
            Some(GuiAction::SwitchTab { tab_id: 2 })
        ));
        host.run_action(UiAction::SelectWorkspace(2));
        assert_eq!(
            sent.lock().unwrap().len(),
            1,
            "no fabricated tab for an empty workspace"
        );
        assert!(host.app.local_notice.as_deref().unwrap().contains("no tab"));
        host.run_action(UiAction::ToggleRecent);
        assert!(host.chrome_model(false).recent_collapsed);
        host.run_action(UiAction::ToggleRecent);
        assert!(!host.chrome_model(false).recent_collapsed);
    }

    #[test]
    fn settings_and_machines_are_real_modal_entries_without_backend_execution() {
        let (mut host, sent) = host();
        host.run_action(UiAction::OpenSettings);
        assert_eq!(host.dialog, Dialog::Settings);
        assert!(host.app.modal);
        host.run_action(UiAction::ToggleLanguage);
        assert!(host.app.zh);
        let size = host.painter.mono_size;
        host.run_action(UiAction::FontZoom(1));
        assert!(host.painter.mono_size > size);
        host.run_action(UiAction::ToggleSnap);
        assert!(!host.app.snap);
        host.run_action(UiAction::OpenMachines);
        assert_eq!(host.dialog, Dialog::Machines);
        host.dialog_key(PlatformKey::Escape, None, None, false);
        assert_eq!(host.dialog, Dialog::None);
        assert!(!host.app.modal);
        assert!(sent.lock().unwrap().is_empty());
    }

    fn field(text: &str) -> RenameField {
        RenameField {
            text: text.into(),
            caret: text.chars().count(),
            ..RenameField::default()
        }
    }

    #[test]
    fn rename_edits_by_char_not_byte() {
        let mut f = field("注音ab");
        rename_key(&mut f, PlatformKey::Backspace, None);
        assert_eq!((f.text.as_str(), f.caret), ("注音a", 3));
        rename_key(&mut f, PlatformKey::Home, None);
        rename_key(&mut f, PlatformKey::Delete, None);
        assert_eq!((f.text.as_str(), f.caret), ("音a", 0));
        rename_key(&mut f, PlatformKey::ArrowRight, None);
        rename_key(&mut f, PlatformKey::Other, Some("新"));
        assert_eq!((f.text.as_str(), f.caret), ("音新a", 2));
        rename_key(&mut f, PlatformKey::Other, Some("\u{3}"));
        assert_eq!(f.text, "音新a", "control characters are not inserted");
        rename_key(&mut f, PlatformKey::End, None);
        rename_key(&mut f, PlatformKey::ArrowRight, None);
        assert_eq!(f.caret, 3);
    }

    #[test]
    fn named_keys_cover_navigation_and_function_keys() {
        assert_eq!(Host::named(PlatformKey::ArrowUp), Some(TerminalKey::Up));
        assert_eq!(
            Host::named(PlatformKey::Function(12)),
            Some(TerminalKey::Function(12))
        );
        assert_eq!(Host::named(PlatformKey::Insert), Some(TerminalKey::Insert));
        assert_eq!(Host::named(PlatformKey::Space), None);
        assert_eq!(Host::named(PlatformKey::Other), None);
    }
}
