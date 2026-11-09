//! The AcmeUI `Application`: owns the controller, paints each frame and routes platform
//! events to it. Runs on the UI thread; other threads reach it only through the `Waker`.
use super::app::{App, PasteRequest, tab_pane_key};
use super::canvas::{self, Canvas, Direction, Hit, Pointer, UiAction};
use super::chrome;
use super::controller;
use super::drag::HeaderDrag;
use super::frame;
use super::input::KeyInput;
use super::lan;
use super::launch;
use super::model::{
    AgentModel, ChromeModel, Dialog, HostBadge, MenuKind, MenuState, NewTabMenu, NodeKey,
    RecentGroup, RenameField, TabModel,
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
    /// Captured divider press, independent of later hit-test/daemon frames.
    Resize(ResizeDrag),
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
    hits: Vec<Hit>,
    /// Grid rects of the panes painted last frame, for pointer -> cell mapping.
    bodies: Vec<(u64, [f32; 4])>,
    /// Sidebar scroll areas painted last frame; the wheel scrolls the one it is over.
    sidebar: Option<sidebar::SidebarMetrics>,
    press: Option<Press>,
    pane_resize: ResizeState,
    last_tab_click: Option<(u64, Instant)>,
    sidebar_open: bool,
    dialog: Dialog,
    lan_jobs: lan::Jobs,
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
    /// The window is maximized, as last reported by `PlatformEvent::MaximizedChanged`.
    maximized: bool,
    /// The open `▾` new-tab menu or `⋯` overflow menu, with its keyboard selection.
    menu: Option<MenuState>,
    /// Recent titlebar clicks, for double-click to maximize.
    title_clicks: frame::TitleClicks,
    /// CrewDesk owns the caption and resize edges (true on Windows, `custom_caption`).
    own_caption: bool,
    floats: subagent_float::Floats,
    controller_jobs: controller::Jobs,
    /// The controller dialog's state while it is closed; a run continues behind it.
    controller_panel: Option<Box<controller::Panel>>,
    launches: launch::Launches,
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
            pane_resize: ResizeState::default(),
            last_tab_click: None,
            sidebar_open: true,
            dialog: Dialog::None,
            lan_jobs: lan::Jobs::default(),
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
            maximized: false,
            menu: None,
            title_clicks: frame::TitleClicks::default(),
            own_caption: cfg!(windows),
            floats: subagent_float::Floats::default(),
            controller_jobs: controller::Jobs::default(),
            controller_panel: None,
            launches: launch::Launches::default(),
        }
    }

    /// CrewDesk draws its own caption buttons, resize edges and titlebar drag only on Windows,
    /// where the window is created without decorations (see `mod.rs`). Elsewhere the native
    /// frame does all of that and the titlebar is inert.
    fn custom_caption(&self) -> bool {
        self.own_caption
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
        if let Some(field) = lan::editable_field(&mut self.dialog) {
            field.preedit.clear();
        }
    }

    fn modal(&self) -> bool {
        self.dialog != Dialog::None
    }

    fn set_dialog(&mut self, dialog: Dialog) {
        self.cancel_drag();
        self.clear_preedit();
        self.lan_jobs.close();
        if matches!(self.dialog, Dialog::Lan(_) | Dialog::Machines(_)) {
            // Painter's shape keys retain their source strings; purge secrets on close.
            self.painter.set_families(Fonts::platform(self.app.zh));
        }
        if let Dialog::Controller(panel) = &self.dialog {
            self.controller_panel = Some(panel.clone());
        }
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
        let tab_host = s
            .hubs
            .iter()
            .find(|hub| hub.id == s.active_hub && hub.lan)
            .map(|hub| HostBadge {
                name: hub.label.clone(),
                hue: chrome::host_hue(&hub.label),
            });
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
                        host: tab_host.clone(),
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
            maximized: self.maximized,
            window_focused: self.app.window_focused,
            custom_caption: self.custom_caption(),
            // The daemon advertises `close_tab` (desktop_backend hello); an older daemon
            // answers the action with "not supported" instead of closing anything.
            can_close_tab: true,
            menu: self.menu,
            new_tab_menu: NewTabMenu::from_hubs(&s.hubs),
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
        self.floats.sync(&self.app.state);
        self.floats.set_cancellable(self.launches.keys());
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
        let frames: Vec<_> = panes
            .iter()
            .map(|p| (p.pane_id, offset(p.frame, origin)))
            .collect();
        // Above the panes, below every menu and dialog.
        subagent_float::paint(
            &mut canvas,
            &self.floats,
            &self.app.state,
            &frames,
            layout.panes,
        );
        chrome::statusbar(&mut canvas, layout.statusbar, &model);
        // Drawn after the panes so its tooltips sit on top; its hits do not overlap theirs.
        let title_h = layout.titlebar[3];
        chrome::titlebar(&mut canvas, layout.titlebar, &model);
        if model.custom_caption {
            chrome::caption_buttons(&mut canvas, width, &model);
        }
        if model.menu.is_some() {
            chrome::menu(&mut canvas, [0.0, 0.0, width, height], &model);
        }
        // Dialogs cover the body only, so the titlebar keeps its drag area and caption buttons.
        let body = [0.0, title_h, width, (height - title_h).max(0.0)];
        if let Some(rect) = chrome::dialog(&mut canvas, body, &model) {
            ime = Some(rect);
        }
        // The 1px outline hides the DWM shadow edge of a frameless window; a native frame has its own.
        if model.custom_caption {
            chrome::window_frame(&mut canvas, [0.0, 0.0, width, height], model.maximized);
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
        let buttons = self
            .hits
            .iter()
            .filter(|h| matches!(h.action, UiAction::ClosePane(_)))
            .map(|h| h.rect)
            .collect();
        self.pane_resize
            .refresh(&self.app.state, &frames, buttons, cell);
        self.bodies = bodies;
        self.ime_rect = ime;
        if let Some(point) = self.pointer.pos
            && self.press.is_none()
        {
            self.sync_cursor(point);
        }
        scene
    }

    // ── Actions ─────────────────────────────────────────────────────────────────────

    fn run_action(&mut self, action: UiAction) {
        // Any action outside the open menu's own controls dismisses the menu first.
        if self.menu.is_some() && !keeps_menu_open(&action) {
            self.menu = None;
        }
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
                lan::copy_invite(&mut self.dialog, self.clipboard.as_ref(), self.app.zh);
            }
            UiAction::Lan(action) => {
                self.lan_jobs
                    .start(&mut self.dialog, action, self.remote.clone(), self.app.zh);
            }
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
            UiAction::ResizeDirection(dir) => {
                self.resize_direction(dir, false, Instant::now());
            }
            UiAction::CloseFocusedPane => {
                if let Some(pane_id) = self.active_pane() {
                    self.ask_close_pane(pane_id);
                }
            }
            UiAction::CycleTab(forward) => {
                self.cycle_tab(forward);
            }
            UiAction::PaneBody(_) | UiAction::Swallow | UiAction::TitleDrag => {}
            UiAction::DismissSubagent(key) => {
                self.floats.dismiss(&self.app.state.active_hub, &key);
            }
            UiAction::SubagentCard { .. } => {}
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
            UiAction::CloseTab(tab_id) => self.ask_close_tab(tab_id),
            UiAction::ConfirmCloseTab(tab_id) => {
                self.set_dialog(Dialog::None);
                self.app.send(GuiAction::CloseTab {
                    tab_id,
                    confirmed: true,
                });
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
            UiAction::NewTabFrom(id) => {
                self.menu = None;
                let menu = NewTabMenu::from_hubs(&self.app.state.hubs);
                if menu
                    .entries
                    .iter()
                    .any(|entry| entry.id == id && entry.enabled)
                {
                    if id == "local:default" {
                        if self.app.state.active_hub != "local" {
                            self.app.send(GuiAction::SwitchHub {
                                hub: "local".into(),
                            });
                        }
                        self.app.send(GuiAction::NewTab);
                    } else if let Some((hub, profile)) = id.split_once('\u{1f}') {
                        if self.app.state.active_hub != hub {
                            self.app.send(GuiAction::SwitchHub { hub: hub.into() });
                        }
                        self.app.send(GuiAction::NewTabWith {
                            profile: (!profile.is_empty()).then(|| profile.into()),
                        });
                    }
                }
            }
            UiAction::SelectMenuItem(index) => self.select_menu_item(index),
        }
    }

    /// Drop a pane drag (Escape, focus loss, second button); never dispatch a swap/reset.
    fn cancel_drag(&mut self) -> bool {
        self.pane_resize.cancel();
        if !matches!(self.press, Some(Press::Header(_) | Press::Resize(_))) {
            return false;
        }
        self.press = None;
        self.pointer.pressed = false;
        self.set_cursor(CursorIcon::Default);
        true
    }

    fn resize_blocked(&self) -> bool {
        self.modal() || self.menu.is_some() || !self.preedit.is_empty()
    }

    fn send_final_resize(&mut self, action: GuiAction) {
        self.pane_resize.clear_pending();
        self.app.send(action.clone());
        if self.app.local_notice.as_deref() == Some(crate::desktop_model::RESIZE_QUEUE_FULL) {
            self.pane_resize.defer(&self.app.state, action);
            self.app.local_notice = None;
        }
    }

    fn retry_resize(&mut self) {
        let Some(action) = self.pane_resize.take_pending(&self.app.state) else {
            return;
        };
        let GuiAction::ResizePane {
            tab_id,
            pane_id,
            other_pane_id,
            dir,
            ..
        } = &action
        else {
            return;
        };
        let Some(frame) = self.app.state.frame.as_deref() else {
            return;
        };
        let find = |id| {
            frame
                .layouts
                .iter()
                .find(|r| r.tab_id == *tab_id && r.pane_id == id)
        };
        if find(*pane_id)
            .zip(find(*other_pane_id))
            .is_some_and(|(a, b)| super::pane_resize::adjacent(a, b, *dir))
        {
            self.send_final_resize(action);
        }
    }

    fn resize_direction(&mut self, dir: Direction, repeat: bool, now: Instant) -> bool {
        let Some(action) = self
            .pane_resize
            .keyboard(&self.app.state, self.resize_blocked(), dir)
        else {
            return false;
        };
        // A valid but throttled repeat is still handled, not typed into the terminal.
        if self.pane_resize.allow_key(repeat, now) {
            self.send_final_resize(action);
        }
        true
    }

    fn open_controller(&mut self) {
        let mut panel = self.controller_panel.take().unwrap_or_default();
        self.controller_jobs
            .load(&mut panel, self.remote.clone(), self.app.zh);
        self.set_dialog(Dialog::Controller(panel));
    }

    fn submit_launch(&mut self) {
        let zh = self.app.zh;
        let Dialog::Launch(state) = &mut self.dialog else {
            return;
        };
        let Some(parent) = state.parent.filter(|_| !state.unavailable) else {
            return;
        };
        let started = launch::validate(state, zh)
            .and_then(|argv| self.launches.start(parent, argv, self.remote.clone(), zh));
        match started {
            Ok(()) => self.set_dialog(Dialog::None),
            Err(message) => state.message = message,
        }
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
            UiAction::FontZoom(_)
                | UiAction::FocusDirection(_)
                | UiAction::ResizeDirection(_)
                | UiAction::CycleTab(_)
        );
        if repeat && !repeatable {
            return true;
        }
        match action {
            UiAction::FocusDirection(dir) => self.focus_direction(dir),
            UiAction::ResizeDirection(dir) => self.resize_direction(dir, repeat, Instant::now()),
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

    fn ask_close_tab(&mut self, tab_id: u64) {
        let frame = self.app.state.frame.as_deref();
        let title = frame
            .and_then(|f| f.tabs.iter().find(|t| t.tab_id == tab_id))
            .map_or_else(
                || {
                    let word = if self.app.zh { "分頁" } else { "Tab" };
                    format!("{word} {tab_id}")
                },
                |t| t.title.clone(),
            );
        // The daemon exits when its last tab closes, so the dialog must say so.
        let is_last =
            frame.is_some_and(|f| matches!(f.tabs.as_slice(), [only] if only.tab_id == tab_id));
        let panes = frame
            .filter(|f| f.active_tab == Some(tab_id))
            .map(|f| tab_pane_key(f).1.len())
            .filter(|&count| count > 0);
        self.set_dialog(Dialog::CloseTab {
            tab_id,
            title,
            panes,
            is_last,
        });
    }

    /// `▾` and `⋯` toggle their own menu; pressing the other one switches to it.
    fn toggle_menu(&mut self, kind: MenuKind) {
        self.cancel_drag();
        self.menu = match self.menu {
            Some(open) if open.kind == kind => None,
            _ => Some(MenuState { kind, selected: 0 }),
        };
    }

    /// Rows of the open menu, built from the same model the titlebar draws.
    fn current_menu_items(&mut self) -> Vec<chrome::MenuItem> {
        let Some(kind) = self.menu.map(|open| open.kind) else {
            return Vec::new();
        };
        let model = self.chrome_model(false);
        chrome::menu_items(kind, &model)
    }

    /// Runs row `index` of the open menu and closes the menu. Disabled rows do nothing.
    fn select_menu_item(&mut self, index: usize) {
        let items = self.current_menu_items();
        self.menu = None;
        if let Some(item) = items.get(index).filter(|item| item.enabled) {
            self.run_action(item.action.clone());
        }
    }

    /// Keys while a popup menu is open: arrows and Home/End move the selection, Enter runs
    /// it, Escape closes it. Every other key is swallowed, so none reaches the terminal.
    fn menu_key(&mut self, key: PlatformKey) {
        let Some(open) = self.menu else {
            return;
        };
        let enabled: Vec<bool> = self
            .current_menu_items()
            .iter()
            .map(|item| item.enabled)
            .collect();
        match key {
            PlatformKey::Escape => self.menu = None,
            PlatformKey::ArrowDown | PlatformKey::ArrowUp => {
                let forward = key == PlatformKey::ArrowDown;
                let next = frame::step_selection(&enabled, open.selected, forward);
                self.set_menu_selection(next);
            }
            PlatformKey::Home | PlatformKey::End => {
                let last = key == PlatformKey::End;
                if let Some(index) = frame::edge_selection(&enabled, last) {
                    self.set_menu_selection(index);
                }
            }
            PlatformKey::Enter => self.select_menu_item(open.selected),
            _ => {}
        }
    }

    fn set_menu_selection(&mut self, selected: usize) {
        if let Some(open) = &mut self.menu {
            open.selected = selected;
        }
    }

    /// The resize direction under `point`, when CrewDesk owns the window frame.
    fn resize_edge(&self, point: (f32, f32)) -> Option<acme_platform::ResizeEdge> {
        if !self.custom_caption() {
            return None;
        }
        frame::edge_at(self.size.0, self.size.1, point, self.maximized)
    }

    /// A second click on the same tab within the double-click time renames it.
    fn switch_tab(&mut self, tab_id: u64) {
        let now = Instant::now();
        match self.last_tab_click {
            Some((id, at)) if id == tab_id && now - at < frame::DOUBLE_CLICK => {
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
            Some(Press::Resize(drag)) if button == 0 => {
                if drag.valid(&self.app.state, self.resize_blocked()) {
                    if let Some(action) = self.pane_resize.release(drag, (x, y), Instant::now()) {
                        self.send_final_resize(action);
                    }
                } else {
                    self.pane_resize.cancel();
                }
                self.sync_cursor((x, y));
            }
            Some(Press::Resize(drag)) => self.press = Some(Press::Resize(drag)),
            // Another button released mid-drag: keep the drag.
            Some(Press::Header(drag)) => self.press = Some(Press::Header(drag)),
            // Released before the pointer travelled far enough to move the window: a click.
            Some(Press::Caption(press)) if button == 0 => {
                if self
                    .title_clicks
                    .click(Instant::now(), press.origin, frame::DOUBLE_CLICK)
                {
                    self.run_action(UiAction::WindowToggleMaximize);
                }
            }
            Some(Press::Caption(_) | Press::Chrome(_)) | None => {}
        }
        true
    }

    fn press_at(&mut self, point: (f32, f32), button: u16, name: &'static str) {
        // A second button during a pane drag cancels it instead of starting
        // something new under the pointer.
        if matches!(self.press, Some(Press::Header(_) | Press::Resize(_))) {
            self.cancel_drag();
            return;
        }
        // Resize bands come before hit testing, so they also work while a dialog is open.
        if button == 0
            && let Some(edge) = self.resize_edge(point)
        {
            self.requests.push(WindowRequest::DragResize(edge));
            // The OS move/resize loop takes the pointer and swallows the release.
            self.press = None;
            self.pointer.pressed = false;
            return;
        }
        if button == 0
            && let Some(boundary) =
                self.pane_resize
                    .hit(&self.app.state, self.resize_blocked(), point)
        {
            self.press = self.pane_resize.begin(boundary, point).map(Press::Resize);
            self.set_cursor(boundary.cursor());
            return;
        }
        self.pane_resize.cancel();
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
            // With native decorations the titlebar is not ours to drag: a press only dismisses
            // an open menu, as any click outside it does.
            Some(UiAction::TitleDrag) if !self.custom_caption() => {
                self.menu = None;
                None
            }
            // Only the press is recorded here; the window move starts once the pointer leaves
            // the threshold (see `caption_moved`), because the OS loop would eat the release.
            Some(UiAction::TitleDrag) if button == 0 => {
                self.menu = None;
                Some(Press::Caption(frame::TitlePress { origin: point }))
            }
            Some(UiAction::TitleDrag) if button == 1 => {
                self.requests.push(WindowRequest::ShowSystemMenu {
                    x: point.0,
                    y: point.1,
                });
                None
            }
            // Middle click on a tab closes it, like the tab's ×.
            Some(UiAction::SwitchTab(tab_id)) if button == 2 => {
                self.run_action(UiAction::CloseTab(tab_id));
                None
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

    /// A titlebar press becomes a window move once the pointer leaves the threshold. The OS
    /// move loop swallows the release, so the press is dropped at that point; a press whose
    /// button is already up never starts a move.
    fn caption_moved(&mut self, press: frame::TitlePress, point: (f32, f32)) {
        if !self.pointer.pressed {
            self.press = None;
        } else if frame::exceeds_threshold(press.origin, point) {
            self.press = None;
            self.pointer.pressed = false;
            self.requests.push(WindowRequest::DragMove);
        }
    }

    fn pointer_moved(&mut self, point: (f32, f32)) -> bool {
        let before = self.hovered();
        self.pointer.pos = Some(point);
        if let Some(Press::Caption(press)) = self.press {
            self.caption_moved(press, point);
        }
        if matches!(self.press, Some(Press::Resize(_))) {
            let blocked = self.resize_blocked();
            if let Some(Press::Resize(mut drag)) = self.press.take() {
                if !drag.valid(&self.app.state, blocked) {
                    self.pane_resize.cancel();
                    self.pointer.pressed = false;
                    self.set_cursor(CursorIcon::Default);
                    return true;
                }
                if let Some(action) = drag.moved(point, Instant::now()) {
                    self.app.send(action);
                    // Only a delivered newer motion supersedes an older final position.
                    if self.app.local_notice.is_none() {
                        self.pane_resize.clear_pending();
                    }
                }
                self.set_cursor(drag.boundary.cursor());
                self.press = Some(Press::Resize(drag));
            }
            return false; // Daemon frames drive painting; no speculative local layout.
        }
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
        // Hovering a menu row selects it, as the keyboard would.
        if let Some(open) = self.menu
            && let Some(UiAction::SelectMenuItem(index)) =
                canvas::hit_at(&self.hits, point).map(|h| h.action.clone())
            && open.selected != index
        {
            self.set_menu_selection(index);
            return true;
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
        if let Some(edge) = self.resize_edge(point) {
            self.set_cursor(frame::edge_cursor(edge));
            return;
        }
        if let Some(boundary) = self
            .pane_resize
            .hit(&self.app.state, self.resize_blocked(), point)
        {
            self.set_cursor(boundary.cursor());
            return;
        }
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
        if delta_y == 0.0 {
            return false;
        }
        if self.modal() {
            return super::dialogs::scroll_lan(&mut self.dialog, self.size.1, delta_y, self.app.zh);
        }
        match canvas::hit_at(&self.hits, point).map(|h| h.action.clone()) {
            Some(UiAction::PaneBody(pane_id)) => {
                self.app.scroll(pane_id, if delta_y > 0.0 { 3 } else { -3 });
                return false;
            }
            Some(UiAction::SubagentCard { key, rows }) => {
                let delta = if delta_y > 0.0 { 3 } else { -3 };
                return self
                    .floats
                    .scroll_content(&self.app.state.active_hub, &key, rows, delta);
            }
            _ => {}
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
            let machine = matches!(self.dialog, Dialog::Machines(_));
            if let (Some(field), Some(clip)) = (lan::editable_field(&mut self.dialog), clip) {
                let line = if machine {
                    field.machine_paste(&clip)
                } else {
                    clip.lines().next().unwrap_or_default().to_owned()
                };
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
            Dialog::Machines(state) if !state.busy => {
                if key == PlatformKey::Enter {
                    self.run_action(UiAction::Lan(lan::Action::Join));
                } else {
                    rename_key(&mut state.field, key, if ctrl { None } else { text });
                }
            }
            Dialog::Launch(state) => {
                if key == PlatformKey::Enter {
                    self.run_action(UiAction::SubmitLaunch);
                } else {
                    rename_key(&mut state.field, key, if ctrl { None } else { text });
                }
            }
            Dialog::Controller(panel)
                if panel.editing()
                    && !matches!(key, PlatformKey::PageUp | PlatformKey::PageDown) =>
            {
                if key == PlatformKey::Tab {
                    panel.next_field();
                } else {
                    rename_key(panel.field_mut(), key, if ctrl { None } else { text });
                }
            }
            Dialog::Lan(_) | Dialog::Controller(_) => {
                let delta = match key {
                    PlatformKey::ArrowUp => 32.0,
                    PlatformKey::ArrowDown => -32.0,
                    PlatformKey::PageUp => 200.0,
                    PlatformKey::PageDown => -200.0,
                    PlatformKey::Home => f32::MAX,
                    PlatformKey::End => -f32::MAX,
                    _ => 0.0,
                };
                super::dialogs::scroll_lan(&mut self.dialog, self.size.1, delta, self.app.zh);
            }
            Dialog::Quit if key == PlatformKey::Enter => self.run_action(UiAction::QuitAll),
            Dialog::About | Dialog::Settings if key == PlatformKey::Enter => {
                self.run_action(UiAction::CloseDialog);
            }
            Dialog::ClosePane { .. } | Dialog::CloseTab { .. } if key == PlatformKey::Enter => {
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
        let (launched, notice) = self.launches.poll(zh);
        changed |= launched;
        if notice.is_some() {
            self.app.local_notice = notice;
        }
        changed |= self.app.poll();
        self.retry_resize();
        if let Some(Press::Resize(drag)) = &self.press
            && !drag.valid(&self.app.state, self.resize_blocked())
        {
            changed |= self.cancel_drag();
        }
        self.sync_rename();
        self.serve_clipboard();
        changed
    }

    fn take_window_requests(&mut self, _window: WindowId) -> Vec<WindowRequest> {
        std::mem::take(&mut self.requests)
    }

    fn event(&mut self, event: PlatformEvent) -> bool {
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
                if self.menu.is_some() {
                    // An open menu takes every key, so none reaches the terminal or the dialog.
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
            // While a menu is open no composition starts and no committed text is typed; the
            // guards fall through to `_ => false`, so there is no redraw either.
            PlatformEvent::ImePreedit { text, .. } if self.menu.is_none() => {
                match &mut self.dialog {
                    Dialog::Rename(field) => field.preedit = text,
                    Dialog::Machines(state) if !state.busy => state.field.preedit = text,
                    Dialog::Controller(panel) if panel.editing() => {
                        panel.field_mut().preedit = text;
                    }
                    Dialog::Launch(state) => state.field.preedit = text,
                    Dialog::None => {
                        // Tell the daemon while a composition is open, so AutoFocus does
                        // not move the pane away mid-word.
                        let composing = !text.is_empty();
                        if composing == self.preedit.is_empty() {
                            self.app.composition(composing);
                        }
                        self.preedit = text;
                    }
                    _ => {}
                }
                true
            }
            PlatformEvent::ImeCommit { text, .. } if self.menu.is_none() => {
                match &mut self.dialog {
                    Dialog::Rename(field) => {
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
                if matches!(self.press, Some(Press::Caption(_))) {
                    self.press = None;
                }
                self.menu = None;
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
        changed | redraw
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
        let lan_changed = self
            .lan_jobs
            .tick(&mut self.dialog, self.remote.clone(), self.app.zh);
        caret || agents || lan_changed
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

    fn resize_host(snap: bool) -> (Host, Arc<Mutex<Vec<GuiAction>>>, (f32, f32)) {
        let (mut host, sent) = host();
        host.app.snap = snap;
        host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
        host.app.state.pane_resize = true;
        host.size = (1800.0, 1200.0); // `frame` normally sets this before painting.
        host.paint(1800.0, 1200.0);
        let frame = |id| {
            host.hits
                .iter()
                .find_map(|h| (h.action == UiAction::FocusPane(id)).then_some(h.rect))
                .expect("painted pane frame")
        };
        let left = frame(1);
        let right = frame(2);
        let gap = right[0] - (left[0] + left[2]);
        if snap {
            assert!(gap.abs() < 0.01, "snap fixture must use touching frames");
        } else {
            assert!(gap > 0.0, "plain fixture must have a gap");
        }
        let point = ((left[0] + left[2] + right[0]) / 2.0, left[1] + 50.0);
        sent.lock().unwrap().clear(); // Ignore the viewport request from initial paint.
        (host, sent, point)
    }

    struct QueueBackend {
        outgoing: std::sync::mpsc::SyncSender<GuiAction>,
        next: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
        switch_to: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
    }

    impl DesktopBackend for QueueBackend {
        fn poll(&mut self) -> Option<crate::desktop_model::GuiState> {
            self.next.lock().unwrap().take()
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            if let GuiAction::SwitchHub { hub } = &action {
                let next = self.switch_to.lock().unwrap().take().ok_or("Unknown hub")?;
                if next.active_hub != *hub {
                    return Err("Unknown hub".into());
                }
                *self.next.lock().unwrap() = Some(next);
                return Ok(());
            }
            let resize = matches!(action, GuiAction::ResizePane { .. });
            self.outgoing.try_send(action).map_err(|error| match error {
                std::sync::mpsc::TrySendError::Full(_) if resize => {
                    crate::desktop_model::RESIZE_QUEUE_FULL.into()
                }
                _ => "Desktop action queue unavailable".into(),
            })
        }
    }

    struct QueueFixture {
        host: Host,
        sender: std::sync::mpsc::SyncSender<GuiAction>,
        receiver: Receiver<GuiAction>,
        next: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
        switch_to: Arc<Mutex<Option<crate::desktop_model::GuiState>>>,
        point: (f32, f32),
        cell: f32,
    }

    impl QueueFixture {
        fn new() -> Self {
            let (mut host, _, point) = resize_host(false);
            let cell = host.app.cell.unwrap().0;
            let state = std::mem::take(&mut host.app.state);
            let (sender, receiver) = std::sync::mpsc::sync_channel(1);
            let next = Arc::new(Mutex::new(None));
            let switch_to = Arc::new(Mutex::new(None));
            let mut app = App::new(
                Box::new(QueueBackend {
                    outgoing: sender.clone(),
                    next: next.clone(),
                    switch_to: switch_to.clone(),
                }),
                false,
            );
            app.state = state;
            host.app = app;
            Self {
                host,
                sender,
                receiver,
                next,
                switch_to,
                point,
                cell,
            }
        }

        fn release(&mut self, cells: f32) {
            self.host.pointer_button(true, self.point, 0);
            assert!(matches!(self.host.press, Some(Press::Resize(_))));
            self.host
                .pointer_button(false, (self.point.0 + cells * self.cell, self.point.1), 0);
            assert!(self.host.pane_resize.has_pending());
        }

        fn fill(&mut self) {
            self.sender.try_send(GuiAction::NewPane).unwrap();
        }
    }

    fn key_release() -> PlatformEvent {
        let mut event = key_event(PlatformKey::ArrowRight);
        if let PlatformEvent::Key { pressed, .. } = &mut event {
            *pressed = false;
        }
        event
    }

    #[test]
    fn resize_mouse_routes_moves_release_and_double_click_through_backend() {
        for snap in [false, true] {
            let (mut host, sent, point) = resize_host(snap);
            host.pointer_moved(point);
            assert_eq!(host.cursor, CursorIcon::ResizeHorizontal);
            host.pointer_button(true, point, 0);
            assert!(matches!(host.press, Some(Press::Resize(_))));
            let cell = host.app.cell.unwrap().0;
            host.pointer_moved((point.0 + cell, point.1));
            host.pointer_button(false, (point.0 + 2.0 * cell, point.1), 0);
            let actions = sent.lock().unwrap();
            assert!(matches!(actions.as_slice(), [
                GuiAction::ResizePane { pane_id: 1, other_pane_id: 2, position: Some(first), .. },
                GuiAction::ResizePane { pane_id: 1, other_pane_id: 2, position: Some(last), .. },
            ] if (*first - 61.0).abs() < 0.01 && (*last - 62.0).abs() < 0.01));
            drop(actions);
            sent.lock().unwrap().clear();
            for _ in 0..2 {
                host.pointer_button(true, point, 0);
                host.pointer_button(false, point, 0);
            }
            assert!(matches!(
                sent.lock().unwrap().as_slice(),
                [GuiAction::ResizePane { position: None, .. }]
            ));
        }
    }

    #[test]
    fn resize_header_close_and_focus_loss_do_not_steal_or_flush_gestures() {
        let (mut host, sent, point) = resize_host(true);
        let header = host
            .hits
            .iter()
            .find_map(|h| (h.action == UiAction::FocusPane(1)).then_some(h.rect))
            .unwrap();
        let header_point = (header[0] + header[2] - 1.0, header[1] + 10.0);
        host.pointer_button(true, header_point, 0);
        assert!(matches!(host.press, Some(Press::Header(_))));
        host.pointer_button(false, header_point, 0);
        let close = host
            .hits
            .iter()
            .find_map(|h| (h.action == UiAction::ClosePane(1)).then_some(h.rect))
            .unwrap();
        let close_point = (close[0] + close[2] / 2.0, close[1] + close[3] / 2.0);
        host.pointer_button(true, close_point, 0);
        host.pointer_button(false, close_point, 0);
        assert!(matches!(host.dialog, Dialog::ClosePane { pane_id: 1, .. }));
        host.set_dialog(Dialog::None);
        sent.lock().unwrap().clear();
        host.pointer_button(true, point, 0);
        assert!(matches!(host.press, Some(Press::Resize(_))));
        host.pointer_moved((point.0 + 12.0, point.1));
        sent.lock().unwrap().clear();
        host.event(PlatformEvent::FocusChanged {
            window: WindowId(1),
            gained: false,
            node_id: 0,
        });
        assert!(host.press.is_none());
        assert!(!host.pointer.pressed);
        host.pointer_button(false, (point.0 + 24.0, point.1), 0);
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn resize_shortcut_routes_only_when_capable_unzoomed_and_unblocked() {
        let (mut host, sent, _) = resize_host(false);
        let chord = || PlatformEvent::Key {
            window: WindowId(1),
            key: PlatformKey::ArrowRight,
            pressed: true,
            shift: true,
            ctrl: true,
            alt: true,
            meta: false,
            repeat: false,
            text: None,
            character: None,
        };
        host.event(chord());
        assert!(
            matches!(sent.lock().unwrap().as_slice(), [GuiAction::ResizePane { position: Some(p), .. }] if (*p - 62.0).abs() < 0.01)
        );
        sent.lock().unwrap().clear();
        host.app.state.pane_resize = false;
        host.event(chord());
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::Key {
                key: TerminalKey::Right,
                ..
            }]
        ));
        sent.lock().unwrap().clear();
        host.app.state.pane_resize = true;
        host.set_dialog(Dialog::About);
        host.event(chord());
        assert!(sent.lock().unwrap().is_empty());
        host.set_dialog(Dialog::None);
        host.menu = Some(MenuState {
            kind: MenuKind::Overflow,
            selected: 0,
        });
        host.event(chord());
        assert!(sent.lock().unwrap().is_empty());
        host.menu = None;
        Arc::make_mut(host.app.state.frame.as_mut().unwrap())
            .layouts
            .truncate(1);
        host.event(chord());
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::Key {
                key: TerminalKey::Right,
                ..
            }]
        ));
    }

    #[test]
    fn resize_shortcut_falls_back_to_terminal_when_no_action_is_possible() {
        for scenario in ["capability", "zoom", "single", "non-native"] {
            let (mut host, sent, _) = resize_host(false);
            match scenario {
                "capability" => host.app.state.pane_resize = false,
                "zoom" => {
                    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
                    frame.layouts.truncate(1);
                    frame.layouts[0].cols = frame.viewport.cols;
                }
                "single" => {
                    let frame = Arc::make_mut(host.app.state.frame.as_mut().unwrap());
                    frame.layouts.truncate(1);
                    frame.panes.truncate(1);
                    frame.layouts[0].cols = frame.viewport.cols;
                }
                "non-native" => {
                    Arc::make_mut(host.app.state.frame.as_mut().unwrap()).layouts[1].cols -= 1;
                }
                _ => unreachable!(),
            }
            for repeat in [false, true] {
                assert!(
                    !host.shortcut_key(UiAction::ResizeDirection(Direction::Right), repeat),
                    "{scenario}"
                );
                let mut event = key_event(PlatformKey::ArrowRight);
                if let PlatformEvent::Key {
                    shift,
                    ctrl,
                    alt,
                    repeat: key_repeat,
                    ..
                } = &mut event
                {
                    *shift = true;
                    *ctrl = true;
                    *alt = true;
                    *key_repeat = repeat;
                }
                host.event(event);
                assert!(
                    matches!(sent.lock().unwrap().as_slice(),
                    [GuiAction::Key { key: TerminalKey::Right, modifiers, repeat: sent_repeat, .. }]
                    if modifiers.shift && modifiers.control && modifiers.alt && *sent_repeat == repeat),
                    "{scenario}"
                );
                sent.lock().unwrap().clear();
            }
        }
    }

    #[test]
    fn resize_key_repeat_is_throttled_but_consumed() {
        let (mut host, sent, _) = resize_host(false);
        let now = Instant::now();
        assert!(host.resize_direction(Direction::Right, false, now));
        for ms in [10, 49, 50, 60, 100] {
            assert!(host.resize_direction(Direction::Right, true, now + Duration::from_millis(ms)));
        }
        assert_eq!(sent.lock().unwrap().len(), 3);
        assert!(
            sent.lock()
                .unwrap()
                .iter()
                .all(|action| matches!(action, GuiAction::ResizePane { .. }))
        );
        host.app.state.pane_resize = false;
        assert!(!host.shortcut_key(UiAction::ResizeDirection(Direction::Right), true));
    }

    #[test]
    fn resize_final_queue_full_retries_only_latest_on_platform_event() {
        let mut q = QueueFixture::new();
        q.fill();
        q.release(1.0);
        q.release(2.0);
        assert!(!q.host.event(key_release()));
        assert!(q.host.pane_resize.has_pending()); // Still full: retain the latest.
        assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
        assert!(!q.host.event(key_release()));
        assert!(matches!(q.receiver.try_recv().unwrap(),
            GuiAction::ResizePane { position: Some(position), .. } if (position - 62.0).abs() < 0.01));
        assert!(!q.host.pane_resize.has_pending());
        assert!(matches!(
            q.receiver.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
    }

    #[test]
    fn rejected_motion_keeps_pending_final_until_wake_retry() {
        let mut q = QueueFixture::new();
        q.fill();
        q.release(1.0);
        q.host.pointer_button(true, q.point, 0);
        assert!(matches!(q.host.press, Some(Press::Resize(_))));
        q.host.pointer_moved((q.point.0 + 2.0 * q.cell, q.point.1));
        assert!(q.host.pane_resize.has_pending());
        assert!(q.host.cancel_drag());
        assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
        assert!(!q.host.wake());
        assert!(matches!(q.receiver.try_recv().unwrap(),
            GuiAction::ResizePane { position: Some(position), .. } if (position - 61.0).abs() < 0.01));
        assert!(!q.host.pane_resize.has_pending());
    }

    #[test]
    fn resize_pending_drops_stale_target_and_preserves_poll_redraw() {
        for scenario in ["epoch", "workspace", "tab", "pane"] {
            let mut q = QueueFixture::new();
            q.fill();
            q.release(2.0);
            let mut next = q.host.app.state.clone();
            let frame = Arc::make_mut(next.frame.as_mut().unwrap());
            match scenario {
                "epoch" => frame.daemon_epoch.push_str("-new"),
                "workspace" => frame.active_workspace = Some(2),
                "tab" => frame.active_tab = Some(2),
                "pane" => frame.layouts[1].pane_id = 99,
                _ => unreachable!(),
            }
            *q.next.lock().unwrap() = Some(next);
            assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
            assert!(
                q.host.event(key_release()),
                "poll change must request redraw: {scenario}"
            );
            assert!(!q.host.pane_resize.has_pending(), "{scenario}");
            assert!(
                matches!(
                    q.receiver.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Empty)
                ),
                "{scenario}"
            );
        }
    }

    #[test]
    fn resize_pending_drops_on_hub_switch_even_with_same_epoch_and_ids() {
        let mut q = QueueFixture::new();
        q.fill();
        q.release(2.0);
        let mut next = q.host.app.state.clone();
        next.active_hub = "other-hub".into();
        *q.switch_to.lock().unwrap() = Some(next);
        q.host.app.send(GuiAction::SwitchHub {
            hub: "other-hub".into(),
        });
        assert!(q.host.app.local_notice.is_none());
        assert!(matches!(q.receiver.try_recv().unwrap(), GuiAction::NewPane));
        assert!(q.host.wake());
        assert!(!q.host.pane_resize.has_pending());
        assert!(matches!(
            q.receiver.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
    }

    #[test]
    fn resize_pending_does_not_retry_a_disconnected_queue() {
        let mut q = QueueFixture::new();
        q.fill();
        q.release(2.0);
        drop(q.receiver);
        q.host.event(key_release());
        assert!(!q.host.pane_resize.has_pending());
        assert_eq!(
            q.host.app.local_notice.as_deref(),
            Some("Desktop action queue unavailable")
        );
    }

    #[test]
    fn real_hubs_and_profiles_populate_new_tab_menu_with_local_fallback() {
        use crate::desktop_model::{ConnectionState, HubInfo};
        let (mut host, _) = host();
        let fallback = host.chrome_model(false).new_tab_menu;
        assert_eq!(fallback.entries.len(), 1);
        assert_eq!(fallback.entries[0].id, "local:default");
        assert!(fallback.entries[0].enabled);
        host.app.state.hubs = vec![
            HubInfo {
                id: "local".into(),
                label: "Local".into(),
                lan: false,
                connection: ConnectionState::Connected,
                profiles: vec!["local-work".into()],
            },
            HubInfo {
                id: "m1".into(),
                label: "devbox".into(),
                lan: true,
                connection: ConnectionState::Connected,
                profiles: vec!["cx1".into(), "cx2".into()],
            },
            HubInfo {
                id: "m2".into(),
                label: "offline".into(),
                lan: true,
                connection: ConnectionState::Unavailable,
                profiles: vec!["paused".into()],
            },
        ];
        let menu = host.chrome_model(false).new_tab_menu;
        assert_eq!(
            menu.entries
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            vec![
                "local:default",
                "local\u{1f}local-work",
                "m1\u{1f}",
                "m1\u{1f}cx1",
                "m1\u{1f}cx2",
                "m2\u{1f}",
                "m2\u{1f}paused"
            ]
        );
        assert!(menu.entries[..5].iter().all(|row| row.enabled));
        assert!(menu.entries[5..].iter().all(|row| !row.enabled));
    }

    #[test]
    fn opening_new_tab_menu_refreshes_hubs_but_closing_it_does_not() {
        let (mut host, sent) = host();
        host.run_action(UiAction::ToggleNewTabMenu);
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::RefreshHubs]
        ));
        host.run_action(UiAction::ToggleNewTabMenu);
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::RefreshHubs]
        ));
        host.run_action(UiAction::ToggleNewTabMenu);
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::RefreshHubs, GuiAction::RefreshHubs]
        ));
    }

    #[test]
    fn new_tab_menu_routes_real_hub_profile_and_ignores_disabled_or_unknown_rows() {
        use crate::desktop_model::{ConnectionState, HubInfo};
        let (mut host, sent) = host();
        host.app.state.hubs = vec![
            HubInfo {
                id: "m1".into(),
                label: "devbox".into(),
                lan: true,
                connection: ConnectionState::Connected,
                profiles: vec!["cx1".into()],
            },
            HubInfo {
                id: "m2".into(),
                label: "offline".into(),
                lan: true,
                connection: ConnectionState::Unavailable,
                profiles: vec!["paused".into()],
            },
        ];
        host.run_action(UiAction::NewTabFrom("m1\u{1f}cx1".into()));
        assert!(
            matches!(sent.lock().unwrap().as_slice(), [GuiAction::SwitchHub { hub }, GuiAction::NewTabWith { profile:Some(profile) }] if hub == "m1" && profile == "cx1")
        );
        sent.lock().unwrap().clear();
        host.run_action(UiAction::NewTabFrom("m2\u{1f}paused".into()));
        host.run_action(UiAction::NewTabFrom("unknown\u{1f}cx1".into()));
        assert!(sent.lock().unwrap().is_empty());
        host.app.state.active_hub = "m1".into();
        host.run_action(UiAction::NewTabFrom("m1\u{1f}".into()));
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::NewTabWith { profile: None }]
        ));
        sent.lock().unwrap().clear();
        host.run_action(UiAction::NewTabFrom("local:default".into()));
        assert!(
            matches!(sent.lock().unwrap().as_slice(), [GuiAction::SwitchHub { hub }, GuiAction::NewTab] if hub == "local")
        );
    }

    #[test]
    fn remote_tabs_receive_host_badges_and_local_tabs_do_not() {
        use crate::desktop_model::{ConnectionState, HubInfo};
        let (mut host, _) = host();
        host.app.state.hubs = vec![HubInfo {
            id: "m1".into(),
            label: "devbox".into(),
            lan: true,
            connection: ConnectionState::Connected,
            profiles: vec![],
        }];
        host.app.state.active_hub = "m1".into();
        let model = host.chrome_model(false);
        assert!(!model.tabs.is_empty());
        assert!(model.tabs.iter().all(|tab| tab.host
            == Some(HostBadge {
                name: "devbox".into(),
                hue: chrome::host_hue("devbox")
            })));
        host.app.state.active_hub = "local".into();
        assert!(
            host.chrome_model(false)
                .tabs
                .iter()
                .all(|tab| tab.host.is_none())
        );
    }

    #[test]
    fn every_enabled_real_new_tab_row_has_its_selection_hit() {
        use crate::desktop_model::{ConnectionState, HubInfo};
        let (mut host, _) = host();
        host.app.state.hubs = vec![
            HubInfo {
                id: "local".into(),
                label: "Local".into(),
                lan: false,
                connection: ConnectionState::Connected,
                profiles: vec!["cx".into()],
            },
            HubInfo {
                id: "m1".into(),
                label: "devbox".into(),
                lan: true,
                connection: ConnectionState::Connected,
                profiles: vec!["remote".into()],
            },
            HubInfo {
                id: "m2".into(),
                label: "offline".into(),
                lan: true,
                connection: ConnectionState::Unavailable,
                profiles: vec![],
            },
        ];
        open_new_tab_menu(&mut host);
        for (index, entry) in host
            .chrome_model(false)
            .new_tab_menu
            .entries
            .iter()
            .enumerate()
        {
            assert_eq!(
                host.hits
                    .iter()
                    .any(|hit| hit.action == UiAction::SelectMenuItem(index)),
                entry.enabled
            );
        }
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
        assert_eq!(host.dialog, Dialog::Machines(Default::default()));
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
    fn machines_field_reuses_char_editor_and_ime_without_terminal_input() {
        let (mut host, sent) = host();
        host.set_dialog(Dialog::Machines(lan::MachinesDialog {
            field: field("a"),
            ..Default::default()
        }));
        host.event(ime_preedit("ni"));
        let Dialog::Machines(state) = &host.dialog else {
            panic!("wrong dialog")
        };
        assert_eq!(state.field.preedit, "ni");
        host.event(ime_commit("你"));
        host.dialog_key(PlatformKey::ArrowLeft, None, None, false);
        host.dialog_key(PlatformKey::Backspace, None, None, false);
        host.dialog_key(PlatformKey::Other, Some("b"), None, false);
        let Dialog::Machines(state) = &host.dialog else {
            panic!("wrong dialog")
        };
        assert_eq!(state.field.text, "b你");
        assert_eq!(state.field.caret, 1);
        assert!(state.field.preedit.is_empty());
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn busy_machines_field_ignores_editing_ime_and_connect() {
        let (mut host, sent) = host();
        let state = lan::MachinesDialog {
            field: field("connection secret"),
            busy: true,
            ..Default::default()
        };
        host.set_dialog(Dialog::Machines(state.clone()));
        host.dialog_key(PlatformKey::Backspace, None, None, false);
        host.dialog_key(PlatformKey::Other, Some("x"), None, false);
        host.event(ime_preedit("ni"));
        host.event(ime_commit("你"));
        host.run_action(UiAction::Lan(lan::Action::Join));
        assert_eq!(host.dialog, Dialog::Machines(state));
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn closing_machines_discards_connection_field_and_ime() {
        let (mut host, sent) = host();
        host.set_dialog(Dialog::Machines(lan::MachinesDialog {
            field: field("lan://192.168.1.2:7420#012345#secret"),
            ..Default::default()
        }));
        host.event(ime_preedit("ni"));
        assert!(!format!("{:?}", host.dialog).contains("012345"));
        host.run_action(UiAction::CloseDialog);
        assert_eq!(host.dialog, Dialog::None);
        host.run_action(UiAction::OpenMachines);
        assert_eq!(host.dialog, Dialog::Machines(Default::default()));
        assert!(sent.lock().unwrap().is_empty());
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

    /// First point on the titlebar's middle row that the drag area (and nothing above it) owns.
    fn blank_titlebar_point(host: &Host) -> (f32, f32) {
        (0..1280)
            .step_by(2)
            .map(|x| (x as f32, 16.0))
            .find(|&p| {
                canvas::hit_at(&host.hits, p).map(|h| &h.action) == Some(&UiAction::TitleDrag)
            })
            .expect("the titlebar has a blank drag area")
    }

    fn key_event(key: PlatformKey) -> PlatformEvent {
        PlatformEvent::Key {
            window: WindowId(1),
            key,
            pressed: true,
            shift: false,
            ctrl: false,
            alt: false,
            meta: false,
            repeat: false,
            text: None,
            character: None,
        }
    }

    #[test]
    fn caption_actions_map_to_their_window_requests() {
        let (mut host, _) = host();
        host.run_action(UiAction::WindowMinimize);
        host.run_action(UiAction::WindowToggleMaximize);
        host.run_action(UiAction::WindowClose);
        assert_eq!(
            host.requests,
            vec![
                WindowRequest::Minimize,
                WindowRequest::ToggleMaximize,
                WindowRequest::Close,
            ]
        );
    }

    #[test]
    fn a_titlebar_press_moves_the_window_only_past_the_threshold_and_only_once() {
        let (mut host, _) = host();
        host.paint(1280.0, 800.0);
        let p = blank_titlebar_point(&host);
        // A small wobble before release is a click, never a move.
        let wobble = (p.0 + 2.0, p.1);
        host.pointer_button(true, p, 0);
        host.pointer_moved(wobble);
        host.pointer_button(false, wobble, 0);
        assert!(!host.requests.contains(&WindowRequest::DragMove));
        // Past the threshold: one move request, and the press is consumed.
        host.pointer_button(true, p, 0);
        host.pointer_moved((p.0 + 10.0, p.1));
        host.pointer_moved((p.0 + 20.0, p.1));
        let moves = host
            .requests
            .iter()
            .filter(|r| **r == WindowRequest::DragMove)
            .count();
        assert_eq!(moves, 1);
        assert!(host.press.is_none());
    }

    #[test]
    fn a_double_click_on_the_titlebar_requests_a_maximize_toggle() {
        let (mut host, _) = host();
        host.paint(1280.0, 800.0);
        let p = blank_titlebar_point(&host);
        for _ in 0..2 {
            host.pointer_button(true, p, 0);
            host.pointer_button(false, p, 0);
        }
        assert_eq!(host.requests, vec![WindowRequest::ToggleMaximize]);
    }

    #[test]
    fn a_right_click_on_the_titlebar_requests_the_system_menu_at_that_point() {
        let (mut host, _) = host();
        host.paint(1280.0, 800.0);
        let p = blank_titlebar_point(&host);
        host.pointer_button(true, p, 1);
        assert_eq!(
            host.requests,
            vec![WindowRequest::ShowSystemMenu { x: p.0, y: p.1 }]
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_press_on_the_window_edge_requests_a_resize_and_leaves_no_press_behind() {
        let (mut host, _) = host();
        host.size = (1280.0, 800.0);
        host.paint(1280.0, 800.0);
        host.pointer_button(true, (2.0, 300.0), 0);
        assert_eq!(
            host.requests,
            vec![WindowRequest::DragResize(acme_platform::ResizeEdge::West)]
        );
        assert!(host.press.is_none());
        assert!(!host.pointer.pressed);
    }

    #[cfg(windows)]
    #[test]
    fn hovering_a_window_corner_shows_the_diagonal_resize_cursor() {
        let (mut host, _) = host();
        host.size = (1280.0, 800.0);
        host.paint(1280.0, 800.0);
        host.pointer_moved((2.0, 2.0));
        assert_eq!(host.cursor, CursorIcon::ResizeNwSe);
    }

    #[test]
    fn maximized_changed_events_update_the_glyph_state() {
        let (mut host, _) = host();
        let event = |maximized| PlatformEvent::MaximizedChanged {
            window: WindowId(1),
            maximized,
        };
        assert!(host.event(event(true)));
        assert!(host.maximized);
        assert!(host.event(event(false)));
        assert!(!host.maximized);
    }

    #[test]
    fn an_open_menu_takes_every_key_and_escape_closes_it() {
        let (mut host, sent) = host();
        host.menu = Some(MenuState {
            kind: MenuKind::NewTab,
            selected: 0,
        });
        host.event(key_event(PlatformKey::Other));
        assert!(host.menu.is_some(), "a letter keeps the menu open");
        host.event(key_event(PlatformKey::Escape));
        assert!(host.menu.is_none());
        assert!(
            sent.lock().unwrap().is_empty(),
            "nothing reaches the terminal"
        );
    }

    #[test]
    fn new_tab_menu_runs_only_the_enabled_default_shell_row() {
        let (mut host, sent) = host();
        host.run_action(UiAction::ToggleNewTabMenu);
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::RefreshHubs]
        ));
        sent.lock().unwrap().clear();
        assert_eq!(host.menu.map(|m| m.kind), Some(MenuKind::NewTab));
        host.run_action(UiAction::NewTabFrom("local:claude".into()));
        assert!(host.menu.is_none());
        assert!(sent.lock().unwrap().is_empty());
        host.run_action(UiAction::ToggleNewTabMenu);
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::RefreshHubs]
        ));
        sent.lock().unwrap().clear();
        host.run_action(UiAction::NewTabFrom("local:default".into()));
        assert!(host.menu.is_none());
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::NewTab]
        ));
    }

    #[test]
    fn closing_a_tab_asks_first_and_then_sends_a_confirmed_close() {
        let (mut host, sent) = host();
        host.run_action(UiAction::CloseTab(1));
        assert!(matches!(host.dialog, Dialog::CloseTab { tab_id: 1, .. }));
        assert!(sent.lock().unwrap().is_empty());
        host.run_action(UiAction::ConfirmCloseTab(1));
        assert_eq!(host.dialog, Dialog::None);
        assert!(matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::CloseTab {
                tab_id: 1,
                confirmed: true
            }]
        ));
    }

    #[test]
    fn middle_click_on_a_tab_asks_to_close_that_tab() {
        let (mut host, _) = host();
        host.paint(1280.0, 800.0);
        let (tab_id, rect) = host
            .hits
            .iter()
            .find_map(|h| match h.action {
                UiAction::SwitchTab(id) => Some((id, h.rect)),
                _ => None,
            })
            .expect("the sample frame has a tab");
        let p = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        host.pointer_button(true, p, 2);
        assert!(matches!(
            host.dialog,
            Dialog::CloseTab { tab_id: id, .. } if id == tab_id
        ));
        host.pointer_button(false, p, 2);
        assert!(host.press.is_none());
    }

    #[test]
    fn losing_focus_drops_a_titlebar_press_and_closes_the_menu() {
        let (mut host, _) = host();
        host.paint(1280.0, 800.0);
        let p = blank_titlebar_point(&host);
        host.pointer_button(true, p, 0);
        host.menu = Some(MenuState {
            kind: MenuKind::Overflow,
            selected: 0,
        });
        host.event(PlatformEvent::FocusChanged {
            window: WindowId(1),
            gained: false,
            node_id: 0,
        });
        assert!(host.press.is_none());
        assert!(host.menu.is_none());
    }

    fn ime_commit(text: &str) -> PlatformEvent {
        PlatformEvent::ImeCommit {
            window: WindowId(1),
            text: text.into(),
        }
    }

    fn ime_preedit(text: &str) -> PlatformEvent {
        PlatformEvent::ImePreedit {
            window: WindowId(1),
            text: text.into(),
            cursor: None,
        }
    }

    #[test]
    fn ime_input_reaches_the_pane_when_no_menu_is_open() {
        let (mut host, sent) = host();
        host.event(ime_preedit("ni"));
        assert_eq!(host.preedit, "ni");
        host.event(ime_commit("你"));
        assert!(host.preedit.is_empty());
        assert!(!sent.lock().unwrap().is_empty(), "control: text is sent");
    }

    #[test]
    fn a_subagent_card_keeps_focus_and_pointer_input_away_from_the_terminal() {
        use crate::subagent::{ChildState, ChildView, Snapshot};
        let (mut host, sent) = host();
        host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
        host.app.state.subagents = Some(Arc::new(Snapshot {
            daemon_epoch: "e".into(),
            revision: 1,
            children: vec![ChildView {
                pane_id: 1,
                source: "claude:s".into(),
                child: "a".into(),
                agent: None,
                label: "Explore".into(),
                state: ChildState::Running,
                message: None,
                content: "reading".into(),
                truncated: false,
                stop_reported: false,
            }],
        }));
        host.size = (1800.0, 1200.0);
        host.paint(1800.0, 1200.0);
        let focused = host.active_pane();
        let card = host
            .hits
            .iter()
            .rev()
            .find(|h| matches!(h.action, UiAction::SubagentCard { .. }))
            .expect("painted card")
            .rect;
        let point = (card[0] + card[2] / 2.0, card[1] + card[3] / 2.0);
        // The first paint legitimately publishes the viewport; only what follows counts.
        sent.lock().unwrap().clear();
        host.pointer_button(true, point, 0);
        host.pointer_button(false, point, 0);
        host.scroll(point, 3.0);
        assert!(
            sent.lock().unwrap().is_empty(),
            "the card sent input or focus to a pane: {:?}",
            sent.lock().unwrap()
        );
        assert_eq!(host.active_pane(), focused);
        host.event(ime_commit("x"));
        assert!(
            matches!(
                sent.lock().unwrap().as_slice(),
                [GuiAction::TextCommit { .. }]
            ),
            "typing must still reach the parent terminal"
        );
    }

    #[test]
    fn paging_to_the_last_subagent_never_touches_the_terminal() {
        use crate::subagent::{ChildState, ChildView, Snapshot};
        let (mut host, sent) = host();
        host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
        let child = |index: usize| ChildView {
            pane_id: 1,
            source: "claude:s".into(),
            child: format!("c{index}"),
            agent: None,
            label: "Explore".into(),
            state: ChildState::Running,
            message: None,
            content: (0..40)
                .map(|line| format!("line {line}"))
                .collect::<Vec<_>>()
                .join("\n"),
            truncated: false,
            stop_reported: false,
        };
        host.app.state.subagents = Some(Arc::new(Snapshot {
            daemon_epoch: "e".into(),
            revision: 1,
            children: (0..16).map(child).collect(),
        }));
        host.size = (1800.0, 1200.0);
        host.paint(1800.0, 1200.0);
        let focused = host.active_pane();
        sent.lock().unwrap().clear();
        let shown = |host: &Host| -> Vec<String> {
            host.hits
                .iter()
                .filter_map(|h| match &h.action {
                    UiAction::SubagentCard { key, .. } => Some(key.child.clone()),
                    _ => None,
                })
                .collect()
        };
        let centre = |rect: [f32; 4]| (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        let mut reached = 0;
        for _ in 0..16 {
            let next = host.hits.iter().rev().find_map(|h| match h.action {
                UiAction::SubagentPage { start, .. } if start > reached => Some((start, h.rect)),
                _ => None,
            });
            let Some((start, rect)) = next else { break };
            reached = start;
            let point = centre(rect);
            host.pointer_button(true, point, 0);
            host.pointer_button(false, point, 0);
            host.paint(1800.0, 1200.0);
        }
        assert!(
            shown(&host).contains(&"c15".to_owned()),
            "the last child must be reachable: {:?}",
            shown(&host)
        );
        let point = host
            .hits
            .iter()
            .rev()
            .find_map(|h| matches!(h.action, UiAction::SubagentCard { .. }).then_some(h.rect))
            .map(centre)
            .unwrap();
        assert!(host.scroll(point, 3.0), "the wheel moves the card's text");
        assert!(
            sent.lock().unwrap().is_empty(),
            "paging sent input to a pane: {:?}",
            sent.lock().unwrap()
        );
        assert_eq!(host.active_pane(), focused);
    }

    fn offline_controller(host: &mut Host) {
        let dir = std::env::temp_dir().join(format!(
            "crew-host-controller-absent-{}",
            std::process::id()
        ));
        host.controller_jobs = controller::Jobs::with_store(controller::Store::new(dir));
    }

    fn settle_controller(host: &mut Host) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            host.wake();
            let Dialog::Controller(panel) = &host.dialog else {
                panic!("the controller dialog is open");
            };
            if !panel.busy {
                return;
            }
            assert!(Instant::now() < deadline, "controller load timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_controller_is_optional_and_closing_it_keeps_the_draft() {
        let (mut host, sent) = host();
        offline_controller(&mut host);
        host.run_action(UiAction::OpenController);
        settle_controller(&mut host);
        host.event(ime_commit("整理解析器"));
        let Dialog::Controller(panel) = &host.dialog else {
            panic!("the controller dialog is open");
        };
        assert_eq!(panel.objective.text, "整理解析器");
        assert!(
            sent.lock().unwrap().is_empty(),
            "typing stayed in the dialog"
        );

        host.run_action(UiAction::CloseDialog);
        assert!(!host.modal());
        host.event(ime_commit("x"));
        assert!(
            matches!(
                sent.lock().unwrap().as_slice(),
                [GuiAction::TextCommit { .. }]
            ),
            "the terminal works with the controller closed"
        );

        host.run_action(UiAction::OpenController);
        settle_controller(&mut host);
        let Dialog::Controller(panel) = &host.dialog else {
            panic!("the controller dialog is open");
        };
        assert_eq!(panel.objective.text, "整理解析器", "the draft survived");
    }

    #[test]
    fn tab_moves_between_controller_fields_without_reaching_a_pane() {
        let (mut host, sent) = host();
        offline_controller(&mut host);
        host.run_action(UiAction::OpenController);
        settle_controller(&mut host);
        host.event(key_event(PlatformKey::Tab));
        let Dialog::Controller(panel) = &host.dialog else {
            panic!("the controller dialog is open");
        };
        assert_eq!(panel.active, controller::FieldId::Cwd);
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn an_invalid_launch_stays_in_the_dialog_and_starts_nothing() {
        let (mut host, sent) = host();
        host.run_action(UiAction::OpenLaunch);
        let Dialog::Launch(state) = &host.dialog else {
            panic!("the launch dialog is open");
        };
        assert_eq!(state.parent, host.active_pane());
        host.run_action(UiAction::SubmitLaunch);
        let Dialog::Launch(state) = &host.dialog else {
            panic!("the launch dialog stays open");
        };
        assert!(!state.message.is_empty());
        assert!(host.launches.keys().is_empty());
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn launch_is_unavailable_on_a_remote_hub() {
        let (mut host, _sent) = host();
        host.app.state.active_hub = "lan-machine".into();
        host.run_action(UiAction::OpenLaunch);
        let Dialog::Launch(state) = &mut host.dialog else {
            panic!("the launch dialog is open");
        };
        assert!(state.unavailable);
        state.field.text = "agy -p hello".into();
        host.run_action(UiAction::SubmitLaunch);
        assert!(host.launches.keys().is_empty(), "nothing ran");
    }

    #[test]
    fn ime_input_is_ignored_while_a_menu_is_open() {
        let (mut host, sent) = host();
        host.menu = Some(MenuState {
            kind: MenuKind::Overflow,
            selected: 0,
        });
        host.event(ime_preedit("ni"));
        assert!(
            host.preedit.is_empty(),
            "no composition starts under a menu"
        );
        host.event(ime_commit("你"));
        assert!(
            sent.lock().unwrap().is_empty(),
            "committed text never reaches the pane"
        );
        assert!(host.menu.is_some(), "IME input does not close the menu");
    }

    fn open_new_tab_menu(host: &mut Host) {
        host.paint(1280.0, 800.0);
        host.run_action(UiAction::ToggleNewTabMenu);
        host.paint(1280.0, 800.0);
    }

    /// Centre of the painted hit that runs `action`.
    fn hit_centre(host: &Host, action: &UiAction) -> (f32, f32) {
        let rect = host
            .hits
            .iter()
            .find(|h| &h.action == action)
            .unwrap_or_else(|| panic!("no hit for {action:?}"))
            .rect;
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    }

    #[test]
    fn hovering_a_new_tab_settings_row_selects_it_so_enter_opens_settings() {
        let (mut host, sent) = host();
        open_new_tab_menu(&mut host);
        let settings = host.chrome_model(false).new_tab_menu.entries.len();
        host.pointer_moved(hit_centre(&host, &UiAction::SelectMenuItem(settings)));
        assert_eq!(host.menu.map(|m| m.selected), Some(settings));
        host.event(key_event(PlatformKey::Enter));
        assert!(host.menu.is_none());
        assert_eq!(host.dialog, Dialog::Settings);
        // Painting may send viewport updates; only a NewTab would mean Enter ran row 0.
        assert!(
            !sent
                .lock()
                .unwrap()
                .iter()
                .any(|a| matches!(a, GuiAction::NewTab)),
            "Enter did not run the default shell row"
        );
    }

    #[test]
    fn hovering_a_disabled_new_tab_row_leaves_the_selection_alone() {
        let (mut host, _) = host();
        host.app.state.hubs = vec![crate::desktop_model::HubInfo {
            id: "m1".into(),
            label: "offline".into(),
            lan: true,
            connection: crate::desktop_model::ConnectionState::Unavailable,
            profiles: vec![],
        }];
        open_new_tab_menu(&mut host);
        // The remote default row is disabled after its machine heading.
        let (x, y) = hit_centre(&host, &UiAction::SelectMenuItem(0));
        host.pointer_moved((
            x,
            y + super::super::menu::MENU_ROW_H + super::super::menu::MENU_HEADER_H,
        ));
        assert_eq!(host.menu.map(|m| m.selected), Some(0));
    }

    #[test]
    fn closing_the_only_tab_flags_the_last_tab_and_reports_known_panes() {
        let (mut host, _) = host();
        host.run_action(UiAction::CloseTab(1));
        assert!(matches!(
            host.dialog,
            Dialog::CloseTab {
                tab_id: 1,
                panes: Some(2),
                is_last: false,
                ..
            }
        ));
        // Tab 2 is not the active tab, so the frame does not give its pane count.
        host.run_action(UiAction::CloseTab(2));
        assert!(matches!(
            host.dialog,
            Dialog::CloseTab {
                tab_id: 2,
                panes: None,
                is_last: false,
                ..
            }
        ));
        let mut only = super::super::snapshot::sample_frame();
        only.tabs.truncate(1);
        host.app.state.frame = Some(Arc::new(only));
        host.run_action(UiAction::CloseTab(1));
        assert!(matches!(
            host.dialog,
            Dialog::CloseTab {
                tab_id: 1,
                panes: Some(2),
                is_last: true,
                ..
            }
        ));
    }

    #[test]
    fn enter_still_cancels_the_last_tab_dialog() {
        let (mut host, sent) = host();
        let mut only = super::super::snapshot::sample_frame();
        only.tabs.truncate(1);
        host.app.state.frame = Some(Arc::new(only));
        host.run_action(UiAction::CloseTab(1));
        host.event(key_event(PlatformKey::Enter));
        assert_eq!(host.dialog, Dialog::None);
        assert!(sent.lock().unwrap().is_empty(), "no close is sent");
    }

    #[test]
    fn with_native_decorations_the_titlebar_drag_area_does_nothing() {
        let (mut host, _) = host();
        host.own_caption = false;
        host.paint(1280.0, 800.0);
        let p = blank_titlebar_point(&host);
        // Drag past the threshold, a double click and a right click: none is ours to handle.
        host.pointer_button(true, p, 0);
        host.pointer_moved((p.0 + 20.0, p.1));
        host.pointer_button(false, p, 0);
        for _ in 0..2 {
            host.pointer_button(true, p, 0);
            host.pointer_button(false, p, 0);
        }
        host.pointer_button(true, p, 1);
        host.pointer_button(false, p, 1);
        assert!(host.requests.is_empty(), "{:?}", host.requests);
        assert!(host.press.is_none());
    }

    #[test]
    fn the_window_outline_is_drawn_only_with_the_custom_caption() {
        let (mut host, _) = host();
        let window = crate::desktop_acme::paint::rect([0.0, 0.0, 1280.0, 800.0]);
        let has_outline = |host: &mut Host| {
            host.paint(1280.0, 800.0).commands().iter().any(|cmd| {
                matches!(cmd, acme_core::DrawCommand::Quad(q)
                    if q.border_width == 1.0 && q.rect == window)
            })
        };
        assert!(has_outline(&mut host), "custom caption draws the outline");
        host.own_caption = false;
        assert!(!has_outline(&mut host), "native frame draws no outline");
    }
}
