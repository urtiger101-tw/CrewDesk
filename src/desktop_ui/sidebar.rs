//! Left sidebar: agent and recent lists, section divider, narrow rail and overlay.

use crate::desktop_sessions::SourceStatus;
use crate::i18n::Lang;
use crewdesk_sessions::{GENERIC_TITLE_EN, GENERIC_TITLE_ZH};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use std::sync::Arc;

use super::{Desktop, GuiAction, RecentRow, SessionIndexState, agent_status, label, theme_color};

/// Height of one agent or recent row. Two single-line texts fit inside it.
const ROW_HEIGHT: f32 = 40.0;
const ROW_PADDING: f32 = 10.0;
/// Approximate width of the icon-font glyph inside the compact "New tab" button.
const ICON_GLYPH_WIDTH: f32 = 16.0;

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

/// Unix epoch milliseconds now. A clock before 1970 reads as 0.
fn now_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// Title for a recent row. Generic titles, and every title in privacy mode, use the
/// localized generic label instead of the stored text.
fn recent_title(row: &RecentRow, privacy: bool, lang: Lang) -> &str {
    if privacy || row.generic_title {
        label(lang, GENERIC_TITLE_EN, GENERIC_TITLE_ZH)
    } else {
        &row.title
    }
}

/// Joins the non-empty parts of a row with a middle dot.
fn join_parts(parts: [&str; 3]) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Second line of a recent row. A known activity instant reads as relative time;
/// otherwise the stored timestamp text is shown unchanged.
fn recent_details(row: &RecentRow, now_ms: i64, lang: Lang) -> String {
    let activity = match row.activity_at {
        Some(at) => {
            crate::desktop_sessions::relative_activity_local(at, now_ms, lang == Lang::ZhTw)
        }
        None => row.activity.clone(),
    };
    join_parts([row.agent.as_str(), row.project.as_str(), activity.as_str()])
}

/// Full, untruncated text for the tooltip: the complete title, then agent, project and
/// the original timestamp.
fn recent_tooltip(row: &RecentRow, title: &str) -> String {
    let raw = join_parts([
        row.agent.as_str(),
        row.project.as_str(),
        row.activity.as_str(),
    ]);
    if raw.is_empty() {
        title.to_owned()
    } else {
        let local = row
            .activity_at
            .and_then(crate::desktop_sessions::local_activity_timestamp);
        match local {
            Some(local) => format!("{title}\n{local} (local / 本機時間)\n{raw}"),
            None => format!("{title}\n{raw}"),
        }
    }
}

/// Text of one recent row. `tooltip` is `None` in privacy mode, where the row shows
/// only the generic title.
struct RowLines {
    title: String,
    details: String,
    tooltip: Option<String>,
}

fn recent_lines(row: &RecentRow, title: &str, privacy: bool, now_ms: i64, lang: Lang) -> RowLines {
    if privacy {
        return RowLines {
            title: recent_title(row, true, lang).to_owned(),
            details: String::new(),
            tooltip: None,
        };
    }
    RowLines {
        title: title.to_owned(),
        details: recent_details(row, now_ms, lang),
        tooltip: Some(recent_tooltip(row, title)),
    }
}

/// One line of text, elided with `…` to `width`. Control characters read as spaces.
fn elided_text(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut job = egui::text::LayoutJob::simple_singleline(flat, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    painter.layout_job(job)
}

/// Sources that are unavailable or only partly readable.
fn source_problem_count(sources: &[SourceStatus]) -> usize {
    sources
        .iter()
        .filter(|source| source.reason.is_some() || source.partial)
        .count()
}

/// Header badge text, or `None` when every source is healthy and the index is ready.
fn source_badge_text(state: SessionIndexState, sources: &[SourceStatus]) -> Option<String> {
    let problems = source_problem_count(sources);
    let degraded = matches!(
        state,
        SessionIndexState::Partial | SessionIndexState::Unavailable
    );
    match (problems, degraded) {
        (0, false) => None,
        (0, true) => Some("⚠".to_owned()),
        (count, _) => Some(format!("⚠ {count}")),
    }
}

fn source_status_word(source: &SourceStatus, lang: Lang) -> &'static str {
    if source.reason.is_some() {
        label(lang, "Unavailable", "無法讀取")
    } else if source.partial {
        label(lang, "Partial", "部分資料")
    } else {
        label(lang, "Ready", "就緒")
    }
}

/// Badge tooltip: a headline for the index state, then one line per source with its
/// status and reason.
fn source_tooltip(state: SessionIndexState, sources: &[SourceStatus], lang: Lang) -> String {
    let headline = if state == SessionIndexState::Unavailable {
        label(
            lang,
            "Conversation sources are unavailable",
            "無法讀取對話來源",
        )
    } else {
        label(lang, "Some sources are unavailable", "部分對話來源無法讀取")
    };
    std::iter::once(headline.to_owned())
        .chain(sources.iter().map(|source| {
            let status = source_status_word(source, lang);
            match source.reason {
                Some(reason) => format!("{} · {status} · {reason}", source.agent),
                None => format!("{} · {status}", source.agent),
            }
        }))
        .collect::<Vec<_>>()
        .join("\n")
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
                ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    active,
                    format!("{title} #{}, {word}", agent.pane_id),
                )
            });
            let response = response.on_hover_text(format!("{title} · {word}"));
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
            let text_width = text_rect.width();
            let title_galley = elided_text(
                &clipped,
                title,
                FontId::monospace(13.0),
                tokens.text,
                text_width,
            );
            clipped.galley(
                Pos2::new(rect.left() + 26.0, rect.top() + 5.0),
                title_galley,
                tokens.text,
            );
            let word_galley = elided_text(
                &clipped,
                word,
                FontId::monospace(11.5),
                tokens.text2,
                text_width,
            );
            let word_top = rect.bottom() - 4.0 - word_galley.size().y;
            clipped.galley(
                Pos2::new(rect.left() + 26.0, word_top),
                word_galley,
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
            self.source_badge(ui);
            if self
                .icon_button(ui, '\u{E72C}', "↻", label(lang, "Refresh", "重新整理"))
                .clicked()
            {
                self.send(GuiAction::RefreshSessions);
            }
        });
        if self.state.session_index == SessionIndexState::Scanning {
            ui.label(label(lang, "Updating…", "更新中…"));
        }
        ui.collapsing(label(lang, "Sources", "對話來源"), |ui| {
            for source in &self.state.session_sources {
                let status = source_status_word(source, lang);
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
            let display = recent_title(&row, self.privacy, lang).to_owned();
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
            self.resume_buttons(ui, &row, display);
            if let Some(reason) = &row.resume_unavailable {
                ui.add(egui::Label::new(label(lang, "Unavailable", "無法續開")).truncate())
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

    /// Shows one recent row: the row resumes in place and the icon button opens a new
    /// tab. Returns `(row, new_tab)` responses.
    pub(super) fn resume_buttons(
        &mut self,
        ui: &mut egui::Ui,
        row: &RecentRow,
        title: String,
    ) -> (egui::Response, egui::Response) {
        let lang = self.language;
        let enabled =
            row.resume_unavailable.is_none() && !self.state.pending_resumes.contains(&row.id);
        let lines = recent_lines(row, &title, self.privacy, now_epoch_ms(), lang);
        let responses = ui
            .add_enabled_ui(enabled, |ui| {
                ui.horizontal(|ui| {
                    let icon_reserve = ui.spacing().button_padding.x * 2.0
                        + ICON_GLYPH_WIDTH
                        + ui.spacing().item_spacing.x;
                    let row_width = ui.available_width() - icon_reserve;
                    let row_response = self.recent_row(ui, row_width, &lines);
                    let new_tab =
                        self.icon_button(ui, '\u{E710}', "+", label(lang, "New tab", "新分頁"));
                    (row_response, new_tab)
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

    /// The whole row is the resume target. Its two lines are elided to the row width,
    /// so the row cannot widen the sidebar; the full text is the hover tooltip.
    fn recent_row(&self, ui: &mut egui::Ui, width: f32, lines: &RowLines) -> egui::Response {
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(width.max(0.0), ROW_HEIGHT), Sense::click());
        let tokens = self.tokens();
        let enabled = ui.is_enabled();
        let (title_color, details_color) = if enabled {
            (tokens.text, tokens.text2)
        } else {
            (tokens.text2, tokens.muted)
        };
        let painter = ui.painter().with_clip_rect(rect);
        if response.hovered() {
            painter.rect_filled(rect, 0.0, tokens.bg2);
        }
        if response.has_focus() {
            painter.rect_stroke(
                rect.shrink(1.0),
                0.0,
                Stroke::new(1.0, tokens.accent),
                egui::StrokeKind::Inside,
            );
        }
        let text_width = (rect.width() - 2.0 * ROW_PADDING).max(0.0);
        let left = rect.left() + ROW_PADDING;
        let title = elided_text(
            &painter,
            &lines.title,
            FontId::proportional(13.0),
            title_color,
            text_width,
        );
        let title_height = title.size().y;
        if lines.details.is_empty() {
            let top = rect.center().y - title_height / 2.0;
            painter.galley(Pos2::new(left, top), title, title_color);
        } else {
            painter.galley(Pos2::new(left, rect.top() + 5.0), title, title_color);
            let details = elided_text(
                &painter,
                &lines.details,
                FontId::monospace(11.5),
                details_color,
                text_width,
            );
            let details_top = rect.top() + 6.0 + title_height;
            painter.galley(Pos2::new(left, details_top), details, details_color);
        }
        let accessible = if lines.details.is_empty() {
            lines.title.clone()
        } else {
            format!("{}, {}", lines.title, lines.details)
        };
        response.widget_info(move || {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, accessible.clone())
        });
        match &lines.tooltip {
            Some(text) => response.on_hover_text(text.as_str()),
            None => response,
        }
    }

    /// Compact source-health badge on the "Recent conversations" header. Its tooltip
    /// lists each source with its status and reason.
    fn source_badge(&self, ui: &mut egui::Ui) {
        let lang = self.language;
        let Some(text) = source_badge_text(self.state.session_index, &self.state.session_sources)
        else {
            return;
        };
        let tooltip = source_tooltip(self.state.session_index, &self.state.session_sources, lang);
        let theme = if self.light {
            &self.light_theme
        } else {
            &self.configured_theme
        };
        let (_, color, _) = theme.status(crate::api::Status::Blocked);
        let badge = egui::RichText::new(text)
            .font(FontId::monospace(11.5))
            .color(theme_color(color, self.tokens().text));
        let response = ui.label(badge);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &tooltip));
        response.on_hover_text(tooltip);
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
    use crate::desktop_sessions::SafeReason;
    use crate::desktop_ui::{DesktopBackend, GuiState};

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

    const NOW_MS: i64 = 1_767_225_600_000;
    const LONG_ASCII_TITLE: &str =
        "Investigate why the sidebar grows past its width range when titles are long ";
    const LONG_CJK_TITLE: &str = "這是一段很長的對話標題用來確認側欄不會因為單行文字而變寬";

    struct NullBackend;

    impl DesktopBackend for NullBackend {
        fn poll(&mut self) -> Option<GuiState> {
            None
        }
        fn send(&mut self, _action: GuiAction) -> Result<(), String> {
            Ok(())
        }
    }

    fn test_app(language: Lang, privacy: bool) -> Desktop {
        let theme = crate::theme::Theme::resolve(
            &crate::theme::ThemeCfg::default(),
            &crate::theme::ClientEnv::default(),
        );
        Desktop {
            instance: None,
            backend: Box::new(NullBackend),
            state: GuiState::default(),
            language,
            light: false,
            applied_light: None,
            icons_available: false,
            palette_open: false,
            palette_focus_needed: false,
            palette_query: String::new(),
            palette_previous_focus: None,
            palette_previous_pane: None,
            configured_theme: theme.clone(),
            light_theme: theme,
            sidebar: true,
            sidebar_overlay: false,
            sidebar_toggle_id: None,
            split: 0.55,
            sidebar_width: None,
            search: String::new(),
            privacy,
            terminal_focus: false,
            selection: None,
            composition: None,
            ime_suppressed: false,
            app_drag: None,
            local_drag: None,
            error: None,
            confirm_quit: false,
            toolbar_visible: None,
            prefix_pending: false,
            prefix_target: None,
            chooser: false,
            confirm_control: None,
            confirm_focus_needed: false,
            rename: None,
            list_keys: false,
            list_keys_scroll: 0.0,
            list_keys_scroll_pending: false,
            list_keys_overflow: false,
            copy_cursor: None,
            initialized_width: true,
            initial_resize_pending: false,
            history: std::collections::HashMap::new(),
            focus_after_pane: None,
            focus_after_tab: None,
        }
    }

    fn synthetic_row(id: usize, title: &str) -> RecentRow {
        RecentRow {
            id: format!("synthetic-{id}"),
            title: title.into(),
            agent: "Claude".into(),
            project: "crewdesk".into(),
            activity: "2026-01-01T00:00:00.000Z".into(),
            activity_source: crate::desktop_sessions::ActivitySource::RecordTimestamp,
            message_count: Some(3),
            resume_unavailable: None,
            stale: false,
            generic_title: false,
            activity_at: Some(NOW_MS - 3 * 60_000),
        }
    }

    fn raw_input(width: f32, height: f32) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(width, height),
            )),
            ..Default::default()
        }
    }

    #[test]
    fn long_recent_titles_keep_the_expanded_sidebar_inside_its_width_range() {
        for window_width in [1100.0_f32, 1600.0] {
            let mut app = test_app(Lang::ZhTw, false);
            app.state.recent = vec![
                synthetic_row(0, &LONG_ASCII_TITLE.repeat(12)),
                synthetic_row(1, &LONG_CJK_TITLE.repeat(8)),
            ];
            let ctx = egui::Context::default();
            for _ in 0..3 {
                let _ = ctx.run(raw_input(window_width, 1000.0), |ctx| {
                    app.sidebar_panels(ctx, Lang::ZhTw, window_width, SidebarMode::Expanded);
                });
            }
            let max_width = (window_width - 640.0).clamp(280.0, 480.0);
            let panel =
                egui::containers::panel::PanelState::load(&ctx, egui::Id::new("crewdesk-sidebar"))
                    .expect("expanded sidebar stores its panel state");
            assert!(
                panel.rect.width() <= max_width + 0.5,
                "sidebar {}px exceeds its {max_width}px range at window {window_width}px",
                panel.rect.width()
            );
        }
    }

    #[test]
    fn recent_row_with_long_text_stays_inside_a_fixed_width_panel() {
        for title in [LONG_ASCII_TITLE.repeat(12), LONG_CJK_TITLE.repeat(8)] {
            let mut app = test_app(Lang::En, false);
            let row = synthetic_row(0, &title);
            let ctx = egui::Context::default();
            let mut responses = None;
            for _ in 0..2 {
                let _ = ctx.run(raw_input(1000.0, 600.0), |ctx| {
                    egui::SidePanel::left("row-test-panel")
                        .exact_width(280.0)
                        .show(ctx, |ui| {
                            responses = Some(app.resume_buttons(ui, &row, title.clone()));
                        });
                });
            }
            let panel =
                egui::containers::panel::PanelState::load(&ctx, egui::Id::new("row-test-panel"))
                    .expect("fixed panel stores its state");
            assert!(
                (panel.rect.width() - 280.0).abs() < 0.5,
                "fixed 280px panel grew to {}px",
                panel.rect.width()
            );
            let (row_response, new_tab) = responses.expect("row was drawn");
            let right = panel.rect.right() + 0.5;
            assert!(row_response.rect.right() <= right, "row escapes the panel");
            assert!(
                new_tab.rect.right() <= right,
                "New tab button escapes the panel"
            );
            assert!(new_tab.rect.left() >= row_response.rect.right());
            assert!(row_response.rect.width() > 100.0, "row keeps usable width");
        }
    }

    #[test]
    fn long_text_is_elided_with_an_ellipsis_within_its_width() {
        let ctx = egui::Context::default();
        let mut checked = 0;
        let _ = ctx.run(raw_input(800.0, 600.0), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for text in [LONG_ASCII_TITLE.repeat(12), LONG_CJK_TITLE.repeat(8)] {
                    let galley = elided_text(
                        ui.painter(),
                        &text,
                        FontId::proportional(13.0),
                        Color32::WHITE,
                        200.0,
                    );
                    assert!(galley.elided, "long text must be elided");
                    assert!(galley.size().x <= 200.5, "elided text fits its width");
                    checked += 1;
                }
                let short = elided_text(
                    ui.painter(),
                    "Short",
                    FontId::proportional(13.0),
                    Color32::WHITE,
                    200.0,
                );
                assert!(!short.elided, "short text is not elided");
            });
        });
        assert_eq!(checked, 2);
    }

    #[test]
    fn activity_reads_relative_time_when_the_instant_is_known() {
        let mut row = synthetic_row(0, "Fix the parser");
        assert_eq!(
            recent_details(&row, NOW_MS, Lang::En),
            "Claude · crewdesk · 3 min ago"
        );
        assert_eq!(
            recent_details(&row, NOW_MS, Lang::ZhTw),
            "Claude · crewdesk · 3 分鐘前"
        );
        row.activity_at = None;
        assert_eq!(
            recent_details(&row, NOW_MS, Lang::En),
            "Claude · crewdesk · 2026-01-01T00:00:00.000Z"
        );
    }

    #[test]
    fn tooltip_keeps_full_title_and_timestamp_and_privacy_reveals_neither() {
        let title = LONG_CJK_TITLE.repeat(8);
        let row = synthetic_row(0, &title);
        let shown = recent_lines(&row, &title, false, NOW_MS, Lang::En);
        let tooltip = shown.tooltip.expect("tooltip outside privacy mode");
        assert!(tooltip.starts_with(&title));
        assert!(tooltip.ends_with("Claude · crewdesk · 2026-01-01T00:00:00.000Z"));

        let private = recent_lines(&row, &title, true, NOW_MS, Lang::En);
        assert!(private.tooltip.is_none());
        assert!(private.details.is_empty());
        assert_eq!(private.title, "Conversation");
    }

    #[test]
    fn generic_titles_are_localized_and_privacy_hides_stored_text() {
        let mut generic = synthetic_row(0, crewdesk_sessions::GENERIC_TITLE);
        generic.generic_title = true;
        assert_eq!(recent_title(&generic, false, Lang::En), "Conversation");
        assert_eq!(recent_title(&generic, false, Lang::ZhTw), "對話");

        let stored = synthetic_row(1, "Private project plan");
        assert_eq!(
            recent_title(&stored, false, Lang::En),
            "Private project plan"
        );
        assert_eq!(recent_title(&stored, true, Lang::En), "Conversation");
        assert_eq!(recent_title(&stored, true, Lang::ZhTw), "對話");
    }

    fn source(agent: &str, partial: bool, reason: Option<SafeReason>) -> SourceStatus {
        SourceStatus {
            agent: agent.into(),
            profile: "test",
            partial,
            reason,
        }
    }

    #[test]
    fn source_badge_counts_unhealthy_sources_and_lists_each_one() {
        let sources = vec![
            source("Claude", false, None),
            source("Codex", false, Some(SafeReason::Unavailable)),
            source("OpenCode", true, None),
        ];
        assert_eq!(source_problem_count(&sources), 2);
        assert_eq!(
            source_badge_text(SessionIndexState::Ready, &sources).as_deref(),
            Some("⚠ 2")
        );
        let healthy = [source("Claude", false, None)];
        assert_eq!(source_badge_text(SessionIndexState::Ready, &healthy), None);
        assert_eq!(
            source_badge_text(SessionIndexState::Unavailable, &[]).as_deref(),
            Some("⚠")
        );

        let tooltip = source_tooltip(SessionIndexState::Partial, &sources, Lang::ZhTw);
        assert!(tooltip.starts_with("部分對話來源無法讀取"));
        assert!(tooltip.contains("Codex · 無法讀取 · Session source is unavailable"));
        assert!(tooltip.contains("OpenCode · 部分資料"));
        assert!(tooltip.contains("Claude · 就緒"));
        let unavailable = source_tooltip(SessionIndexState::Unavailable, &[], Lang::En);
        assert_eq!(unavailable, "Conversation sources are unavailable");
    }
}
