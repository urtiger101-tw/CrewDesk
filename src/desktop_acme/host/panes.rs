//! Subagent-free pane focus, tab switching, close confirmations and the menus.
use super::*;

impl Host {
    pub(super) fn active_pane(&self) -> Option<u64> {
        self.app.state.frame.as_ref()?.active_pane
    }

    /// Everything blocked on the user, as one ring in visiting order: panes of the active
    /// tab after the focused one (wrapping, the focused pane itself excluded), then other
    /// tabs after the active one (wrapping). Repeated presses therefore walk every target.
    pub(super) fn attention_targets(&self) -> Vec<UiAction> {
        let s = &self.app.state;
        s.frame
            .as_deref()
            .map_or_else(Vec::new, |frame| tree::attention(frame, &s.agents))
    }

    /// Ctrl+Shift+A / the "needs you" chip: go to the next agent waiting for the user.
    pub(super) fn next_attention(&mut self) {
        match self.attention_targets().into_iter().next() {
            Some(UiAction::SwitchTab(tab_id)) => self.app.send(GuiAction::SwitchTab { tab_id }),
            Some(action) => self.run_action(action),
            None => {
                let text = if self.app.zh {
                    "沒有代理在等你"
                } else {
                    "No agent is waiting for you"
                };
                self.app.inform(text.into());
            }
        }
    }

    /// Returns false when there is no pane that way, so the key goes to the terminal.
    pub(super) fn focus_direction(&mut self, dir: Direction) -> bool {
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
    pub(super) fn cycle_tab(&mut self, forward: bool) -> bool {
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
    pub(super) fn shortcut_key(&mut self, action: UiAction, repeat: bool) -> bool {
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

    pub(super) fn ask_close_pane(&mut self, pane_id: u64) {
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

    pub(super) fn ask_close_tab(&mut self, tab_id: u64) {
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
    pub(super) fn toggle_menu(&mut self, kind: MenuKind) {
        self.cancel_drag();
        self.menu = match self.menu {
            Some(open) if open.kind == kind => None,
            _ => Some(MenuState { kind, selected: 0 }),
        };
    }

    /// Rows of the open menu, built from the same model the titlebar draws.
    pub(super) fn current_menu_items(&mut self) -> Vec<chrome::MenuItem> {
        let Some(kind) = self.menu.map(|open| open.kind) else {
            return Vec::new();
        };
        let model = self.chrome_model(false);
        chrome::menu_items(kind, &model)
    }

    /// Runs row `index` of the open menu and closes the menu. Disabled rows do nothing.
    pub(super) fn select_menu_item(&mut self, index: usize) {
        let items = self.current_menu_items();
        self.menu = None;
        if let Some(item) = items.get(index).filter(|item| item.enabled) {
            self.run_action(item.action.clone());
        }
    }

    /// Keys while a popup menu is open: arrows and Home/End move the selection, Enter runs
    /// it, Escape closes it. Every other key is swallowed, so none reaches the terminal.
    pub(super) fn menu_key(&mut self, key: PlatformKey) {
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

    pub(super) fn set_menu_selection(&mut self, selected: usize) {
        if let Some(open) = &mut self.menu {
            open.selected = selected;
        }
    }

    /// A second click on the same tab within the double-click time renames it.
    pub(super) fn switch_tab(&mut self, tab_id: u64) {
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

    pub(super) fn begin_rename(&mut self, tab_id: u64) {
        if let Some(title) = self.app.begin_rename(tab_id) {
            let caret = title.chars().count();
            self.set_dialog(Dialog::Rename(RenameField {
                text: title,
                caret,
                ..RenameField::default()
            }));
        }
    }

    pub(super) fn begin_rename_workspace(&mut self, workspace_id: u64) {
        if let Some(name) = self.app.begin_rename_workspace(workspace_id) {
            let caret = name.chars().count();
            self.set_dialog(Dialog::RenameWorkspace(RenameField {
                text: name,
                caret,
                ..RenameField::default()
            }));
        }
    }

    pub(super) fn submit_rename(&mut self) {
        let (Dialog::Rename(field) | Dialog::RenameWorkspace(field)) = &self.dialog else {
            return;
        };
        let text = field.text.clone();
        self.app.submit_rename(&text);
        if self.app.rename_error.is_empty() {
            // The daemon's reply closes the dialog (see `wake`); keep it open meanwhile.
        }
    }
    pub(super) fn focus_pane(&mut self, pane_id: u64) {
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

    pub(super) fn pane_press(&mut self, pane_id: u64, point: (f32, f32), button: &str) {
        self.focus_pane(pane_id);
        if let Some((row, col)) = self.cell_at(pane_id, point) {
            let clicks = self.app.clicks(pane_id, row, col, button, "press");
            self.app
                .pointer(pane_id, row, col, button, "press", self.shift, clicks);
        }
    }
    /// Close the rename dialog once the daemon applied the new name.
    pub(super) fn sync_rename(&mut self) {
        if matches!(self.dialog, Dialog::Rename(_) | Dialog::RenameWorkspace(_))
            && self.app.rename_id.is_none()
        {
            self.set_dialog(Dialog::None);
        }
    }
}
