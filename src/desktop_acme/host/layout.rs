//! Window chrome, preferences, dialogs and painting of the desktop host.
use super::*;
use crate::desktop_acme::caret::Caret;
use crate::desktop_model::{AgentRow, GuiState};

/// What a pane row shows: its state, its agent's name and its running subagents.
/// Children lift the parent to Working only while the parent agent is still there; a shell
/// left behind by an exited agent shows its own state.
pub(super) fn agent_state(s: &GuiState, row: &AgentRow) -> (PaneState, Option<String>, usize) {
    let running = s.subagents.as_deref().map_or(0, |snap| {
        crate::subagent::running_children(snap, row.pane_id)
    });
    let agent = s
        .frame
        .as_deref()
        .and_then(|f| f.pane_metadata.iter().find(|p| p.pane_id == row.pane_id))
        .and_then(|p| p.agent.clone());
    let lifting = if agent.is_some() { running } else { 0 };
    let state = super::super::model::effective_state(row.state, lifting);
    (state, agent, running)
}

impl Host {
    /// CrewDesk draws its own caption buttons, resize edges and titlebar drag only on Windows,
    /// where the window is created without decorations (see `mod.rs`). Elsewhere the native
    /// frame does all of that and the titlebar is inert.
    pub(super) fn custom_caption(&self) -> bool {
        self.own_caption
    }

    /// Apply saved preferences (sidebar, language, font size, collapsed groups).
    pub fn with_prefs(mut self, path: Option<PathBuf>) -> Self {
        if let Some(path) = &path {
            let saved = Prefs::load(path);
            self.sidebar_mode = saved.sidebar_mode;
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

    pub(super) fn save_prefs(&mut self) {
        let Some(path) = &self.prefs_path else {
            return;
        };
        let current = Prefs {
            version: prefs::PREFS_VERSION,
            sidebar_open: self.sidebar_mode != SidebarMode::Hidden,
            sidebar_mode: self.sidebar_mode,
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

    pub(super) fn clear_preedit(&mut self) {
        if !self.preedit.is_empty() {
            self.app.composition(false);
        }
        self.preedit.clear();
        self.preedit_cursor = None;
        if let Some(field) = lan::editable_field(&mut self.dialog) {
            field.preedit.clear();
        }
    }

    pub(super) fn modal(&self) -> bool {
        self.dialog != Dialog::None
    }

    pub(super) fn set_dialog(&mut self, dialog: Dialog) {
        self.agent_cards.blur();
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
        if std::mem::discriminant(&self.dialog) != std::mem::discriminant(&dialog) {
            // Another dialog (or none) opens: a late clipboard read for this one is stale.
            self.dialog_generation += 1;
            self.dialog_scroll = 0.0;
        }
        self.dialog_focus = super::super::dialogs::default_focus(&dialog);
        self.dialog = dialog;
        self.app.modal = self.modal();
        self.app.sync_caret();
    }

    // ── Model ───────────────────────────────────────────────────────────────────────

    pub(super) fn chrome_model(&mut self, no_panes: bool) -> ChromeModel {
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
                let (state, agent, subagents_running) = agent_state(s, a);
                let observation = self
                    .agent_observations
                    .1
                    .entry(a.pane_id)
                    .or_insert((state, now));
                if observation.0 != state {
                    *observation = (state, now);
                }
                let tab = frame.and_then(|f| f.tabs.iter().find(|t| t.tab_id == a.tab_id));
                AgentModel {
                    pane_id: a.pane_id,
                    tab_id: a.tab_id,
                    title: a.title.clone(),
                    state,
                    agent,
                    project: tab
                        .and_then(|t| {
                            frame?
                                .workspaces
                                .iter()
                                .find(|w| w.workspace_id == t.workspace_id)
                        })
                        .map_or_else(String::new, |w| w.name.clone()),
                    observed_secs: now.duration_since(observation.1).as_secs(),
                    subagents_running,
                    focused: frame.is_some_and(|f| f.active_pane == Some(a.pane_id)),
                }
            })
            .collect();
        let mut tree = tree::workspaces(frame, &s.agents, &self.collapsed);
        for workspace in &mut tree {
            workspace.expanded = self.expanded_workspaces.contains(&workspace.workspace_id);
        }
        let restart_notice = match &s.hub_restart {
            HubRestartStatus::Idle => None,
            HubRestartStatus::Restarting => {
                Some(chrome::pick(self.app.zh, "Restarting Hub…", "Hub 重新啟動中…").to_owned())
            }
            HubRestartStatus::Completed => {
                Some(chrome::pick(self.app.zh, "Hub restarted.", "Hub 已重新啟動。").to_owned())
            }
            HubRestartStatus::Failed(error) => Some(format!(
                "{}: {error}",
                chrome::pick(self.app.zh, "Hub restart failed", "Hub 重新啟動失敗")
            )),
        };
        // A settled success must not mask later daemon notices; a failure
        // still outranks the daemon's "connection unavailable" notice.
        let settled_ok = s.hub_restart == HubRestartStatus::Completed;
        // What the user cleared stays cleared while its source repeats it.
        let unread = |text: &String| self.app.dismissed_notice.as_ref() != Some(text);
        let restart_notice = restart_notice.filter(unread);
        let daemon = s.notice.clone().filter(unread);
        let notice = if s.hub_restart == HubRestartStatus::Restarting {
            restart_notice.or(daemon)
        } else {
            let (early, late) = if settled_ok {
                (None, restart_notice)
            } else {
                (restart_notice, None)
            };
            self.app.local_notice.clone().or(early).or(daemon).or(late)
        }
        .unwrap_or_default();
        let mut dialog = self.dialog.clone();
        if let Dialog::Rename(field) | Dialog::RenameWorkspace(field) = &mut dialog {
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
            sidebar_mode: self.shown_sidebar(),
            snap: self.app.snap,
            connection: view::connection_name(s.connection),
            connection_lost: self.app.connection_lost(),
            autofocus: if s.autofocus.is_empty() {
                "off".into()
            } else {
                s.autofocus.clone()
            },
            notice,
            can_restart_hub: self.can_restart_hub(),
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
            copy_pane: self
                .app
                .selection
                .as_ref()
                .filter(|s| !s.is_empty())
                .map(|s| s.pane_id),
            new_tab_menu: NewTabMenu::from_hubs(&s.hubs),
            no_panes,
            dialog,
            dialog_scroll: self.dialog_scroll,
            dialog_focus: self.dialog_focus.clone(),
        }
    }

    pub(super) fn recent_groups(&self) -> Vec<RecentGroup> {
        let s = &self.app.state;
        tree::recent_groups(
            &s.recent,
            &s.pending_resumes,
            &self.collapsed,
            s.frame.as_deref(),
        )
    }

    pub(super) fn header_drag(&self) -> Option<&HeaderDrag> {
        match &self.press {
            Some(Press::Header(drag)) => Some(drag),
            _ => None,
        }
    }

    // ── Frame ───────────────────────────────────────────────────────────────────────

    /// Measure one monospace cell and hand it to the controller when it changes.
    pub(super) fn sync_cell(&mut self) -> (f32, f32) {
        let size = self.painter.mono_size;
        let m = self.painter.measure("MMMMMMMMMM", TextSpec::mono(size));
        // The row height is rounded up to whole physical pixels so every row starts on a
        // pixel boundary; the width stays the font's true advance so shaped runs keep
        // matching the cell grid (edges are snapped when painted instead).
        let scale = self.painter.scale;
        let height = (((m.height + 2.0).max(size + 2.0)) * scale).ceil() / scale;
        let cell = (m.width / 10.0, height);
        if self.app.cell != Some(cell) {
            self.app.cell_changed(cell.0, cell.1);
        }
        cell
    }

    pub(super) fn sync_area(&mut self, area: [f32; 4]) {
        let size = (area[2], area[3]);
        if self.app.area != Some(size) {
            self.app.area_changed(size.0, size.1);
        }
    }

    /// The sidebar this window shows: an open one folds to the rail while it would squeeze
    /// the panes. The saved choice is not changed, so it comes back with the room.
    pub(super) fn shown_sidebar(&self) -> SidebarMode {
        if self.sidebar_mode == SidebarMode::Expanded
            && !self.sidebar_peek
            && chrome::too_narrow_for_sidebar(self.size.0)
        {
            SidebarMode::Rail
        } else {
            self.sidebar_mode
        }
    }

    pub(super) fn paint(&mut self, width: f32, height: f32) -> Scene {
        let cell = self.sync_cell();
        if !chrome::too_narrow_for_sidebar(width) {
            self.sidebar_peek = false;
        }
        let layout = chrome::layout(width, height, self.shown_sidebar());
        self.sync_area(layout.panes);
        // An idle caret stays solid even before the blink timer has started.
        let blink = self.app.blink;
        let on = !blink.running() || blink.on();
        let mut panes: Vec<PaneView> = self.app.state.frame.as_deref().map_or_else(Vec::new, |f| {
            let snap = self.app.snap.then_some((layout.panes[2], layout.panes[3]));
            view::panes_cached(
                f,
                cell,
                on,
                self.app.selection.as_ref(),
                snap,
                &mut self.run_cache,
            )
        });
        for pane in &mut panes {
            pane.history_offset = self.app.history_offset(pane.pane_id);
            if pane.history_offset != 0 {
                pane.caret = Caret::Hidden;
            }
        }
        if let Some(drag) = self.header_drag() {
            for pane in &mut panes {
                pane.drag = drag.role(pane.pane_id);
            }
        }
        let model = self.chrome_model(panes.is_empty());
        self.floats.sync(&self.app.state);
        self.floats.auto_hide(std::time::Instant::now());
        self.image_floats.sync(&self.app.state);
        self.agent_cards.sync(&self.app.state, Instant::now());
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
        let rail_from = canvas.hits.len();
        if let Some(rect) = layout.rail {
            sidebar::rail(&mut canvas, rect, &model);
        }
        let rail_hits = rail_from..canvas.hits.len();
        let origin = (layout.panes[0], layout.panes[1]);
        let mut bodies = Vec::with_capacity(panes.len());
        let mut ime = None;
        for pane in &panes {
            let preedit = (pane.focused && !self.preedit.is_empty()).then_some(terminal::Preedit {
                text: self.preedit.as_str(),
                cursor: self.preedit_cursor,
            });
            terminal::pane(&mut canvas, origin, pane, cell, preedit);
            let frame = offset(pane.frame, origin);
            let body = terminal::body_rect(frame, pane, cell);
            if pane.focused {
                ime = Some(terminal::ime_rect(&mut canvas, body, pane, cell, preedit));
            }
            bodies.push((pane.pane_id, body));
        }
        // The runs are drawn; the next frame reuses the rows that did not change.
        for pane in &mut panes {
            self.run_cache
                .recycle(pane.pane_id, std::mem::take(&mut pane.runs));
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
        super::image_float::paint(
            &mut canvas,
            &self.image_floats,
            &self.app.state,
            &frames,
            layout.panes,
        );
        let focused_pane = self.app.state.frame.as_ref().and_then(|f| f.active_pane);
        self.agent_cards
            .track(&frames, focused_pane, Instant::now());
        // Last of the floats: a permission request must not hide behind another card.
        let card_ime = agent_session_float::paint(
            &mut canvas,
            &self.agent_cards,
            &self.app.state,
            &frames,
            self.app.state.frame.as_ref().and_then(|f| f.active_pane),
            Instant::now(),
        );
        if layout.rail.is_some() {
            sidebar::rail_tooltip(&mut canvas, [0.0, 0.0, width, height], rail_hits, &model);
        }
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
        if let Some(rect) = card_ime
            && (ime.is_none() || self.agent_cards.typing())
        {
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
        if self.painter.needs_repaint() {
            // The glyph atlas was full and this frame lost glyphs; it makes room at the next
            // frame, so ask for one now rather than leave holes until something else changes.
            self.remote.wake();
        }
        scene
    }

    /// Animate working state in the sidebar, tabs and pane headers; idle, unfocused
    /// and modal windows do not acquire a state-animation poll.
    pub(super) fn agent_timer_running(&self) -> bool {
        self.app.window_focused
            && !self.modal()
            && (self.app.state.agents.iter().any(|a| {
                let running = self
                    .app
                    .state
                    .subagents
                    .as_deref()
                    .map_or(0, |snap| crate::subagent::running_children(snap, a.pane_id));
                super::super::model::effective_state(a.state, running) == PaneState::Working
            }) || self.app.state.frame.as_deref().is_some_and(|f| {
                f.tabs.iter().any(|t| {
                    f.active_workspace.is_none_or(|w| t.workspace_id == w)
                        && t.state == Some(crate::desktop_protocol::PaneState::Working)
                })
            }))
    }
}
