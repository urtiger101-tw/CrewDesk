//! UI action dispatch. `run_action` routes each `UiAction` to the session helper (daemon
//! commands, tabs, panes, focus) or the app helper (preferences, dialogs, window, menus,
//! tree and subagent floats). Arms are moved unchanged from the former single match.
use super::*;

impl Host {
    pub(super) fn run_action(&mut self, action: UiAction) {
        // Any action outside the open menu's own controls dismisses the menu first.
        if self.menu.is_some() && !keeps_menu_open(&action) {
            self.menu = None;
        }
        match action {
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
            | UiAction::SubmitRename => self.run_session_action(action),
            _ => self.run_app_action(action),
        }
    }

    fn run_session_action(&mut self, action: UiAction) {
        match action {
            UiAction::NewTab => self.app.send(GuiAction::NewTab),
            UiAction::NewPane => self.app.send(GuiAction::NewPane),
            UiAction::NewPaneAt(pane_id) => self.app.send(GuiAction::NewPaneAt { pane_id }),
            UiAction::CopyPane(pane_id) => {
                if self
                    .app
                    .selection
                    .as_ref()
                    .is_some_and(|s| s.pane_id == pane_id)
                {
                    self.app.copy_selection();
                }
            }
            UiAction::PastePane(pane_id) => {
                if let Some((target, _)) = self.app.pane(pane_id) {
                    self.app.request_paste(target);
                }
            }
            UiAction::RenameTab(tab_id) => self.begin_rename(tab_id),
            UiAction::RenameWorkspace(id) => self.begin_rename_workspace(id),
            UiAction::ToggleAutofocus => self.app.send(GuiAction::ToggleAutofocus),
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
            UiAction::FocusAgent { tab_id, pane_id } => {
                self.app.send(GuiAction::SwitchTab { tab_id });
                self.app.send(GuiAction::FocusPane { pane_id });
            }
            UiAction::Resume(id) => self.app.send(GuiAction::Resume { id, new_tab: false }),
            UiAction::RefreshSessions => self.app.send(GuiAction::RefreshSessions),
            UiAction::FocusPane(pane_id) => self.focus_pane(pane_id),
            UiAction::ClosePane(pane_id) => self.ask_close_pane(pane_id),
            UiAction::ConfirmClosePane(pane_id) => {
                self.set_dialog(Dialog::None);
                self.app.send(GuiAction::ClosePane {
                    pane_id,
                    confirmed: true,
                });
            }
            UiAction::NextAttention => self.next_attention(),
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
            UiAction::CloseTab(tab_id) => self.ask_close_tab(tab_id),
            UiAction::ConfirmCloseTab(tab_id) => {
                self.set_dialog(Dialog::None);
                self.app.send(GuiAction::CloseTab {
                    tab_id,
                    confirmed: true,
                });
            }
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
                    } else if let Some((hub, rest)) = id.split_once('\u{1f}') {
                        let (profile, account) = rest.split_once('\u{1f}').unwrap_or((rest, ""));
                        if self.app.state.active_hub != hub {
                            self.app.send(GuiAction::SwitchHub { hub: hub.into() });
                        }
                        self.app.send(GuiAction::NewTabWith {
                            profile: (!profile.is_empty()).then(|| profile.into()),
                            account: (!account.is_empty()).then(|| account.into()),
                        });
                    }
                }
            }
            // Routed to run_app_action by run_action; never reaches this match. Listed
            // explicitly so that a new `UiAction` variant is a compile error here.
            UiAction::ToggleSidebar
            | UiAction::SetSidebar(_)
            | UiAction::ToggleLanguage
            | UiAction::OpenAbout
            | UiAction::OpenSettings
            | UiAction::OpenMachines
            | UiAction::OpenLan
            | UiAction::Lan(_)
            | UiAction::OpenQuit
            | UiAction::OpenRestartHub
            | UiAction::ConfirmRestartHub
            | UiAction::CloseDialog
            | UiAction::ShowNotice
            | UiAction::DismissNotice
            | UiAction::QuitAll
            | UiAction::ToggleSnap
            | UiAction::ToggleRecent
            | UiAction::ToggleNode(_)
            | UiAction::FontZoom(_)
            | UiAction::PaneBody(_)
            | UiAction::PaneScrollbar(_)
            | UiAction::Swallow
            | UiAction::TitleDrag
            | UiAction::DismissSubagent(_)
            | UiAction::SubagentCard { .. }
            | UiAction::SubagentDrag(_)
            | UiAction::SubagentScrollbar { .. }
            | UiAction::SubagentPage { .. }
            | UiAction::SubagentExpand(_)
            | UiAction::CancelSubagent(_)
            | UiAction::AgentSession(_)
            | UiAction::DismissImagePreview { .. }
            | UiAction::ImagePreviewPage { .. }
            | UiAction::ImagePreviewCard { .. }
            | UiAction::OpenController
            | UiAction::Controller(_)
            | UiAction::OpenLaunch
            | UiAction::SubmitLaunch
            | UiAction::WindowMinimize
            | UiAction::WindowToggleMaximize
            | UiAction::WindowClose
            | UiAction::ToggleNewTabMenu
            | UiAction::ToggleOverflowMenu
            | UiAction::CloseMenu
            | UiAction::SelectMenuItem(_) => {}
        }
    }

    /// A click on an agent-session card. Every gate is checked again here, against the
    /// state at the time of the click.
    pub(super) fn run_card_action(&mut self, action: agent_session_float::CardAction) {
        use agent_session_float::CardAction;
        // A backend wake may publish a new request after these hits were painted.
        if matches!(
            action,
            CardAction::Respond { .. } | CardAction::AnswerQuestion { .. }
        ) {
            self.agent_cards.sync(&self.app.state, Instant::now());
        }
        match action {
            CardAction::Body { .. } => {}
            CardAction::FocusPrompt(session) => self.agent_cards.focus(&session),
            CardAction::Latest(session) => self.agent_cards.jump_latest(&session),
            CardAction::Respond {
                session,
                request_id,
                option_id,
                ..
            } => {
                self.agent_cards
                    .answer(&session, &request_id, &option_id, Instant::now());
            }
            CardAction::AnswerQuestion {
                session,
                request_id,
                question_id,
                label,
                ..
            } => {
                self.agent_cards.answer_question(
                    &session,
                    &request_id,
                    &question_id,
                    &label,
                    Instant::now(),
                );
            }
            CardAction::CopyAnswerCommand(command) => self.app.copy_request = Some(command),
            CardAction::Interrupt(session) => {
                self.agent_cards.interrupt(&session);
            }
            CardAction::Stop(session) => {
                self.agent_cards.stop(&session);
            }
        }
        self.flush_agent_cards();
    }

    /// Send what the cards queued, off the UI thread; each answer wakes the window.
    pub(super) fn flush_agent_cards(&mut self) {
        let outbox = self.agent_cards.take_outbox();
        if outbox.is_empty() {
            return;
        }
        let remote = self.remote.clone();
        agent_session_float::dispatch(
            outbox,
            self.agent_cards.transport,
            &self.agent_cards.done_sender(),
            move || remote.wake(),
        );
    }

    pub(super) fn open_controller(&mut self) {
        let mut panel = self.controller_panel.take().unwrap_or_default();
        self.controller_jobs
            .load(&mut panel, self.remote.clone(), self.app.zh);
        self.set_dialog(Dialog::Controller(panel));
    }

    pub(super) fn submit_launch(&mut self) {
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
}
