//! Left sidebar: agent and recent lists, section divider, narrow rail and overlay.

use crate::i18n::Lang;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use super::{Desktop, GuiAction, RecentRow, SessionIndexState, agent_status, label, theme_color};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarMode {
    Hidden,
    Rail,
    Expanded,
    Overlay,
}

pub(super) fn sidebar_mode(width: f32, expanded: bool, overlay: bool) -> SidebarMode {
    if width < 1100.0 && overlay {
        SidebarMode::Overlay
    } else if width >= 1100.0 && expanded {
        SidebarMode::Expanded
    } else if width >= 800.0 {
        SidebarMode::Rail
    } else {
        SidebarMode::Hidden
    }
}

fn adjust_split(split: f32, available: f32, delta: f32) -> f32 {
    if available <= 208.0 {
        split
    } else {
        (split + delta / available).clamp(100.0 / available, 1.0 - 108.0 / available)
    }
}

impl Desktop {
    fn agents_list(&mut self, ui: &mut egui::Ui) {
        let lang = self.language;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(label(lang, "Agents", "代理"))
                    .font(FontId::monospace(11.5))
                    .color(self.tokens().text2),
            );
            if ui
                .button(
                    egui::RichText::new(format!("AF: {}", self.state.autofocus))
                        .font(FontId::monospace(11.5)),
                )
                .clicked()
            {
                self.send(GuiAction::ToggleAutofocus);
            }
        });
        if self.state.agents.is_empty() {
            ui.label(label(lang, "No active agents", "尚無執行中的代理"));
        }
        for agent in self.state.agents.clone() {
            let title = if self.privacy {
                label(lang, "Agent", "代理")
            } else {
                &agent.title
            };
            let active =
                self.state.frame.as_ref().and_then(|f| f.active_pane) == Some(agent.pane_id);
            let status = agent_status(agent.state);
            let theme = if self.light {
                &self.light_theme
            } else {
                &self.configured_theme
            };
            let (glyph, color, _) = theme.status(status);
            let word = crate::semantic::Presentation::from(status).word(lang);
            let tokens = self.tokens();
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    active,
                    format!("{title} #{}, {word}", agent.pane_id),
                )
            });
            let painter = ui.painter().with_clip_rect(rect);
            if active || response.hovered() {
                painter.rect_filled(rect, 0.0, if active { tokens.bg3 } else { tokens.bg2 });
            }
            if active {
                painter.rect_filled(
                    Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
                    0.0,
                    tokens.accent,
                );
            }
            if response.has_focus() {
                painter.rect_stroke(
                    rect.shrink(1.0),
                    0.0,
                    Stroke::new(1.0, tokens.accent),
                    egui::StrokeKind::Inside,
                );
            }
            painter.text(
                Pos2::new(rect.left() + 12.0, rect.center().y),
                egui::Align2::CENTER_CENTER,
                glyph,
                FontId::proportional(13.0),
                theme_color(color, tokens.text),
            );
            let text_rect = Rect::from_min_max(
                Pos2::new(rect.left() + 26.0, rect.top()),
                Pos2::new((rect.right() - 48.0).max(rect.left() + 26.0), rect.bottom()),
            );
            let clipped = painter.with_clip_rect(text_rect);
            clipped.text(
                Pos2::new(rect.left() + 26.0, rect.top() + 5.0),
                egui::Align2::LEFT_TOP,
                title,
                FontId::monospace(13.0),
                tokens.text,
            );
            clipped.text(
                Pos2::new(rect.left() + 26.0, rect.bottom() - 4.0),
                egui::Align2::LEFT_BOTTOM,
                word,
                FontId::monospace(11.5),
                tokens.text2,
            );
            painter.text(
                Pos2::new(rect.right() - 8.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                format!("#{}", agent.pane_id),
                FontId::monospace(11.5),
                tokens.text2,
            );
            let clicked = response.clicked();
            if clicked {
                if self.composition.is_some() {
                    self.error = Some(
                        label(
                            lang,
                            "Finish or cancel composition before switching panes",
                            "切換窗格前請完成或取消輸入",
                        )
                        .into(),
                    );
                    continue;
                }
                self.send(GuiAction::FocusPane {
                    pane_id: agent.pane_id,
                });
                self.terminal_focus = true;
                self.focus_after_pane = Some(agent.pane_id);
                self.sidebar_overlay = false;
            }
        }
    }

    pub(super) fn recent_list(&mut self, ui: &mut egui::Ui) {
        let lang = self.language;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(label(lang, "Recent conversations", "最近的對話"))
                    .font(FontId::monospace(11.5))
                    .color(self.tokens().text2),
            );
            if self
                .icon_button(ui, '\u{E72C}', "↻", label(lang, "Refresh", "重新整理"))
                .clicked()
            {
                self.send(GuiAction::RefreshSessions);
            }
        });
        match self.state.session_index {
            SessionIndexState::Ready => {}
            SessionIndexState::Scanning => {
                ui.label(label(lang, "Updating conversations…", "正在更新對話…"));
            }
            SessionIndexState::Partial => {
                ui.label(label(
                    lang,
                    "Some sources are unavailable",
                    "部分對話來源無法讀取",
                ));
            }
            SessionIndexState::Unavailable => {
                ui.label(label(
                    lang,
                    "Conversation sources are unavailable",
                    "無法讀取對話來源",
                ));
            }
        }
        ui.collapsing(label(lang, "Sources", "對話來源"), |ui| {
            for source in &self.state.session_sources {
                let status = if source.reason.is_some() {
                    label(lang, "Unavailable", "無法讀取")
                } else if source.partial {
                    label(lang, "Partial", "部分資料")
                } else {
                    label(lang, "Ready", "就緒")
                };
                let response = ui.label(format!("{} · {status}", source.agent));
                if let Some(reason) = source.reason {
                    response.on_hover_text(reason.to_string());
                }
            }
        });
        let search_label = label(lang, "Search recent conversations", "搜尋最近的對話");
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .id(egui::Id::new("crewdesk-recent-search"))
                .hint_text(search_label)
                .return_key(None),
        );
        search.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, search_label)
        });
        let query = self.search.to_lowercase();
        let mut count = 0;
        for row in self.state.recent.clone() {
            let display = if self.privacy {
                label(lang, "Conversation", "對話").to_owned()
            } else {
                row.title.clone()
            };
            let details = if self.privacy {
                String::new()
            } else {
                format!("\n{} · {} · {}", row.agent, row.project, row.activity)
            };
            if !query.is_empty()
                && if self.privacy {
                    !display.to_lowercase().contains(&query)
                } else {
                    !row.matches(&query)
                }
            {
                continue;
            }
            count += 1;
            self.resume_buttons(ui, &row, format!("{display}{details}"));
            if let Some(reason) = &row.resume_unavailable {
                ui.label(label(lang, "Unavailable", "無法續開"))
                    .on_hover_text(reason.to_string());
            }
        }
        if count == 0 {
            ui.label(if query.is_empty() {
                label(lang, "No recent conversations", "沒有最近的對話")
            } else {
                label(lang, "No matching conversations", "沒有符合的對話")
            });
        }
    }

    pub(super) fn resume_buttons(
        &mut self,
        ui: &mut egui::Ui,
        row: &RecentRow,
        title: String,
    ) -> (egui::Response, egui::Response) {
        let enabled =
            row.resume_unavailable.is_none() && !self.state.pending_resumes.contains(&row.id);
        let responses = ui
            .add_enabled_ui(enabled, |ui| {
                ui.horizontal(|ui| {
                    (
                        ui.button(title),
                        ui.button(label(self.language, "New tab", "新分頁")),
                    )
                })
                .inner
            })
            .inner;
        let repeated_enter = ui.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        repeat: true,
                        ..
                    }
                )
            })
        });
        for (response, new_tab) in [(&responses.0, false), (&responses.1, true)] {
            if response.clicked()
                && !response.double_clicked()
                && !repeated_enter
                && !self.state.pending_resumes.contains(&row.id)
            {
                match self.backend.send(GuiAction::Resume {
                    id: row.id.clone(),
                    new_tab,
                }) {
                    Ok(()) => {
                        self.state.pending_resumes.insert(row.id.clone());
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
        responses
    }

    fn sidebar_contents(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_height();
        if available < 208.0 {
            egui::ScrollArea::vertical()
                .id_salt("compact-navigation")
                .show(ui, |ui| {
                    self.agents_list(ui);
                    ui.separator();
                    self.recent_list(ui);
                    ui.label(label(
                        self.language,
                        "Resize the window to adjust the section divider",
                        "放大視窗以調整區段分隔線",
                    ));
                });
            return;
        }
        let top = (available * self.split).clamp(100.0, available - 108.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), top),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                // allocate_ui_with_layout otherwise reserves only the used child height.
                ui.set_min_height(top);
                egui::ScrollArea::vertical()
                    .max_height(top)
                    .id_salt("agent-scroll")
                    .show(ui, |ui| self.agents_list(ui));
            },
        );
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 12.0),
            Sense::click_and_drag(),
        );
        let name = label(
            self.language,
            "Agents and recent conversations divider, vertical adjustment",
            "代理與最近對話分隔線，垂直調整",
        );
        response.widget_info(|| egui::WidgetInfo::slider(true, (self.split * 100.0) as f64, name));
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        ui.painter().hline(
            rect.x_range(),
            rect.center().y,
            Stroke::new(
                if response.has_focus() { 2.0 } else { 1.0 },
                if response.has_focus() || response.hovered() || response.dragged() {
                    self.tokens().accent
                } else {
                    self.tokens().border
                },
            ),
        );
        if response.dragged() {
            self.split = adjust_split(self.split, available, response.drag_delta().y);
        }
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let (up, down, home, end, shift) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Home),
                    i.key_pressed(egui::Key::End),
                    i.modifiers.shift,
                )
            });
            let step = if shift { 32.0 } else { 8.0 };
            if up {
                self.split = adjust_split(self.split, available, -step);
            }
            if down {
                self.split = adjust_split(self.split, available, step);
            }
            if home {
                self.split = adjust_split(self.split, available, -available);
            }
            if end {
                self.split = adjust_split(self.split, available, available);
            }
        }
        egui::ScrollArea::vertical()
            .id_salt("recent-scroll")
            .show(ui, |ui| self.recent_list(ui));
    }

    pub(super) fn sidebar_panels(
        &mut self,
        ctx: &egui::Context,
        lang: Lang,
        width: f32,
        mode: SidebarMode,
    ) {
        match mode {
            SidebarMode::Expanded => {
                let panel = egui::SidePanel::left("crewdesk-sidebar")
                    .resizable(true)
                    .default_width(self.sidebar_width.unwrap_or(if width >= 1440.0 {
                        320.0
                    } else {
                        280.0
                    }))
                    .width_range(280.0..=(width - 640.0).clamp(280.0, 480.0))
                    .show(ctx, |ui| self.sidebar_contents(ui));
                let sidebar_width = panel.response.rect.width().clamp(280.0, 480.0);
                if self
                    .sidebar_width
                    .is_some_and(|old| (old - sidebar_width).abs() > 0.5)
                    && ctx.input(|i| i.pointer.primary_down())
                {
                    self.initial_resize_pending = true;
                }
                self.sidebar_width = Some(sidebar_width);
            }
            SidebarMode::Rail | SidebarMode::Overlay if width >= 800.0 => {
                egui::SidePanel::left("crewdesk-rail")
                    .exact_width(48.0)
                    .show(ctx, |ui| {
                        let agents_name = label(lang, "Agents", "代理");
                        let agents_response = ui.button(
                            egui::RichText::new(format!("A\n{}", self.state.agents.len()))
                                .monospace(),
                        );
                        agents_response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, agents_name)
                        });
                        let agents = agents_response.on_hover_text(agents_name).clicked();
                        let recent_name = label(lang, "Recent", "最近");
                        let recent_response = ui.button(
                            egui::RichText::new(format!("R\n{}", self.state.recent.len()))
                                .monospace(),
                        );
                        recent_response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, recent_name)
                        });
                        let recent = recent_response.on_hover_text(recent_name).clicked();
                        if agents || recent {
                            self.sidebar_overlay = true;
                        }
                    });
            }
            SidebarMode::Hidden | SidebarMode::Overlay | SidebarMode::Rail => {}
        }
    }

    pub(super) fn sidebar_overlay_modal(
        &mut self,
        ctx: &egui::Context,
        lang: Lang,
        width: f32,
        mode: SidebarMode,
        overlay_rect: Rect,
    ) {
        if mode == SidebarMode::Overlay {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.sidebar_overlay = false;
                if let Some(id) = self.sidebar_toggle_id {
                    ctx.memory_mut(|m| m.request_focus(id));
                }
            } else {
                let area = egui::Area::new(egui::Id::new("crewdesk-overlay"))
                    .kind(egui::UiKind::Modal)
                    .order(egui::Order::Foreground)
                    .fixed_pos(Pos2::new(ctx.content_rect().left(), overlay_rect.top()));
                egui::Modal::new(egui::Id::new("crewdesk-overlay"))
                    .area(area)
                    .backdrop_color(Color32::TRANSPARENT)
                    .show(ctx, |ui| {
                        ui.set_width((width - 32.0).clamp(1.0, 360.0));
                        ui.set_height(overlay_rect.height().max(1.0));
                        if ui
                            .button(label(lang, "Close sidebar", "關閉側欄"))
                            .clicked()
                        {
                            self.sidebar_overlay = false;
                            if let Some(id) = self.sidebar_toggle_id {
                                ctx.memory_mut(|m| m.request_focus(id));
                            }
                        }
                        self.sidebar_contents(ui);
                    });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responsive_sidebar_keeps_overlay_separate_from_main_layout() {
        assert_eq!(sidebar_mode(700.0, true, false), SidebarMode::Hidden);
        assert_eq!(sidebar_mode(700.0, true, true), SidebarMode::Overlay);
        assert_eq!(sidebar_mode(900.0, true, false), SidebarMode::Rail);
        assert_eq!(sidebar_mode(900.0, false, true), SidebarMode::Overlay);
        assert_eq!(sidebar_mode(1200.0, true, false), SidebarMode::Expanded);
        assert_eq!(sidebar_mode(1200.0, false, false), SidebarMode::Rail);
    }

    #[test]
    fn keyboard_splitter_respects_minima_and_compact_height() {
        assert_eq!(adjust_split(0.55, 200.0, 32.0), 0.55);
        assert!((adjust_split(0.55, 400.0, 8.0) - 0.57).abs() < 0.0001);
        assert_eq!(adjust_split(0.55, 400.0, -400.0), 0.25);
        assert!((adjust_split(0.55, 400.0, 400.0) - 0.73).abs() < 0.0001);
    }
}
