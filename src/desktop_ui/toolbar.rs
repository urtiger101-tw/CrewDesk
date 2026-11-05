//! Top tab strip, toolbar controls, the More menu and the bottom status bar.

use crate::desktop_protocol::{self as grid, GridTarget};
use crate::i18n::Lang;
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, FontId, Rect, Stroke, Vec2};

use super::{
    AgentRow, ConnectionState, Desktop, GuiAction, agent_status, control_title, label, theme_color,
};

/// Side of the painted split icon, in points.
const SPLIT_ICON_SIZE: f32 = 14.0;
/// Tab-strip width the attention badge takes, in points.
const ATTENTION_BADGE_RESERVE: f32 = 44.0;
const ATTENTION_BADGE_RADIUS: u8 = 9;

/// The two split controls. The new pane goes to the right or below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SplitAxis {
    /// `split-window -h`
    Right,
    /// `split-window -v`
    Down,
}

/// Urgency rank for a tab glyph: Blocked, then Working, then Done. Idle and
/// Unknown panes never raise a glyph.
fn urgency(state: grid::PaneState) -> Option<u8> {
    match state {
        grid::PaneState::Blocked => Some(3),
        grid::PaneState::Working => Some(2),
        grid::PaneState::Done => Some(1),
        grid::PaneState::Idle | grid::PaneState::Unknown => None,
    }
}

/// The state a tab's glyph shows, or `None` when none of its panes is urgent.
fn tab_glyph_state(states: impl IntoIterator<Item = grid::PaneState>) -> Option<grid::PaneState> {
    states
        .into_iter()
        .filter_map(|state| urgency(state).map(|rank| (rank, state)))
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, state)| state)
}

/// Glyph state for the tab that owns the panes with `tab_id` in the published frame.
fn tab_glyph_for(agents: &[AgentRow], tab_id: u64) -> Option<grid::PaneState> {
    tab_glyph_state(
        agents
            .iter()
            .filter(|agent| agent.tab_id == tab_id)
            .map(|agent| agent.state),
    )
}

/// Panes that count toward the attention badge: the Blocked-or-Done set that the
/// next-attention control cycles through.
fn needs_attention(state: grid::PaneState) -> bool {
    matches!(state, grid::PaneState::Blocked | grid::PaneState::Done)
}

/// Localized state word, the same one the sidebar shows.
fn state_word(state: grid::PaneState, lang: Lang) -> &'static str {
    crate::semantic::Presentation::from(agent_status(state)).word(lang)
}

fn attention_summary(count: usize, lang: Lang) -> String {
    match (lang, count) {
        (Lang::ZhTw, _) => format!("畫面中 {count} 個窗格需要注意"),
        (Lang::En, 1) => "1 pane in view needs attention".into(),
        (Lang::En, _) => format!("{count} panes in view need attention"),
    }
}

/// Owned copy of the badge text, built before any UI call so that it does not
/// borrow the application state.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AttentionBadge {
    count: usize,
    summary: String,
    /// The summary, then one line per pane unless privacy mode is on.
    tooltip: String,
}

impl AttentionBadge {
    /// `None` when no pane in view needs attention, so the badge stays hidden.
    fn from_agents(agents: &[AgentRow], privacy: bool, lang: Lang) -> Option<Self> {
        let rows: Vec<&AgentRow> = agents
            .iter()
            .filter(|agent| needs_attention(agent.state))
            .collect();
        if rows.is_empty() {
            return None;
        }
        let summary = attention_summary(rows.len(), lang);
        let tooltip = if privacy {
            summary.clone()
        } else {
            let lines = rows.iter().map(|row| {
                format!(
                    "#{} {} · {}",
                    row.pane_id,
                    row.title,
                    state_word(row.state, lang)
                )
            });
            std::iter::once(summary.clone())
                .chain(lines)
                .collect::<Vec<_>>()
                .join("\n")
        };
        Some(Self {
            count: rows.len(),
            summary,
            tooltip,
        })
    }
}

/// The half of the icon box that the new pane takes.
fn new_pane_half(icon: Rect, axis: SplitAxis) -> Rect {
    let center = icon.center();
    match axis {
        SplitAxis::Right => Rect::from_min_max(egui::pos2(center.x, icon.top()), icon.max),
        SplitAxis::Down => Rect::from_min_max(egui::pos2(icon.left(), center.y), icon.max),
    }
}

/// Outline of the pane area with the new pane's half filled. Drawn with shapes,
/// so it needs no icon font.
fn paint_split_icon(painter: &egui::Painter, rect: Rect, axis: SplitAxis, color: Color32) {
    let icon = Rect::from_center_size(rect.center(), Vec2::splat(SPLIT_ICON_SIZE));
    painter.rect_stroke(
        icon,
        1.0,
        Stroke::new(1.25, color),
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(new_pane_half(icon, axis).shrink(2.0), 1.0, color);
}

/// An ordinary button frame around the painted split icon. `name` is both the
/// hover tooltip and the accessible label.
fn split_icon_button(ui: &mut egui::Ui, axis: SplitAxis, name: &str) -> egui::Response {
    let response = ui.add(egui::Button::new(""));
    let color = ui.style().interact(&response).text_color();
    paint_split_icon(ui.painter(), response.rect, axis, color);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    response.on_hover_text(name)
}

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
        let badge = AttentionBadge::from_agents(&self.state.agents, self.privacy, lang);
        egui::TopBottomPanel::top("tabs")
            .exact_height(36.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let toggle =
                        self.icon_button(ui, '\u{E700}', "☰", label(lang, "Sidebar", "側欄"));
                    self.sidebar_toggle_id = Some(toggle.id);
                    if toggle.clicked() {
                        if ctx.content_rect().width() < 1100.0 {
                            self.sidebar_overlay = !self.sidebar_overlay;
                        } else {
                            self.sidebar = !self.sidebar;
                            self.initial_resize_pending = true;
                        }
                    }
                    let controls_reserve = if self.toolbar_shown() { 184.0 } else { 90.0 };
                    let badge_reserve = badge.as_ref().map_or(0.0, |_| ATTENTION_BADGE_RESERVE);
                    let reserve = controls_reserve + badge_reserve;
                    let tab_width = (ui.available_width() - reserve).max(60.0);
                    egui::ScrollArea::horizontal()
                        .id_salt("crewdesk-tabs-scroll")
                        .max_width(tab_width)
                        .max_height(30.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(frame) = self.state.frame.clone() {
                                    for tab in &frame.tabs {
                                        self.tab_chip(
                                            ui,
                                            tab,
                                            frame.active_tab == Some(tab.tab_id),
                                            lang,
                                        );
                                    }
                                }
                            });
                        });
                    if let Some(badge) = &badge {
                        self.attention_badge(ui, ctx, badge);
                    }
                    if self
                        .icon_button(ui, '\u{E710}', "+", label(lang, "New tab", "新增分頁"))
                        .clicked()
                    {
                        self.send(GuiAction::NewTab);
                    }
                    if self.toolbar_shown()
                        && let Some(controls) = self.state.controls.clone()
                    {
                        self.toolbar_controls(ui, ctx, &controls, lang);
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

    /// Glyph and color for a pane state, from the same theme the sidebar uses.
    fn state_glyph(&self, state: grid::PaneState, default: Color32) -> (&'static str, Color32) {
        let theme = if self.light {
            &self.light_theme
        } else {
            &self.configured_theme
        };
        let (glyph, color, _) = theme.status(agent_status(state));
        (glyph, theme_color(color, default))
    }

    /// One tab chip. It leads with the glyph of the tab's most urgent pane in view.
    fn tab_chip(&mut self, ui: &mut egui::Ui, tab: &grid::TabMeta, active: bool, lang: Lang) {
        let tokens = self.tokens();
        let text_color = if active { tokens.text } else { tokens.text2 };
        let title: &str = if self.privacy {
            label(lang, "Tab", "分頁")
        } else {
            &tab.title
        };
        let urgent = tab
            .state
            .or_else(|| tab_glyph_for(&self.state.agents, tab.tab_id));
        let mut job = LayoutJob::default();
        if let Some(state) = urgent {
            let (glyph, color) = self.state_glyph(state, text_color);
            job.append(
                glyph,
                0.0,
                TextFormat {
                    font_id: FontId::proportional(12.0),
                    color,
                    ..Default::default()
                },
            );
            job.append(
                " ",
                0.0,
                TextFormat {
                    font_id: FontId::monospace(12.0),
                    color: text_color,
                    ..Default::default()
                },
            );
        }
        job.append(
            title,
            0.0,
            TextFormat {
                font_id: FontId::monospace(12.0),
                color: text_color,
                ..Default::default()
            },
        );
        let response = ui.add(
            egui::Button::new(job)
                .fill(if active { tokens.bg3 } else { tokens.bg1 })
                .stroke(Stroke::new(1.0, tokens.border)),
        );
        let response = match urgent {
            Some(state) => {
                let word = state_word(state, lang);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("{title}, {word}"),
                    )
                });
                response.on_hover_text(word)
            }
            None => response,
        };
        if active {
            ui.painter().hline(
                response.rect.x_range(),
                response.rect.bottom() - 1.0,
                Stroke::new(2.0, tokens.accent),
            );
        }
        if response.clicked() {
            if self.composition.is_some() {
                self.error = Some(
                    label(
                        lang,
                        "Finish or cancel composition before switching tabs",
                        "切換分頁前請完成或取消輸入",
                    )
                    .into(),
                );
            } else {
                self.send(GuiAction::SwitchTab { tab_id: tab.tab_id });
                self.terminal_focus = true;
                self.focus_after_tab = Some(tab.tab_id);
            }
        }
    }

    /// Use the daemon's configured control, preserving its scope and guards.
    fn attention_badge(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, badge: &AttentionBadge) {
        let tokens = self.tokens();
        let control = self.state.controls.as_ref().and_then(|controls| {
            controls
                .next_attention
                .as_deref()
                .and_then(|id| controls.control(id))
                .cloned()
        });
        let response = ui.add_enabled(
            control.is_some() && self.state.connection == ConnectionState::Connected,
            egui::Button::new(
                egui::RichText::new(badge.count.to_string())
                    .font(FontId::monospace(11.5))
                    .color(tokens.bg0),
            )
            .fill(tokens.accent)
            .corner_radius(egui::CornerRadius::same(ATTENTION_BADGE_RADIUS)),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                control.is_some(),
                badge.summary.as_str(),
            )
        });
        if response.clicked()
            && let Some(control) = control
        {
            self.activate_control(ctx, &control);
        }
        response
            .on_hover_text(badge.tooltip.as_str())
            .on_disabled_hover_text(badge.tooltip.as_str());
    }

    /// Split and zoom buttons of the published toolbar, addressed by position.
    fn toolbar_controls(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        controls: &grid::GridControls,
        lang: Lang,
    ) {
        for (index, axis) in [(2, SplitAxis::Right), (3, SplitAxis::Down)] {
            if let Some(control) = controls.buttons.get(index) {
                let title = control_title(control, lang);
                if split_icon_button(ui, axis, &title).clicked() {
                    self.activate_control(ctx, control);
                }
            }
        }
        if let Some(control) = controls.buttons.get(4) {
            let title = control_title(control, lang);
            if self.icon_button(ui, '\u{E8A3}', "◻", &title).clicked() {
                self.activate_control(ctx, control);
            }
        }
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
                if let Some(frame) = &self.state.frame {
                    let workspace = if self.privacy {
                        label(lang, "Workspace", "工作區")
                    } else {
                        frame
                            .workspaces
                            .iter()
                            .find(|w| Some(w.workspace_id) == frame.active_workspace)
                            .map_or(label(lang, "No workspace", "無工作區"), |w| {
                                w.name.as_str()
                            })
                    };
                    ui.separator();
                    ui.label(workspace);
                    ui.separator();
                    ui.label(match lang {
                        Lang::En => format!("{} panes in view", frame.layouts.len()),
                        Lang::ZhTw => format!("畫面中 {} 個窗格", frame.layouts.len()),
                    });
                    ui.separator();
                    ui.label(attention_summary(
                        self.state
                            .agents
                            .iter()
                            .filter(|a| needs_attention(a.state))
                            .count(),
                        lang,
                    ));
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_ui::{DesktopBackend, GuiState};
    use grid::PaneState::{Blocked, Done, Idle, Unknown, Working};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn row(pane_id: u64, tab_id: u64, state: grid::PaneState, title: &str) -> AgentRow {
        AgentRow {
            pane_id,
            title: title.into(),
            state,
            tab_id,
        }
    }

    #[test]
    fn attention_set_is_the_blocked_or_done_states_next_attention_cycles() {
        assert!(needs_attention(Blocked));
        assert!(needs_attention(Done));
        for state in [Idle, Working, Unknown] {
            assert!(!needs_attention(state), "{state:?}");
        }
    }

    #[test]
    fn attention_badge_counts_panes_in_view_and_lists_them_outside_privacy() {
        let agents = [
            row(3, 1, Blocked, "Claude"),
            row(5, 1, Working, "Build"),
            row(7, 2, Done, "Codex"),
            row(9, 2, Idle, "shell"),
        ];
        let badge = AttentionBadge::from_agents(&agents, false, Lang::En)
            .expect("two panes need attention");
        assert_eq!(badge.count, 2);
        assert_eq!(badge.summary, "2 panes in view need attention");
        assert!(badge.tooltip.starts_with(&badge.summary));
        assert!(badge.tooltip.contains("#3 Claude · needs input"));
        assert!(badge.tooltip.contains("#7 Codex · done"));
        assert!(!badge.tooltip.contains("Build"));
        assert!(!badge.tooltip.contains("shell"));
    }

    #[test]
    fn attention_badge_in_privacy_mode_shows_only_the_count() {
        let agents = [row(3, 1, Blocked, "Claude"), row(7, 2, Done, "Codex")];
        let badge = AttentionBadge::from_agents(&agents, true, Lang::En).expect("badge");
        assert_eq!(badge.count, 2);
        assert_eq!(badge.tooltip, badge.summary);
        assert!(!badge.tooltip.contains("Claude"));
        assert!(!badge.tooltip.contains('#'));
    }

    #[test]
    fn attention_badge_is_hidden_without_attention_and_localized_otherwise() {
        let quiet = [row(1, 1, Working, "a"), row(2, 1, Idle, "b")];
        assert!(AttentionBadge::from_agents(&quiet, false, Lang::En).is_none());
        assert!(AttentionBadge::from_agents(&[], false, Lang::ZhTw).is_none());

        let one = [row(4, 1, Done, "x")];
        let en = AttentionBadge::from_agents(&one, false, Lang::En).expect("badge");
        assert_eq!(en.summary, "1 pane in view needs attention");
        let zh = AttentionBadge::from_agents(&one, false, Lang::ZhTw).expect("badge");
        assert_eq!(zh.summary, "畫面中 1 個窗格需要注意");
        assert!(zh.tooltip.contains("#4 x · 已完成"));
    }

    #[test]
    fn tab_glyph_shows_the_most_urgent_state_and_nothing_for_quiet_tabs() {
        assert_eq!(tab_glyph_state([Done, Working]), Some(Working));
        assert_eq!(tab_glyph_state([Done, Blocked, Working]), Some(Blocked));
        assert_eq!(tab_glyph_state([Done]), Some(Done));
        assert_eq!(tab_glyph_state([Idle, Unknown]), None);
        assert_eq!(tab_glyph_state(std::iter::empty()), None);
    }

    #[test]
    fn each_tab_glyph_reflects_only_the_panes_it_owns() {
        let agents = [
            row(1, 10, Idle, "a"),
            row(2, 20, Done, "b"),
            row(3, 20, Working, "c"),
        ];
        assert_eq!(tab_glyph_for(&agents, 10), None);
        assert_eq!(tab_glyph_for(&agents, 20), Some(Working));
        assert_eq!(tab_glyph_for(&agents, 30), None);
    }

    #[test]
    fn split_icons_fill_the_half_the_new_pane_takes() {
        let icon = Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::splat(14.0));
        let right = new_pane_half(icon, SplitAxis::Right);
        assert_eq!((right.left(), right.right()), (7.0, 14.0));
        assert_eq!((right.top(), right.bottom()), (0.0, 14.0));
        let down = new_pane_half(icon, SplitAxis::Down);
        assert_eq!((down.top(), down.bottom()), (7.0, 14.0));
        assert_eq!((down.left(), down.right()), (0.0, 14.0));
        assert_ne!(right, down);
    }

    /// Stands in for the daemon link; the accessibility test sends nothing.
    struct SilentBackend;

    impl DesktopBackend for SilentBackend {
        fn poll(&mut self) -> Option<GuiState> {
            None
        }

        fn send(&mut self, _action: GuiAction) -> Result<(), String> {
            Ok(())
        }
    }

    fn control(index: usize, key: &str, en: &str, zh: &str) -> grid::GridControl {
        grid::GridControl {
            id: format!("toolbar:{index}"),
            key: key.into(),
            label: en.into(),
            label_zh_tw: zh.into(),
            action: grid::GridControlAction::Core,
            confirmation: false,
        }
    }

    /// One tab with a blocked pane and the five default toolbar buttons, so the
    /// strip shows the badge, a tab glyph, both split icons and zoom.
    fn strip_app(lang: Lang, privacy: bool) -> Desktop {
        let theme = crate::theme::Theme::resolve(
            &crate::theme::ThemeCfg::default(),
            &crate::theme::ClientEnv::default(),
        );
        let frame = grid::GridFrame {
            daemon_epoch: "synthetic".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols: 1, rows: 1 },
            workspaces: vec![grid::WorkspaceMeta {
                workspace_id: 11,
                name: "Workspace A".into(),
            }],
            tabs: vec![grid::TabMeta {
                state: None,
                tab_id: 4,
                workspace_id: 11,
                title: "Tab A".into(),
            }],
            pane_metadata: vec![],
            active_workspace: Some(11),
            active_tab: Some(4),
            active_pane: Some(7),
            focus: grid::FocusState::default(),
            layouts: vec![],
            panes: vec![],
        };
        let controls = grid::GridControls {
            next_attention: None,
            revision: 1,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![
                control(0, "F1", "hide", "隱藏"),
                control(1, "F2", "new", "新視窗"),
                control(2, "F3", "split│", "左右分割"),
                control(3, "F4", "split─", "上下分割"),
                control(4, "F5", "zoom", "縮放"),
            ],
            bindings: vec![],
        };
        let state = GuiState {
            frame: Some(Arc::new(frame)),
            controls: Some(Arc::new(controls)),
            connection: ConnectionState::Connected,
            agents: vec![row(7, 4, Blocked, "Claude")],
            ..Default::default()
        };
        Desktop {
            instance: None,
            backend: Box::new(SilentBackend),
            state,
            language: lang,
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
            sidebar: false,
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
            history: HashMap::new(),
            focus_after_pane: None,
            focus_after_tab: None,
        }
    }

    /// Accessible names (label, or value for label-role nodes) of everything the
    /// tab strip draws in one frame.
    fn drawn_names(app: &mut Desktop, lang: Lang) -> Vec<String> {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                Vec2::new(900.0, 600.0),
            )),
            ..Default::default()
        };
        let output = ctx.run(raw, |ctx| app.tab_strip(ctx, lang));
        let update = output
            .platform_output
            .accesskit_update
            .expect("accesskit is enabled for this context");
        update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn tab_status_summary_survives_without_visible_agents() {
        let mut app = strip_app(Lang::En, false);
        app.state.agents.clear();
        Arc::make_mut(app.state.frame.as_mut().unwrap()).tabs[0].state = Some(Blocked);
        let names = drawn_names(&mut app, Lang::En);
        assert!(names.iter().any(|name| name == "Tab A, needs input"));
    }

    #[test]
    fn status_bar_exposes_workspace_counts_and_hides_private_name() {
        for lang in [Lang::En, Lang::ZhTw] {
            for privacy in [false, true] {
                let mut app = strip_app(lang, privacy);
                let ctx = egui::Context::default();
                ctx.enable_accesskit();
                let output = ctx.run(egui::RawInput::default(), |ctx| app.status_bar(ctx, lang));
                let update = output.platform_output.accesskit_update.unwrap();
                let names: Vec<_> = update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| node.label().or(node.value()))
                    .collect();
                assert!(names.contains(&attention_summary(1, lang).as_str()));
                assert!(names.contains(&label(lang, "Connected", "已連線")));
                assert_eq!(names.contains(&"Workspace A"), !privacy);
            }
        }
    }

    #[test]
    fn toolbar_buttons_badge_and_tab_have_accessible_names_in_both_languages() {
        for lang in [Lang::En, Lang::ZhTw] {
            let names = drawn_names(&mut strip_app(lang, false), lang);
            let expected = [
                label(lang, "Sidebar", "側欄").to_owned(),
                label(lang, "New tab", "新增分頁").to_owned(),
                format!("[F3] {}", label(lang, "split│", "左右分割")),
                format!("[F4] {}", label(lang, "split─", "上下分割")),
                format!("[F5] {}", label(lang, "zoom", "縮放")),
                attention_summary(1, lang),
                format!("Tab A, {}", state_word(Blocked, lang)),
            ];
            for name in expected {
                assert!(
                    names.contains(&name),
                    "{lang:?}: missing {name:?} in {names:?}"
                );
            }
        }
    }

    #[test]
    fn privacy_mode_keeps_titles_out_of_drawn_names() {
        let names = drawn_names(&mut strip_app(Lang::En, true), Lang::En);
        assert!(names.iter().any(|name| name == "Tab, needs input"));
        assert!(
            names
                .iter()
                .any(|name| name == "1 pane in view needs attention")
        );
        assert!(
            names
                .iter()
                .all(|name| !name.contains("Tab A") && !name.contains("Claude"))
        );
    }
}
