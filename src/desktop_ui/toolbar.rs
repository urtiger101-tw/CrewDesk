//! Top tab strip, toolbar controls, the More menu and the bottom status bar.

use crate::desktop_protocol::{self as grid, GridTarget};
use crate::i18n::Lang;
use eframe::egui::{self, FontId, Stroke, Vec2};

use super::{ConnectionState, Desktop, GuiAction, control_title, label};

impl Desktop {
    pub(super) fn toolbar_shown(&self) -> bool {
        self.toolbar_visible
            .or_else(|| self.state.controls.as_ref().map(|c| c.toolbar_visible))
            .unwrap_or(true)
    }

    pub(super) fn set_toolbar_visible(&mut self, visible: bool) {
        if self.toolbar_shown() != visible {
            self.toolbar_visible = Some(visible);
            self.initial_resize_pending = true;
        }
    }

    pub(super) fn activate_control(&mut self, ctx: &egui::Context, control: &grid::GridControl) {
        self.execute_control(ctx, control, None);
    }

    pub(super) fn accept_control(&mut self, ctx: &egui::Context) {
        if let Some((revision, control, target)) = self.confirm_control.take() {
            self.execute_control(ctx, &control, Some((revision, target)));
        }
    }

    fn execute_control(
        &mut self,
        ctx: &egui::Context,
        control: &grid::GridControl,
        confirmed: Option<(u64, GridTarget)>,
    ) {
        if let Some((revision, target)) = &confirmed {
            let current = self.state.connection == ConnectionState::Connected
                && self
                    .state
                    .controls
                    .as_ref()
                    .is_some_and(|controls| controls.revision == *revision)
                && self.state.frame.as_ref().is_some_and(|frame| {
                    frame.daemon_epoch == target.daemon_epoch
                        && frame.active_pane == Some(target.pane_id)
                        && frame.panes.iter().any(|pane| {
                            pane.pane_id == target.pane_id && pane.grid_epoch == target.grid_epoch
                        })
                });
            if !current {
                self.error = Some(
                    label(
                        self.language,
                        "Action cancelled because its controls or target changed",
                        "控制項或目標已變更，操作已取消",
                    )
                    .into(),
                );
                return;
            }
        }
        self.prefix_pending = false;
        self.prefix_target = None;
        if self.composition.is_some() {
            self.error = Some(
                label(
                    self.language,
                    "Finish or cancel composition first",
                    "請先完成或取消輸入",
                )
                .into(),
            );
            return;
        }
        let Some(frame) = self.state.frame.clone() else {
            return;
        };
        let Some(pane_id) = frame.active_pane else {
            return;
        };
        let Some(controls) = self.state.controls.clone() else {
            return;
        };
        if let grid::GridControlAction::Unavailable { reason } = &control.action {
            self.error = Some(reason.clone());
            return;
        }
        if control.confirmation && confirmed.is_none() {
            if let Some(pane) = frame.panes.iter().find(|pane| pane.pane_id == pane_id) {
                self.confirm_control = Some((
                    controls.revision,
                    control.clone(),
                    Self::target(&frame, pane),
                ));
                self.confirm_focus_needed = true;
            }
            return;
        }
        match &control.action {
            grid::GridControlAction::Core => self.send(GuiAction::InvokeControl {
                revision: controls.revision,
                id: control.id.clone(),
                pane_id,
                confirmed: confirmed.is_some(),
            }),
            grid::GridControlAction::ToggleToolbar => {
                self.set_toolbar_visible(!self.toolbar_shown())
            }
            grid::GridControlAction::SetToolbar { visible } => self.set_toolbar_visible(*visible),
            grid::GridControlAction::ToggleSidebar => {
                if ctx.content_rect().width() < 1100.0 {
                    self.sidebar_overlay = !self.sidebar_overlay;
                } else {
                    self.sidebar = !self.sidebar;
                    self.initial_resize_pending = true;
                }
            }
            grid::GridControlAction::Detach => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            grid::GridControlAction::Choose { .. } => self.chooser = true,
            grid::GridControlAction::Copy { page_up } => {
                if let Some(pane) = frame.panes.iter().find(|p| p.pane_id == pane_id) {
                    let target = Self::target(&frame, pane);
                    let position = (
                        pane.cursor.row.min(pane.rows.saturating_sub(1)),
                        pane.cursor.col.min(pane.cols.saturating_sub(1)),
                    );
                    self.copy_cursor = Some((target.clone(), position, None));
                    self.selection = None;
                    if *page_up && !pane.modes.alternate_screen {
                        let old = *self.history.get(&pane_id).unwrap_or(&0);
                        let offset = old
                            .saturating_add(u32::from(pane.rows))
                            .min(pane.history.available_rows);
                        if old != offset {
                            self.history.insert(pane_id, offset);
                            self.send(GuiAction::History { target, offset });
                        }
                    }
                }
            }
            grid::GridControlAction::Rename { target } => {
                self.open_rename(&frame, pane_id, *target)
            }
            grid::GridControlAction::ListKeys => self.open_list_keys(),
            grid::GridControlAction::Unavailable { reason } => self.error = Some(reason.clone()),
        }
        if !self.chooser && !self.sidebar_overlay && self.rename.is_none() && !self.list_keys {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(("terminal", pane_id))));
            self.terminal_focus = true;
        }
    }

    fn more_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let lang = self.language;
        ui.menu_button(
            egui::RichText::new(label(lang, "More", "更多")).font(FontId::monospace(11.5)),
            |ui| {
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - 48.0).max(100.0))
                    .show(ui, |ui| {
                        if !self.toolbar_shown()
                            && ui
                                .button(label(lang, "Show toolbar (F1)", "顯示工具列 (F1)"))
                                .clicked()
                        {
                            self.set_toolbar_visible(true);
                            ui.close();
                        }
                        if let Some(controls) = self.state.controls.clone() {
                            for control in &controls.buttons {
                                let response = ui.button(
                                    egui::RichText::new(control_title(control, lang))
                                        .font(FontId::monospace(12.0)),
                                );
                                let response =
                                    if let grid::GridControlAction::Unavailable { reason } =
                                        &control.action
                                    {
                                        response.on_hover_text(reason)
                                    } else {
                                        response
                                    };
                                if response.clicked() {
                                    self.activate_control(ctx, control);
                                    ui.close();
                                }
                            }
                        }
                        ui.separator();
                        ui.menu_button(
                            egui::RichText::new(label(lang, "Layout", "版面"))
                                .font(FontId::monospace(12.0)),
                            |ui| {
                                for preset in crate::layout::Preset::ALL {
                                    let title = match preset {
                                        crate::layout::Preset::EvenHorizontal => {
                                            label(lang, "Even horizontal", "水平平均")
                                        }
                                        crate::layout::Preset::EvenVertical => {
                                            label(lang, "Even vertical", "垂直平均")
                                        }
                                        crate::layout::Preset::MainHorizontal => {
                                            label(lang, "Main horizontal", "水平主窗格")
                                        }
                                        crate::layout::Preset::MainVertical => {
                                            label(lang, "Main vertical", "垂直主窗格")
                                        }
                                        crate::layout::Preset::Tiled => {
                                            label(lang, "Tiled", "平鋪")
                                        }
                                    };
                                    if ui
                                        .button(
                                            egui::RichText::new(title)
                                                .font(FontId::monospace(12.0)),
                                        )
                                        .clicked()
                                    {
                                        self.send(GuiAction::Layout {
                                            name: preset.name().into(),
                                        });
                                        ui.close();
                                    }
                                }
                            },
                        );
                        if ui.button(label(lang, "Toggle theme", "切換主題")).clicked() {
                            self.light = !self.light;
                            ui.close();
                        }
                        if ui
                            .button(if lang == Lang::En { "繁中" } else { "EN" })
                            .clicked()
                        {
                            self.language = if lang == Lang::En {
                                Lang::ZhTw
                            } else {
                                Lang::En
                            };
                            ui.close();
                        }
                        ui.checkbox(&mut self.privacy, label(lang, "Privacy", "隱私"));
                        if ui.button(label(lang, "Quit all…", "結束全部…")).clicked() {
                            self.confirm_quit = true;
                            ui.close();
                        }
                    });
            },
        );
    }

    pub(super) fn tab_strip(&mut self, ctx: &egui::Context, lang: Lang) {
        let chrome_tokens = self.tokens();
        egui::TopBottomPanel::top("tabs").exact_height(36.0).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                let toggle = self.icon_button(ui, '\u{E700}', "☰", label(lang, "Sidebar", "側欄"));
                self.sidebar_toggle_id = Some(toggle.id);
                if toggle.clicked() {
                    if ctx.content_rect().width() < 1100.0 { self.sidebar_overlay = !self.sidebar_overlay; }
                    else { self.sidebar = !self.sidebar; self.initial_resize_pending = true; }
                }
                let reserve = if self.toolbar_shown() { 184.0 } else { 90.0 };
                let tab_width = (ui.available_width() - reserve).max(60.0);
                egui::ScrollArea::horizontal().id_salt("crewdesk-tabs-scroll").max_width(tab_width).max_height(30.0).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(frame) = self.state.frame.clone() {
                            for tab in &frame.tabs {
                                let active = frame.active_tab == Some(tab.tab_id);
                                let title = if self.privacy { label(lang, "Tab", "分頁") } else { &tab.title };
                                let tokens = self.tokens();
                                let tab_text = egui::RichText::new(title)
                                    .font(FontId::monospace(12.0))
                                    .color(if active { tokens.text } else { tokens.text2 });
                                let response = ui.add(
                                    egui::Button::new(tab_text)
                                        .fill(if active { tokens.bg3 } else { tokens.bg1 })
                                        .stroke(Stroke::new(1.0, tokens.border)),
                                );
                                if active { ui.painter().hline(response.rect.x_range(), response.rect.bottom() - 1.0, Stroke::new(2.0, tokens.accent)); }
                                if response.clicked() {
                                    if self.composition.is_some() {
                                        self.error = Some(label(lang, "Finish or cancel composition before switching tabs", "切換分頁前請完成或取消輸入").into());
                                    } else {
                                        self.send(GuiAction::SwitchTab { tab_id: tab.tab_id });
                                        self.terminal_focus = true; self.focus_after_tab = Some(tab.tab_id);
                                    }
                                }
                            }
                        }
                    });
                });
                if self.icon_button(ui, '\u{E710}', "+", label(lang, "New tab", "新增分頁")).clicked() {
                    self.send(GuiAction::NewTab);
                }
                if self.toolbar_shown()
                    && let Some(controls) = self.state.controls.clone()
                {
                        for (index, glyph, fallback) in [(2, '\u{E8A7}', "H"), (3, '\u{E8A7}', "V"), (4, '\u{E8A3}', "◻")] {
                            if let Some(control) = controls.buttons.get(index) {
                                let title = control_title(control, lang);
                                if self.icon_button(ui, glyph, fallback, &title).clicked() { self.activate_control(ctx, control); }
                            }
                        }
                }
                self.more_menu(ui, ctx);
            });
            let bounds = ui.max_rect();
            ui.painter().hline(
                bounds.x_range(),
                bounds.bottom() - 1.0,
                Stroke::new(1.0, chrome_tokens.border),
            );
        });
    }

    pub(super) fn status_bar(&mut self, ctx: &egui::Context, lang: Lang) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let status = match self.state.connection {
                    ConnectionState::Connecting => label(lang, "Connecting", "連線中"),
                    ConnectionState::Connected => label(lang, "Connected", "已連線"),
                    ConnectionState::Disconnected => label(
                        lang,
                        "Disconnected — view is stale",
                        "連線已中斷，畫面已過期",
                    ),
                    ConnectionState::Unavailable => label(lang, "Unavailable", "無法使用"),
                };
                ui.label(
                    egui::RichText::new(status)
                        .font(FontId::monospace(11.0))
                        .color(self.tokens().text2),
                );
                if !self.prefix_pending
                    && self.copy_cursor.is_none()
                    && ui.available_width() > 360.0
                    && let Some(controls) = self.state.controls.clone()
                {
                    let hints = [1_usize, 2, 4]
                        .into_iter()
                        .filter_map(|index| controls.buttons.get(index))
                        .map(|control| control_title(control, lang))
                        .collect::<Vec<_>>()
                        .join(" · ");
                    ui.add_sized(
                        Vec2::new(280.0, 16.0),
                        egui::Label::new(
                            egui::RichText::new(hints)
                                .font(FontId::monospace(11.0))
                                .color(self.tokens().text2),
                        )
                        .truncate(),
                    );
                }
                if self.prefix_pending {
                    ui.label(
                        egui::RichText::new(format!("[{}]", label(lang, "Prefix", "前綴鍵")))
                            .font(FontId::monospace(11.0)),
                    );
                }
                if self.copy_cursor.is_some() {
                    ui.label(label(
                        lang,
                        "Copy: arrows move, Space select, Enter copy, Esc cancel",
                        "複製：方向鍵移動、空白鍵選取、Enter 複製、Esc 取消",
                    ));
                }
                ui.separator();
                if self
                    .state
                    .frame
                    .as_ref()
                    .and_then(|frame| frame.active_pane)
                    .and_then(|id| self.history.get(&id))
                    .is_some_and(|offset| *offset > 0)
                {
                    ui.separator();
                    ui.label(label(
                        lang,
                        "History: selection is limited to this view",
                        "歷史紀錄：只能選取目前畫面",
                    ));
                }
                if let Some(notice) = &self.state.notice {
                    ui.separator();
                    ui.label(notice);
                }
                if let Some(error) = &self.error {
                    ui.separator();
                    ui.label(error);
                }
            });
            let bounds = ui.max_rect();
            ui.painter().hline(
                bounds.x_range(),
                bounds.top(),
                Stroke::new(1.0, self.tokens().border),
            );
        });
    }
}
