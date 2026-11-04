//! Native CrewDesk presentation. The backend supplies validated, atomic frames.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::desktop_protocol::{
    self as grid, GridColor, GridFrame, GridTarget, KeyModifiers, TerminalKey,
};
use crate::i18n::Lang;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionState {
    #[default]
    Connecting,
    Connected,
    Disconnected,
    Unavailable,
}

/// All display strings are pre-sanitized by the producing core/index boundary.
#[derive(Clone, Debug)]
pub struct AgentRow {
    pub pane_id: u64,
    pub title: String,
    pub state: grid::PaneState,
    pub tab_id: u64,
}
pub type RecentRow = crate::desktop_sessions::SessionRow;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionIndexState {
    #[default]
    Ready,
    Scanning,
    Partial,
    Unavailable,
}
#[derive(Clone, Debug, Default)]
pub struct GuiState {
    pub frame: Option<Arc<GridFrame>>,
    pub controls: Option<Arc<grid::GridControls>>,
    pub connection: ConnectionState,
    pub agents: Vec<AgentRow>,
    pub recent: Vec<RecentRow>,
    pub pending_resumes: HashSet<String>,
    pub session_index: SessionIndexState,
    pub session_sources: Vec<crate::desktop_sessions::SourceStatus>,
    pub autofocus: String,
    pub notice: Option<String>,
    /// The daemon's answer to the latest rename request. The backend clears it
    /// whenever a new rename is sent, so an old answer never settles a prompt.
    pub rename_outcome: Option<RenameOutcome>,
}

#[derive(Clone, Debug)]
pub enum GuiAction {
    TextCommit {
        target: GridTarget,
        text: String,
    },
    Paste {
        target: GridTarget,
        text: String,
    },
    Key {
        target: GridTarget,
        key: TerminalKey,
        modifiers: KeyModifiers,
        repeat: bool,
    },
    Pointer {
        target: GridTarget,
        row: u16,
        col: u16,
        button: grid::PointerButton,
        kind: grid::PointerKind,
        modifiers: KeyModifiers,
    },
    Composition {
        target: GridTarget,
        active: bool,
    },
    FocusPane {
        pane_id: u64,
    },
    SwitchTab {
        tab_id: u64,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    NewPane,
    NewTab,
    RenameTab {
        tab_id: u64,
        name: String,
    },
    RenameWorkspace {
        workspace_id: u64,
        name: String,
    },
    Layout {
        name: String,
    },
    ToggleAutofocus,
    History {
        target: GridTarget,
        offset: u32,
    },
    Resume {
        id: String,
        new_tab: bool,
    },
    QuitAll,
    InvokeControl {
        revision: u64,
        id: String,
        pane_id: u64,
        confirmed: bool,
    },
    SetCopyBuffer {
        text: String,
    },
    RefreshSessions,
}

/// `poll` must be nonblocking. Invoke the registered callback after publishing new state.
/// `send` assigns request/input sequences and validates current daemon/target identity.
pub trait DesktopBackend: Send {
    fn poll(&mut self) -> Option<GuiState>;
    fn send(&mut self, action: GuiAction) -> Result<(), String>;
    fn set_repaint_callback(&mut self, _callback: Arc<dyn Fn() + Send + Sync>) {}
}

#[derive(Clone)]
struct Selection {
    target: GridTarget,
    revision: u64,
    history_epoch: u64,
    history_offset: u32,
    start: (u16, u16),
    end: (u16, u16),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DesktopPreferences {
    version: u32,
    language: String,
    light: bool,
    sidebar: bool,
    sidebar_width: Option<f32>,
    split: f32,
    privacy: bool,
}

impl DesktopPreferences {
    fn valid(&self) -> bool {
        self.version == 1
            && matches!(self.language.as_str(), "en" | "zh-TW")
            && self
                .sidebar_width
                .is_none_or(|width| width.is_finite() && (280.0..=480.0).contains(&width))
            && self.split.is_finite()
            && (0.0..=1.0).contains(&self.split)
    }
}

type CopyCursor = (GridTarget, (u16, u16), Option<(u16, u16)>);

/// One rename the GUI sent. The daemon's answer is matched against this value,
/// so a late answer can never settle a different prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameAttempt {
    pub target: grid::RenameTarget,
    pub id: u64,
    pub name: String,
}

/// What the daemon answered for a rename request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameReply {
    Applied,
    Rejected(grid::GridError),
    /// Delivery is uncertain, so the name may or may not have changed.
    Uncertain,
}

/// The daemon's answer for one rename attempt, published by the backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameOutcome {
    pub attempt: RenameAttempt,
    pub reply: RenameReply,
}

/// GUI-local rename prompt. The name is display-only: it never becomes a
/// command, path or launcher argument, and the daemon re-validates it.
struct RenamePrompt {
    target: grid::RenameTarget,
    /// Stable tab or workspace ID resolved from the frame when the prompt opened.
    id: u64,
    text: String,
    focus_needed: bool,
    error: Option<String>,
    /// An IME composition is in progress, so Enter selects a candidate instead
    /// of submitting the name.
    composing: bool,
    /// The sent attempt the daemon has not answered yet. The prompt stays open
    /// and refuses further submissions until the answer arrives.
    pending: Option<RenameAttempt>,
}

struct Desktop {
    instance: Option<crate::desktop_lifecycle::PrimaryInstance>,
    backend: Box<dyn DesktopBackend>,
    state: GuiState,
    language: Lang,
    light: bool,
    applied_light: Option<bool>,
    icons_available: bool,
    palette_open: bool,
    palette_focus_needed: bool,
    palette_query: String,
    palette_previous_focus: Option<egui::Id>,
    palette_previous_pane: Option<u64>,
    configured_theme: crate::theme::Theme,
    light_theme: crate::theme::Theme,
    sidebar: bool,
    sidebar_overlay: bool,
    sidebar_toggle_id: Option<egui::Id>,
    split: f32,
    sidebar_width: Option<f32>,
    search: String,
    privacy: bool,
    terminal_focus: bool,
    selection: Option<Selection>,
    composition: Option<(GridTarget, String)>,
    ime_suppressed: bool,
    app_drag: Option<(GridTarget, grid::PointerButton)>,
    local_drag: Option<GridTarget>,
    error: Option<String>,
    confirm_quit: bool,
    toolbar_visible: Option<bool>,
    prefix_pending: bool,
    prefix_target: Option<GridTarget>,
    chooser: bool,
    confirm_control: Option<(u64, grid::GridControl, GridTarget)>,
    confirm_focus_needed: bool,
    rename: Option<RenamePrompt>,
    list_keys: bool,
    list_keys_scroll: f32,
    list_keys_scroll_pending: bool,
    /// The last overlay layout overflowed its scroll area, so the list
    /// continues below the fold.
    list_keys_overflow: bool,
    copy_cursor: Option<CopyCursor>,
    initialized_width: bool,
    native_size: Option<Vec2>,
    initial_resize_pending: bool,
    history: HashMap<u64, u32>,
    focus_after_pane: Option<u64>,
    focus_after_tab: Option<u64>,
}

/// Resolve the tab that contains `pane_id`. The pane's layout rect is
/// authoritative; the active tab is the documented fallback, because the
/// daemon publishes the active pane inside the active tab.
fn tab_for_pane(frame: &GridFrame, pane_id: u64) -> Option<&grid::TabMeta> {
    frame
        .layouts
        .iter()
        .find(|rect| rect.pane_id == pane_id)
        .and_then(|rect| frame.tabs.iter().find(|tab| tab.tab_id == rect.tab_id))
        .or_else(|| {
            (frame.active_pane == Some(pane_id))
                .then(|| {
                    frame
                        .tabs
                        .iter()
                        .find(|tab| Some(tab.tab_id) == frame.active_tab)
                })
                .flatten()
        })
}

fn label(lang: Lang, en: &'static str, zh: &'static str) -> &'static str {
    if lang == Lang::ZhTw { zh } else { en }
}

fn agent_status(state: grid::PaneState) -> crate::api::Status {
    match state {
        grid::PaneState::Idle => crate::api::Status::Idle,
        grid::PaneState::Working => crate::api::Status::Working,
        grid::PaneState::Blocked => crate::api::Status::Blocked,
        grid::PaneState::Done => crate::api::Status::Done,
        grid::PaneState::Unknown => crate::api::Status::Unknown,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarMode {
    Hidden,
    Rail,
    Expanded,
    Overlay,
}

fn sidebar_mode(width: f32, expanded: bool, overlay: bool) -> SidebarMode {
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

fn app_mouse_enabled(mode: grid::MouseProtocol, shift: bool) -> bool {
    mode != grid::MouseProtocol::None && !shift
}

fn modifiers(value: egui::Modifiers) -> KeyModifiers {
    KeyModifiers {
        shift: value.shift,
        alt: value.alt,
        control: value.ctrl,
    }
}

fn composition_target_valid(frame: &GridFrame, target: &GridTarget) -> bool {
    frame.daemon_epoch == target.daemon_epoch
        && frame.active_pane == Some(target.pane_id)
        && frame.panes.iter().any(|pane| {
            pane.pane_id == target.pane_id
                && pane.grid_epoch == target.grid_epoch
                && pane.cursor.visible
        })
        && frame.layouts.iter().any(|rect| {
            rect.pane_id == target.pane_id
                && Some(rect.tab_id) == frame.active_tab
                && rect.cols > 0
                && rect.rows > 0
        })
}

impl Desktop {
    fn send(&mut self, action: GuiAction) {
        if let Err(err) = self.backend.send(action) {
            self.error = Some(err);
        }
    }
    fn cancel_composition(&mut self) {
        if let Some((target, _)) = self.composition.take() {
            let same_target = self.state.frame.as_ref().is_some_and(|frame| {
                frame.daemon_epoch == target.daemon_epoch
                    && frame.panes.iter().any(|pane| {
                        pane.pane_id == target.pane_id && pane.grid_epoch == target.grid_epoch
                    })
            });
            if same_target && self.state.connection == ConnectionState::Connected {
                self.send(GuiAction::Composition {
                    target,
                    active: false,
                });
            }
            self.ime_suppressed = true;
            self.error = Some(
                label(
                    self.language,
                    "Composition cancelled because its pane or cursor is no longer available",
                    "輸入已取消，因為原窗格或游標已不可用",
                )
                .into(),
            );
        }
    }
    fn target(frame: &GridFrame, pane: &grid::PaneGrid) -> GridTarget {
        GridTarget {
            daemon_epoch: frame.daemon_epoch.clone(),
            pane_id: pane.pane_id,
            grid_epoch: pane.grid_epoch,
        }
    }
    fn tokens(&self) -> crate::desktop_style::DesktopTokens {
        let theme = if self.light {
            &self.light_theme
        } else {
            &self.configured_theme
        };
        crate::desktop_style::DesktopTokens::resolve(theme, self.light)
    }

    fn colors(&self) -> (Color32, Color32, Color32, Color32) {
        let tokens = self.tokens();
        (tokens.bg0, tokens.bg1, tokens.text, tokens.accent)
    }

    fn close_palette(&mut self, ctx: &egui::Context) {
        self.palette_open = false;
        let previous = self.palette_previous_focus.take();
        if self.palette_previous_pane.take().is_some() {
            if let Some(id) = self
                .state
                .frame
                .as_ref()
                .and_then(|frame| frame.active_pane)
            {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("terminal", id))));
            }
        } else if let Some(id) = previous {
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        if self.applied_light != Some(self.light) {
            let tokens = self.tokens();
            crate::desktop_style::apply_style(ctx, &tokens);
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if self.light {
                egui::SystemTheme::Light
            } else {
                egui::SystemTheme::Dark
            }));
            self.applied_light = Some(self.light);
        }
    }

    fn icon_button(
        &self,
        ui: &mut egui::Ui,
        glyph: char,
        fallback: &str,
        name: &str,
    ) -> egui::Response {
        let text = if self.icons_available {
            egui::RichText::new(glyph.to_string()).font(FontId::new(
                15.0,
                egui::FontFamily::Name(crate::desktop_style::FONT_ICONS.into()),
            ))
        } else {
            egui::RichText::new(fallback)
        };
        let response = ui.add(egui::Button::new(text));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
        response.on_hover_text(name)
    }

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

    fn recent_list(&mut self, ui: &mut egui::Ui) {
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

    fn resume_buttons(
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

    fn toolbar_shown(&self) -> bool {
        self.toolbar_visible
            .or_else(|| self.state.controls.as_ref().map(|c| c.toolbar_visible))
            .unwrap_or(true)
    }

    /// Any GUI-local surface that owns keyboard input. While one is open the
    /// terminal receives nothing, so prefix sequences and IME cannot leak
    /// through a prompt or overlay.
    fn capture(&self) -> bool {
        self.sidebar_overlay
            || self.chooser
            || self.palette_open
            || self.confirm_control.is_some()
            || self.confirm_quit
            || self.rename.is_some()
            || self.list_keys
    }

    fn follow_active_terminal(&mut self, ctx: &egui::Context, previous: Option<(String, u64)>) {
        let Some((epoch, old_pane)) = previous else {
            return;
        };
        let Some(frame) = &self.state.frame else {
            return;
        };
        let Some(new_pane) = frame.active_pane else {
            return;
        };
        if frame.daemon_epoch == epoch
            && new_pane != old_pane
            && self.terminal_focus
            && self.composition.is_none()
            && !self.capture()
            && ctx.memory(|m| m.has_focus(egui::Id::new(("terminal", old_pane))))
        {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(("terminal", new_pane))));
        }
    }

    fn set_toolbar_visible(&mut self, visible: bool) {
        if self.toolbar_shown() != visible {
            self.toolbar_visible = Some(visible);
            self.initial_resize_pending = true;
        }
    }

    fn activate_control(&mut self, ctx: &egui::Context, control: &grid::GridControl) {
        self.execute_control(ctx, control, None);
    }

    fn accept_control(&mut self, ctx: &egui::Context) {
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

    /// Resolve the prompt's stable target from the latest frame and prefill the
    /// current name. A prompt is never opened for a target that is not visible.
    fn open_rename(&mut self, frame: &GridFrame, pane_id: u64, target: grid::RenameTarget) {
        let resolved = match target {
            grid::RenameTarget::Window => {
                tab_for_pane(frame, pane_id).map(|tab| (tab.tab_id, tab.title.clone()))
            }
            grid::RenameTarget::Session => tab_for_pane(frame, pane_id)
                .and_then(|tab| {
                    frame
                        .workspaces
                        .iter()
                        .find(|workspace| workspace.workspace_id == tab.workspace_id)
                })
                .map(|workspace| (workspace.workspace_id, workspace.name.clone())),
        };
        let Some((id, name)) = resolved else {
            self.error = Some(
                label(
                    self.language,
                    "Rename unavailable: the target pane has no visible tab or workspace",
                    "無法重新命名：目標窗格沒有可見的分頁或工作區",
                )
                .into(),
            );
            return;
        };
        self.chooser = false;
        self.confirm_control = None;
        self.list_keys = false;
        self.rename = Some(RenamePrompt {
            target,
            id,
            // Privacy mode masks tab and workspace names everywhere else, so the
            // prompt must not reveal the current name in an editable field either.
            text: if self.privacy { String::new() } else { name },
            focus_needed: true,
            error: None,
            composing: false,
            pending: None,
        });
        self.prefix_pending = false;
        self.prefix_target = None;
    }

    fn close_rename(&mut self, ctx: &egui::Context) {
        self.rename = None;
        if let Some(pane_id) = self
            .state
            .frame
            .as_ref()
            .and_then(|frame| frame.active_pane)
        {
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("terminal", pane_id))));
            self.terminal_focus = true;
        }
    }

    /// GUI-side check before sending; the daemon validates again and is
    /// authoritative. Composition blocks submission so a candidate Enter never
    /// commits a half-composed name. A sent name stays pending until the
    /// daemon answers, so a rejection is shown in this prompt.
    fn submit_rename(&mut self) {
        let Some(prompt) = self.rename.as_ref() else {
            return;
        };
        if prompt.pending.is_some() {
            return;
        }
        let attempt = RenameAttempt {
            target: prompt.target,
            id: prompt.id,
            name: prompt.text.clone(),
        };
        let checked = if prompt.composing {
            Err(label(
                self.language,
                "Finish composition before renaming",
                "請先完成輸入再重新命名",
            )
            .to_owned())
        } else {
            self.rename_precheck(&attempt)
        };
        if let Err(message) = checked {
            if let Some(prompt) = self.rename.as_mut() {
                prompt.error = Some(message);
            }
            return;
        }
        let action = match attempt.target {
            grid::RenameTarget::Window => GuiAction::RenameTab {
                tab_id: attempt.id,
                name: attempt.name.clone(),
            },
            grid::RenameTarget::Session => GuiAction::RenameWorkspace {
                workspace_id: attempt.id,
                name: attempt.name.clone(),
            },
        };
        let sent = self.backend.send(action);
        let Some(prompt) = self.rename.as_mut() else {
            return;
        };
        match sent {
            Ok(()) => {
                prompt.pending = Some(attempt);
                prompt.error = None;
                // Drop any earlier answer so only this attempt's reply can settle it.
                self.state.rename_outcome = None;
            }
            Err(error) => prompt.error = Some(error),
        }
    }

    /// Local rules that mirror the daemon's, so an obvious mistake costs no
    /// round trip. Returns the localized message for the first rule broken.
    fn rename_precheck(&self, attempt: &RenameAttempt) -> Result<(), String> {
        if let Err(error) = grid::validate_display_name(&attempt.name) {
            return Err(rename_error(error, self.language));
        }
        let reserved_prefix = match attempt.target {
            grid::RenameTarget::Window => 't',
            grid::RenameTarget::Session => 'w',
        };
        if crate::workspace::reserved_name(&attempt.name, reserved_prefix) {
            return Err(label(
                self.language,
                "ID-shaped names (such as t1 or w1) and the name: prefix are reserved",
                "形如 ID 的名稱（如 t1、w1）與 name: 前綴為保留字，不可使用",
            )
            .to_owned());
        }
        if self.rename_target_stale() {
            return Err(label(
                self.language,
                "Rename cancelled because its tab or workspace changed",
                "分頁或工作區已變更，重新命名已取消",
            )
            .to_owned());
        }
        Ok(())
    }

    /// Apply the daemon's answer to the in-flight rename. Only an answer for
    /// the exact attempt settles the prompt; anything else is ignored.
    fn settle_rename(&mut self, ctx: &egui::Context) {
        let Some(attempt) = self
            .rename
            .as_ref()
            .and_then(|prompt| prompt.pending.clone())
        else {
            return;
        };
        let reply = self
            .state
            .rename_outcome
            .as_ref()
            .filter(|outcome| outcome.attempt == attempt)
            .map(|outcome| outcome.reply.clone());
        let message = match reply {
            Some(RenameReply::Applied) => {
                self.close_rename(ctx);
                return;
            }
            Some(RenameReply::Rejected(error)) => rename_rejection(error, self.language),
            Some(RenameReply::Uncertain) => label(
                self.language,
                "Delivery uncertain; check the name before renaming again",
                "傳送結果不確定，請確認名稱後再重新命名",
            )
            .to_owned(),
            None if self.state.connection == ConnectionState::Connected => return,
            None => label(
                self.language,
                "Rename not confirmed: the desktop connection changed",
                "未確認重新命名：桌面連線已變更",
            )
            .to_owned(),
        };
        if let Some(prompt) = self.rename.as_mut() {
            prompt.pending = None;
            prompt.error = Some(message);
            prompt.focus_needed = true;
        }
    }

    /// Populate the overlay from the last published controls; the bindings are
    /// already the effective ones, so no daemon round trip is needed.
    fn open_list_keys(&mut self) {
        if self.state.controls.is_none() {
            self.error = Some(
                label(
                    self.language,
                    "Key list unavailable: no published bindings",
                    "無法列出快捷鍵：尚未發佈任何綁定",
                )
                .into(),
            );
            return;
        }
        self.rename = None;
        self.chooser = false;
        self.confirm_control = None;
        self.list_keys = true;
        self.list_keys_scroll = 0.0;
        self.list_keys_scroll_pending = true;
        self.list_keys_overflow = false;
        self.prefix_pending = false;
        self.prefix_target = None;
    }

    fn close_list_keys(&mut self, ctx: &egui::Context) {
        self.list_keys = false;
        if let Some(pane_id) = self
            .state
            .frame
            .as_ref()
            .and_then(|frame| frame.active_pane)
        {
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("terminal", pane_id))));
            self.terminal_focus = true;
        }
    }

    /// The prompt captured a stable tab/workspace ID when it opened. If that ID
    /// disappears from the frame, the prompt must not be submitted against a
    /// recycled target.
    fn rename_target_stale(&self) -> bool {
        let Some(prompt) = &self.rename else {
            return false;
        };
        let Some(frame) = &self.state.frame else {
            return true;
        };
        match prompt.target {
            grid::RenameTarget::Window => !frame.tabs.iter().any(|tab| tab.tab_id == prompt.id),
            grid::RenameTarget::Session => !frame
                .workspaces
                .iter()
                .any(|workspace| workspace.workspace_id == prompt.id),
        }
    }

    fn dismiss_stale_rename(&mut self) {
        if !self.rename_target_stale() {
            return;
        }
        self.rename = None;
        self.error = Some(
            label(
                self.language,
                "Rename cancelled because its tab or workspace changed",
                "分頁或工作區已變更，重新命名已取消",
            )
            .into(),
        );
    }

    /// The rename prompt is a modal: it owns the keyboard, so the terminal
    /// receives nothing while it is open.
    fn rename_modal(&mut self, ctx: &egui::Context) {
        self.settle_rename(ctx);
        let lang = self.language;
        let Some(prompt) = self.rename.as_mut() else {
            return;
        };
        let title = match prompt.target {
            grid::RenameTarget::Window => label(lang, "Rename tab", "重新命名分頁"),
            grid::RenameTarget::Session => label(lang, "Rename workspace", "重新命名工作區"),
        };
        let name_label = label(lang, "Name", "名稱");
        let error = prompt.error.clone();
        let pending = prompt.pending.is_some();
        let mut clicked_submit = false;
        let mut cancel = false;
        let mut focused = false;
        let mut text = std::mem::take(&mut prompt.text);
        let before = text.clone();
        let focus_needed = std::mem::replace(&mut prompt.focus_needed, false);
        let (tokens, privacy) = (self.tokens(), self.privacy);
        let response = egui::Modal::new(egui::Id::new("crewdesk-rename")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(egui::RichText::new(title).font(FontId::monospace(13.0)));
            let field = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .id(egui::Id::new("crewdesk-rename-name"))
                    .hint_text(name_label)
                    .font(FontId::monospace(12.5))
                    // No char_limit: the limit is in bytes and is enforced after
                    // each edit by `truncate_to_bytes`.
                    .interactive(!pending)
                    // Enter submits explicitly below so IME candidate selection
                    // never commits a half-composed name.
                    .return_key(None),
            );
            field.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, name_label)
            });
            if focus_needed {
                field.request_focus();
            }
            if let Some(error) = &error {
                ui.label(
                    egui::RichText::new(error)
                        .font(FontId::monospace(11.5))
                        .color(tokens.accent),
                );
            } else if pending {
                ui.label(
                    egui::RichText::new(label(
                        lang,
                        "Waiting for CrewDesk to confirm",
                        "等待 CrewDesk 確認",
                    ))
                    .font(FontId::monospace(11.0))
                    .color(tokens.text2),
                );
            } else if privacy {
                ui.label(
                    egui::RichText::new(label(
                        lang,
                        "Display names only; never a command",
                        "僅為顯示名稱，不會成為命令",
                    ))
                    .font(FontId::monospace(11.0))
                    .color(tokens.text2),
                );
            }
            ui.horizontal(|ui| {
                cancel = ui.button(label(lang, "Cancel", "取消")).clicked();
                clicked_submit = ui
                    .add_enabled(
                        !pending,
                        egui::Button::new(label(lang, "Rename", "重新命名")),
                    )
                    .clicked();
            });
            focused = field.has_focus();
        });
        let Some(prompt) = self.rename.as_mut() else {
            return;
        };
        prompt.text = text;
        let was_composing = prompt.composing;
        let (composing, escaped, ime_active, entered) = ctx.input(|input| {
            let mut composing = was_composing;
            let mut ime_active = false;
            let mut entered = false;
            for event in &input.events {
                match event {
                    egui::Event::Ime(egui::ImeEvent::Enabled) => {
                        composing = false;
                        ime_active = true;
                    }
                    egui::Event::Ime(egui::ImeEvent::Preedit(text)) => {
                        composing = !text.is_empty();
                        ime_active = true;
                    }
                    egui::Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled) => {
                        composing = false;
                        ime_active = true;
                    }
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        modifiers,
                        ..
                    } if !modifiers.any() => entered = true,
                    _ => {}
                }
            }
            (
                composing,
                input.key_pressed(egui::Key::Escape),
                ime_active,
                entered,
            )
        });
        prompt.composing = composing;
        if escaped || cancel || response.should_close() {
            self.close_rename(ctx);
            return;
        }
        // An IME candidate Enter must not rename; only a quiet Enter submits.
        let submit = clicked_submit || (entered && !ime_active && !composing);
        if prompt.text != before {
            // Editing clears a stale message. The limit is applied only to edits,
            // so an over-long existing name is still reported on submit. A
            // composition in progress is left alone; its preedit is still changing.
            prompt.error = None;
            if !composing && truncate_to_bytes(&mut prompt.text, grid::MAX_DISPLAY_NAME_BYTES) {
                prompt.error = Some(rename_error(grid::GridError::LimitExceeded, lang));
            }
        }
        if submit {
            self.submit_rename();
        }
        // Composition can continue only inside the focused field. If focus left
        // it, no IME event may ever end it, so it must stop blocking submission.
        // This runs after the submit above, which still saw the composition.
        if !focused && let Some(prompt) = self.rename.as_mut() {
            prompt.composing = false;
        }
    }

    /// Overlay listing the prefix and every published binding. Unavailable
    /// operations are dimmed and carry the daemon's reason.
    fn list_keys_overlay(&mut self, ctx: &egui::Context) {
        let lang = self.language;
        let Some(controls) = self.state.controls.clone() else {
            self.list_keys = false;
            return;
        };
        let tokens = self.tokens();
        let mut close = false;
        let prefix = controls.prefix.clone();
        let rows: Vec<_> = controls
            .bindings
            .iter()
            .map(|binding| binding_row(binding, lang))
            .collect();
        let mut scroll = self.list_keys_scroll;
        let restore = self.list_keys_scroll_pending;
        let response = egui::Modal::new(egui::Id::new("crewdesk-keys")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(
                egui::RichText::new(format!("{} {prefix}", label(lang, "Prefix", "前綴鍵")))
                    .font(FontId::monospace(13.0))
                    .color(tokens.text),
            );
            ui.separator();
            let mut area = egui::ScrollArea::vertical()
                .id_salt("crewdesk-keys-scroll")
                .max_height((ctx.content_rect().height() - 200.0).clamp(96.0, 420.0));
            if restore {
                // Only seed the offset when the overlay opens; afterwards the
                // scroll area owns it so wheel and drag input keep working.
                area = area.vertical_scroll_offset(scroll);
            }
            let area = area.show(ui, |ui| {
                if rows.is_empty() {
                    ui.label(
                        egui::RichText::new(label(lang, "No bindings", "沒有綁定"))
                            .font(FontId::monospace(12.0))
                            .color(tokens.muted),
                    );
                }
                for (key, title, reason) in &rows {
                    let title = format!("[{key}] {title}");
                    match reason {
                        Some(reason) => {
                            ui.label(
                                egui::RichText::new(format!("{title} — {reason}"))
                                    .font(FontId::monospace(12.0))
                                    .color(tokens.muted)
                                    .weak(),
                            )
                            .on_hover_text(format!("{prefix} {key} · {reason}"));
                        }
                        None => {
                            ui.label(
                                egui::RichText::new(title)
                                    .font(FontId::monospace(12.0))
                                    .color(tokens.text),
                            )
                            .on_hover_text(format!("{prefix} {key}"));
                        }
                    }
                }
            });
            scroll = area.state.offset.y;
            // Tell the user the list continues below instead of leaving a
            // truncated, apparently complete key list.
            self.list_keys_overflow = area.content_size.y > area.inner_rect.height() + 0.5;
            if self.list_keys_overflow {
                ui.label(
                    egui::RichText::new(label(
                        lang,
                        "Scroll for more bindings",
                        "捲動以查看更多快捷鍵",
                    ))
                    .font(FontId::monospace(11.0))
                    .color(tokens.muted),
                );
            }
            if ui.button(label(lang, "Close", "關閉")).clicked() {
                close = true;
            }
        });
        self.list_keys_scroll = scroll;
        self.list_keys_scroll_pending = false;
        if close || response.should_close() {
            self.close_list_keys(ctx);
        }
    }

    fn copy_selected(&mut self, ctx: &egui::Context, frame: &GridFrame) -> bool {
        let text = self.selection.as_ref().and_then(|selection| {
            frame
                .panes
                .iter()
                .find(|p| {
                    p.pane_id == selection.target.pane_id
                        && p.grid_epoch == selection.target.grid_epoch
                        && p.revision == selection.revision
                        && p.history.epoch == selection.history_epoch
                        && *self.history.get(&p.pane_id).unwrap_or(&0) == selection.history_offset
                })
                .and_then(|pane| grid::selection_text(pane, selection.start, selection.end).ok())
        });
        if let Some(text) = text {
            ctx.copy_text(text.clone());
            if self.state.controls.is_some() {
                self.send(GuiAction::SetCopyBuffer { text });
            }
            true
        } else {
            false
        }
    }

    fn copy_key(&mut self, ctx: &egui::Context, frame: &GridFrame, key: egui::Key) {
        let Some((target, mut cursor, mut anchor)) = self.copy_cursor.clone() else {
            return;
        };
        let Some(pane) = frame
            .panes
            .iter()
            .find(|p| p.pane_id == target.pane_id && p.grid_epoch == target.grid_epoch)
        else {
            self.copy_cursor = None;
            return;
        };
        match key {
            egui::Key::Escape => {
                self.copy_cursor = None;
                self.selection = None;
                return;
            }
            egui::Key::Space => anchor = Some(anchor.unwrap_or(cursor)),
            egui::Key::ArrowLeft => cursor.1 = cursor.1.saturating_sub(1),
            egui::Key::ArrowRight => {
                cursor.1 = cursor.1.saturating_add(1).min(pane.cols.saturating_sub(1))
            }
            egui::Key::ArrowUp => cursor.0 = cursor.0.saturating_sub(1),
            egui::Key::ArrowDown => {
                cursor.0 = cursor.0.saturating_add(1).min(pane.rows.saturating_sub(1))
            }
            egui::Key::Home => cursor.1 = 0,
            egui::Key::End => cursor.1 = pane.cols.saturating_sub(1),
            egui::Key::PageUp | egui::Key::PageDown if !pane.modes.alternate_screen => {
                let old = *self.history.get(&target.pane_id).unwrap_or(&0);
                let offset = if key == egui::Key::PageUp {
                    old.saturating_add(u32::from(pane.rows))
                        .min(pane.history.available_rows)
                } else {
                    old.saturating_sub(u32::from(pane.rows))
                };
                if old != offset {
                    self.history.insert(target.pane_id, offset);
                    self.selection = None;
                    anchor = None;
                    self.send(GuiAction::History {
                        target: target.clone(),
                        offset,
                    });
                }
            }
            egui::Key::Enter => {
                if self.copy_selected(ctx, frame) {
                    self.copy_cursor = None;
                } else {
                    self.error = Some(
                        label(
                            self.language,
                            "Press Space to start a selection",
                            "按空白鍵開始選取",
                        )
                        .into(),
                    );
                }
                return;
            }
            _ => {}
        }
        if let Some(start) = anchor {
            self.selection = Some(Selection {
                target: target.clone(),
                revision: pane.revision,
                history_epoch: pane.history.epoch,
                history_offset: *self.history.get(&target.pane_id).unwrap_or(&0),
                start,
                end: cursor,
            });
        }
        self.copy_cursor = Some((target, cursor, anchor));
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

    fn terminal(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(frame) = self.state.frame.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(label(
                    self.language,
                    "Terminal unavailable — waiting for a compatible private daemon",
                    "終端機無法使用，正在等待相容的私人服務",
                ));
            });
            return;
        };
        let (canvas, _, text, accent) = self.colors();
        let surface = ui.available_rect_before_wrap();
        ui.painter().rect_filled(surface, 0.0, canvas);
        let ppp = ctx.pixels_per_point().max(0.01);
        let inner = surface.shrink(8.0);
        let area = Rect::from_min_max(
            Pos2::new(
                (inner.left() * ppp).ceil() / ppp,
                (inner.top() * ppp).ceil() / ppp,
            ),
            Pos2::new(
                (inner.right() * ppp).floor() / ppp,
                (inner.bottom() * ppp).floor() / ppp,
            ),
        );
        let font = FontId::monospace(15.0);
        let cell_w = snap_cell_size(ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'M')), ppp);
        let cell_h = snap_cell_size(22.0, ppp);
        let (native_size, foreground) = ctx.input(|i| {
            (
                i.viewport().inner_rect.map(|r| r.size()),
                i.viewport().focused.unwrap_or(false) && !i.viewport().minimized.unwrap_or(false),
            )
        });
        if foreground
            && self.state.connection == ConnectionState::Connected
            && native_size.is_some()
            && (self.initial_resize_pending
                || native_size
                    .zip(self.native_size)
                    .is_some_and(|(now, old)| now != old))
        {
            let cols = (area.width() / cell_w).floor().clamp(1.0, 512.0) as u16;
            let rows = (area.height() / cell_h).floor().clamp(1.0, 256.0) as u16;
            match self.backend.send(GuiAction::Resize { cols, rows }) {
                Ok(()) => self.initial_resize_pending = false,
                Err(error) => self.error = Some(error),
            }
        }
        let layouts: Vec<_> = frame
            .layouts
            .iter()
            .filter(|p| Some(p.tab_id) == frame.active_tab)
            .collect();
        let compact = layouts.len() > 1 && (area.width() < 646.0 || area.height() < 446.0);
        if compact {
            ui.painter().text(
                area.left_top(),
                egui::Align2::LEFT_TOP,
                format!("[{}]", label(self.language, "Compact view", "精簡檢視")),
                FontId::monospace(11.5),
                text,
            );
        }
        let mut caret = None;
        let mut input_target = None;
        for layout in layouts {
            if compact && Some(layout.pane_id) != frame.active_pane {
                continue;
            }
            let Some(pane) = frame.panes.iter().find(|p| p.pane_id == layout.pane_id) else {
                continue;
            };
            let pane_area = if compact {
                area
            } else {
                Rect::from_min_size(
                    area.min + Vec2::new(layout.col as f32 * cell_w, layout.row as f32 * cell_h),
                    Vec2::new(layout.cols as f32 * cell_w, layout.rows as f32 * cell_h),
                )
                .intersect(area)
            };
            if !pane_area.is_positive() {
                continue;
            }
            let response = ui.interact(
                pane_area,
                egui::Id::new(("terminal", pane.pane_id)),
                Sense::click_and_drag(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Other,
                    true,
                    format!(
                        "{} #{}",
                        label(self.language, "Terminal pane", "終端窗格"),
                        pane.pane_id
                    ),
                )
            });
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter {
                            tab: true,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                        },
                    )
                });
            }
            if response.gained_focus() && self.composition.is_none() {
                self.terminal_focus = true;
                if Some(pane.pane_id) != frame.active_pane {
                    self.send(GuiAction::FocusPane {
                        pane_id: pane.pane_id,
                    });
                }
            }
            let target = Self::target(&frame, pane);
            if Some(pane.pane_id) == frame.active_pane && response.has_focus() {
                input_target = Some(target.clone());
            }
            let shift = ctx.input(|i| i.modifiers.shift);
            let app_mouse = app_mouse_enabled(pane.modes.mouse_protocol, shift);
            let mut local_release = false;
            let scroll = if response.hovered() {
                ctx.input(|i| i.raw_scroll_delta.y)
            } else {
                0.0
            };
            if scroll != 0.0 && !app_mouse && !pane.modes.alternate_screen {
                let old = *self.history.get(&pane.pane_id).unwrap_or(&0);
                let delta = (scroll.abs() / 22.0).ceil().max(1.0) as u32;
                let offset = if scroll > 0.0 {
                    old.saturating_add(delta).min(pane.history.available_rows)
                } else {
                    old.saturating_sub(delta)
                };
                if old != offset {
                    self.selection = None;
                    self.history.insert(pane.pane_id, offset);
                    self.send(GuiAction::History {
                        target: target.clone(),
                        offset,
                    });
                }
            }
            let point_to_cell = |pos: Pos2| -> (u16, u16) {
                let row = ((pos.y - pane_area.top()) / cell_h).floor().max(0.0) as u16;
                let col = ((pos.x - pane_area.left()) / cell_w).floor().max(0.0) as u16;
                (
                    row.min(pane.rows.saturating_sub(1)),
                    col.min(pane.cols.saturating_sub(1)),
                )
            };
            if self.state.connection == ConnectionState::Connected
                && !self.capture()
                && self.composition.is_none()
            {
                for event in ctx.input(|i| i.events.clone()) {
                    match event {
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: mods,
                        } => {
                            let button = match button {
                                egui::PointerButton::Primary => Some(grid::PointerButton::Left),
                                egui::PointerButton::Secondary => Some(grid::PointerButton::Right),
                                egui::PointerButton::Middle => Some(grid::PointerButton::Middle),
                                _ => None,
                            };
                            if let Some(button) = button {
                                let captured = self
                                    .app_drag
                                    .as_ref()
                                    .is_some_and(|(t, b)| *t == target && *b == button);
                                if button == grid::PointerButton::Left
                                    && pressed
                                    && pane_area.contains(pos)
                                    && !app_mouse_enabled(pane.modes.mouse_protocol, mods.shift)
                                {
                                    self.local_drag = Some(target.clone());
                                }
                                if button == grid::PointerButton::Left
                                    && !pressed
                                    && self.local_drag.as_ref() == Some(&target)
                                {
                                    local_release = true;
                                }
                                if pressed
                                    && pane_area.contains(pos)
                                    && self.local_drag.is_none()
                                    && app_mouse_enabled(pane.modes.mouse_protocol, mods.shift)
                                {
                                    response.request_focus();
                                    self.terminal_focus = true;
                                    if Some(pane.pane_id) != frame.active_pane {
                                        self.send(GuiAction::FocusPane {
                                            pane_id: pane.pane_id,
                                        });
                                    }
                                    self.selection = None;
                                    self.app_drag = Some((target.clone(), button));
                                    let (row, col) = point_to_cell(pos);
                                    self.send(GuiAction::Pointer {
                                        target: target.clone(),
                                        row,
                                        col,
                                        button,
                                        kind: grid::PointerKind::Press,
                                        modifiers: modifiers(mods),
                                    });
                                } else if !pressed && captured {
                                    self.app_drag = None;
                                    if pane.modes.mouse_protocol != grid::MouseProtocol::Press {
                                        let (row, col) = point_to_cell(pos);
                                        self.send(GuiAction::Pointer {
                                            target: target.clone(),
                                            row,
                                            col,
                                            button,
                                            kind: grid::PointerKind::Release,
                                            modifiers: modifiers(mods),
                                        });
                                    }
                                }
                            }
                        }
                        egui::Event::PointerMoved(pos) => {
                            if let Some((drag_target, button)) = self.app_drag.clone() {
                                if drag_target == target
                                    && matches!(
                                        pane.modes.mouse_protocol,
                                        grid::MouseProtocol::ButtonMotion
                                            | grid::MouseProtocol::AnyMotion
                                    )
                                {
                                    let (row, col) = point_to_cell(pos);
                                    self.send(GuiAction::Pointer {
                                        target: target.clone(),
                                        row,
                                        col,
                                        button,
                                        kind: grid::PointerKind::Move,
                                        modifiers: modifiers(ctx.input(|i| i.modifiers)),
                                    });
                                }
                            } else if self.local_drag.is_none()
                                && pane_area.contains(pos)
                                && pane.modes.mouse_protocol == grid::MouseProtocol::AnyMotion
                                && !ctx.input(|i| i.modifiers.shift)
                            {
                                let (row, col) = point_to_cell(pos);
                                self.send(GuiAction::Pointer {
                                    target: target.clone(),
                                    row,
                                    col,
                                    button: grid::PointerButton::None,
                                    kind: grid::PointerKind::Move,
                                    modifiers: modifiers(ctx.input(|i| i.modifiers)),
                                });
                            }
                        }
                        egui::Event::MouseWheel {
                            delta,
                            modifiers: mods,
                            ..
                        } if response.hovered()
                            && delta.y != 0.0
                            && app_mouse_enabled(pane.modes.mouse_protocol, mods.shift) =>
                        {
                            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                                let (row, col) = point_to_cell(pos);
                                let button = if delta.y > 0.0 {
                                    grid::PointerButton::WheelUp
                                } else {
                                    grid::PointerButton::WheelDown
                                };
                                self.send(GuiAction::Pointer {
                                    target: target.clone(),
                                    row,
                                    col,
                                    button,
                                    kind: grid::PointerKind::Press,
                                    modifiers: modifiers(mods),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            if (!app_mouse || self.local_drag.as_ref() == Some(&target))
                && self.app_drag.is_none()
                && self.composition.is_none()
                && !self.capture()
                && (response.clicked() || response.drag_started())
            {
                response.request_focus();
                self.terminal_focus = true;
                if Some(pane.pane_id) != frame.active_pane {
                    self.send(GuiAction::FocusPane {
                        pane_id: pane.pane_id,
                    });
                }
                if response.clicked() {
                    self.selection = None;
                }
                if response.drag_started()
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    let p = point_to_cell(pos);
                    self.selection = Some(Selection {
                        target: target.clone(),
                        revision: pane.revision,
                        history_epoch: pane.history.epoch,
                        history_offset: *self.history.get(&pane.pane_id).unwrap_or(&0),
                        start: p,
                        end: p,
                    });
                }
            }
            if (!app_mouse || self.local_drag.as_ref() == Some(&target))
                && self.app_drag.is_none()
                && self.composition.is_none()
                && !self.capture()
                && response.dragged()
                && let (Some(pos), Some(selection)) =
                    (response.interact_pointer_pos(), self.selection.as_mut())
                && selection.target == target
            {
                selection.end = point_to_cell(pos);
            }
            if local_release {
                self.local_drag = None;
            }
            let painter = ui.painter().with_clip_rect(pane_area);
            for row in &pane.row_data {
                for (col, cell) in row.cells.iter().enumerate() {
                    let rect = Rect::from_min_size(
                        pane_area.min + Vec2::new(col as f32 * cell_w, row.row as f32 * cell_h),
                        Vec2::new(cell_w, cell_h),
                    );
                    if !rect.intersects(pane_area) {
                        continue;
                    }
                    let mut bg = if cell.attrs.inverse {
                        grid_color(cell.fg, text)
                    } else {
                        grid_color(cell.bg, canvas)
                    };
                    if self.selection.as_ref().is_some_and(|s| {
                        s.target == target
                            && s.revision == pane.revision
                            && (row.row, col as u16) >= s.start.min(s.end)
                            && (row.row, col as u16) <= s.start.max(s.end)
                    }) {
                        bg = accent;
                    }
                    painter.rect_filled(rect, 0.0, bg);
                }
            }
            // Paint glyphs after all backgrounds so a wide glyph is not covered by its continuation.
            for row in &pane.row_data {
                for (col, cell) in row.cells.iter().enumerate() {
                    let rect = Rect::from_min_size(
                        pane_area.min + Vec2::new(col as f32 * cell_w, row.row as f32 * cell_h),
                        Vec2::new(cell_w, cell_h),
                    );
                    if !rect.intersects(pane_area) {
                        continue;
                    }
                    let mut fg = grid_color(cell.fg, text);
                    let mut bg = grid_color(cell.bg, canvas);
                    if cell.attrs.inverse {
                        std::mem::swap(&mut fg, &mut bg);
                    }
                    if cell.attrs.dim {
                        fg = Color32::from_rgb(
                            ((fg.r() as u16 + bg.r() as u16) / 2) as u8,
                            ((fg.g() as u16 + bg.g() as u16) / 2) as u8,
                            ((fg.b() as u16 + bg.b() as u16) / 2) as u8,
                        );
                    }
                    if self.selection.as_ref().is_some_and(|s| {
                        s.target == target
                            && s.revision == pane.revision
                            && (row.row, col as u16) >= s.start.min(s.end)
                            && (row.row, col as u16) <= s.start.max(s.end)
                    }) {
                        fg = accent_text(accent);
                    }
                    if cell.width > 0 && !cell.text.is_empty() {
                        let mut chars = cell.text.chars();
                        let procedural = cell.width == 1
                            && chars.next().is_some_and(|ch| {
                                chars.next().is_none()
                                    && crate::desktop_glyphs::paint_terminal_glyph(
                                        &painter, rect, ch, fg,
                                    )
                            });
                        if procedural {
                            if cell.attrs.underline {
                                painter.hline(
                                    rect.x_range(),
                                    rect.bottom() - 1.0 / ppp,
                                    Stroke::new(1.0 / ppp, fg),
                                );
                            }
                            continue;
                        }
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            &cell.text,
                            0.0,
                            egui::TextFormat {
                                font_id: font.clone(),
                                color: fg,
                                italics: cell.attrs.italic,
                                underline: if cell.attrs.underline {
                                    Stroke::new(1.0, fg)
                                } else {
                                    Stroke::NONE
                                },
                                ..Default::default()
                            },
                        );
                        let galley = ui.fonts_mut(|f| f.layout_job(job));
                        painter.galley(rect.min, galley.clone(), fg);
                        if cell.attrs.bold {
                            painter.galley(rect.min + Vec2::new(0.5, 0.0), galley, fg);
                        }
                    }
                }
            }
            if Some(pane.pane_id) != frame.active_pane {
                painter.rect_filled(
                    pane_area,
                    0.0,
                    Color32::from_rgba_unmultiplied(canvas.r(), canvas.g(), canvas.b(), 89),
                );
            }
            let caret_target = self
                .composition
                .as_ref()
                .map(|c| c.0.pane_id)
                .or(frame.active_pane);
            if let Some((copy_target, (row, col), _)) = &self.copy_cursor
                && *copy_target == target
            {
                let pos = pane_area.min + Vec2::new(*col as f32 * cell_w, *row as f32 * cell_h);
                painter.rect_stroke(
                    Rect::from_min_size(pos, Vec2::new(cell_w, cell_h)),
                    0.0,
                    Stroke::new(2.0, accent),
                    egui::StrokeKind::Inside,
                );
            }
            if pane.cursor.visible {
                let col = pane.cursor.col.min(pane.cols.saturating_sub(1));
                let cursor_row = pane.row_data.iter().find(|row| row.row == pane.cursor.row);
                let lead_col = cursor_row.map_or(col, |row| cursor_lead(row, col));
                let cursor_cell = cursor_row.and_then(|row| row.cells.get(lead_col as usize));
                let width = if cursor_cell.is_some_and(|cell| cell.width == 2) {
                    2.0
                } else {
                    1.0
                };
                let pos = pane_area.min
                    + Vec2::new(lead_col as f32 * cell_w, pane.cursor.row as f32 * cell_h);
                let rect = Rect::from_min_size(pos, Vec2::new(cell_w * width, cell_h));
                let focused = response.has_focus() && Some(pane.pane_id) == frame.active_pane;
                if self
                    .composition
                    .as_ref()
                    .is_some_and(|(target, _)| target.pane_id == pane.pane_id)
                {
                    painter.vline(
                        rect.left(),
                        rect.y_range(),
                        Stroke::new((2.0 * ppp).round() / ppp, accent),
                    );
                } else if focused {
                    painter.rect_filled(rect, 0.0, accent);
                    if let Some(cell) = cursor_cell {
                        let ink = accent_text(accent);
                        if cell.width == 1
                            && cell.text.chars().count() == 1
                            && crate::desktop_glyphs::paint_terminal_glyph(
                                &painter,
                                rect,
                                cell.text.chars().next().unwrap(),
                                ink,
                            )
                        {
                            if cell.attrs.underline {
                                painter.hline(
                                    rect.x_range(),
                                    rect.bottom() - 1.0 / ppp,
                                    Stroke::new(1.0 / ppp, ink),
                                );
                            }
                        } else if !cell.text.is_empty() {
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                &cell.text,
                                0.0,
                                egui::TextFormat {
                                    font_id: font.clone(),
                                    color: ink,
                                    italics: cell.attrs.italic,
                                    underline: if cell.attrs.underline {
                                        Stroke::new(1.0 / ppp, ink)
                                    } else {
                                        Stroke::NONE
                                    },
                                    ..Default::default()
                                },
                            );
                            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                            painter.galley(rect.min, galley.clone(), ink);
                            if cell.attrs.bold {
                                painter.galley(rect.min + Vec2::new(0.5, 0.0), galley, ink);
                            }
                        }
                    }
                } else {
                    painter.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(1.0 / ppp, accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if Some(pane.pane_id) == caret_target {
                    caret = Some((target.clone(), rect, pane_area));
                }
            }
            if response.has_focus() {
                // Keep the focus outline outside cell pixels; an inside stroke covers
                // the first row's glyph tops and the first column's glyph edges.
                ui.painter().rect_stroke(
                    pane_area.expand(2.0),
                    0.0,
                    Stroke::new(1.0 / ppp, accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
        let focus_target = self
            .composition
            .as_ref()
            .map(|c| c.0.pane_id)
            .or(frame.active_pane);
        let active_has_focus = focus_target
            .is_some_and(|id| ctx.memory(|m| m.has_focus(egui::Id::new(("terminal", id)))));
        if self.composition.is_some()
            && caret
                .as_ref()
                .is_none_or(|(_, rect, area)| !rect.intersects(*area))
        {
            self.cancel_composition();
        }
        if self.terminal_focus
            && active_has_focus
            && !self.capture()
            && self.state.connection == ConnectionState::Connected
            && let Some(target) = input_target
        {
            let visible_caret = caret.filter(|(caret_target, rect, area)| {
                *caret_target == target && rect.intersects(*area)
            });
            if let Some((_, rect, _)) = &visible_caret {
                if !self.ime_suppressed {
                    ctx.output_mut(|o| {
                        o.ime = Some(egui::output::IMEOutput {
                            rect: Rect::from_min_size(rect.min, Vec2::new(1.0, rect.height())),
                            cursor_rect: Rect::from_min_size(
                                rect.min,
                                Vec2::new(1.0, rect.height()),
                            ),
                        })
                    });
                }
                if let Some((composition_target, preedit)) = &self.composition
                    && composition_target == &target
                {
                    ui.painter().text(
                        rect.min,
                        egui::Align2::LEFT_TOP,
                        preedit,
                        font.clone(),
                        text,
                    );
                }
            }
            self.input(ctx, &frame, target, visible_caret.is_some());
        }
    }

    fn input(
        &mut self,
        ctx: &egui::Context,
        frame: &GridFrame,
        target: GridTarget,
        ime_available: bool,
    ) {
        if self
            .prefix_target
            .as_ref()
            .is_some_and(|pending| *pending != target)
        {
            self.prefix_pending = false;
            self.prefix_target = None;
            self.error = Some(
                label(
                    self.language,
                    "Prefix cancelled because the active pane changed",
                    "作用中窗格已變更，前綴鍵已取消",
                )
                .into(),
            );
        }
        let events = ctx.input(|i| i.events.clone());
        let clipboard_shortcut = events
            .iter()
            .any(|e| matches!(e, egui::Event::Copy | egui::Event::Paste(_)));
        let commits: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let egui::Event::Ime(egui::ImeEvent::Commit(text)) = e {
                    Some(text.clone())
                } else {
                    None
                }
            })
            .collect();
        for event in events {
            // A prompt or overlay opened during this frame owns the rest of the
            // keyboard input; nothing else may reach the terminal.
            if self.rename.is_some() || self.list_keys {
                break;
            }
            if self.copy_cursor.is_some() && matches!(event, egui::Event::Ime(_)) {
                continue;
            }
            if self.ime_suppressed && matches!(event, egui::Event::Ime(_)) {
                continue;
            }
            match event {
                egui::Event::Ime(egui::ImeEvent::Enabled) => {}
                egui::Event::Ime(egui::ImeEvent::Preedit(text)) if ime_available => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    if self.composition.is_none() {
                        self.send(GuiAction::Composition {
                            target: target.clone(),
                            active: true,
                        });
                        self.composition = Some((target.clone(), String::new()));
                    }
                    if let Some((_, s)) = &mut self.composition {
                        *s = text;
                    }
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) if ime_available => {
                    let dest = self
                        .composition
                        .take()
                        .map(|c| c.0)
                        .unwrap_or_else(|| target.clone());
                    if !text.is_empty() {
                        self.send(GuiAction::TextCommit {
                            target: dest.clone(),
                            text,
                        });
                    }
                    self.send(GuiAction::Composition {
                        target: dest,
                        active: false,
                    });
                }
                egui::Event::Ime(egui::ImeEvent::Disabled) => {
                    if let Some((dest, _)) = self.composition.take() {
                        self.send(GuiAction::Composition {
                            target: dest,
                            active: false,
                        });
                    }
                }
                egui::Event::Text(text) if self.copy_cursor.is_some() => {
                    let _ = text;
                }
                egui::Event::Text(text) if self.prefix_pending => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    if let Some(controls) = self.state.controls.clone() {
                        let name = if text == " " { "Space" } else { &text };
                        if name == controls.prefix {
                            self.send(GuiAction::TextCommit {
                                target: target.clone(),
                                text,
                            });
                        } else if let Some(control) = controls
                            .bindings
                            .iter()
                            .find(|b| b.key == name)
                            .map(|b| b.control.clone())
                        {
                            self.activate_control(ctx, &control);
                        } else {
                            self.error = Some(format!(
                                "{} {}: {}",
                                controls.prefix,
                                name,
                                label(self.language, "unbound", "未綁定")
                            ));
                        }
                    }
                }
                egui::Event::Text(text)
                    if self.composition.is_none()
                        && !commits.contains(&text)
                        && self.state.controls.as_ref().is_some_and(|c| {
                            c.prefix == text || (c.prefix == "Space" && text == " ")
                        }) =>
                {
                    self.prefix_pending = true;
                    self.prefix_target = Some(target.clone());
                }
                egui::Event::Text(text)
                    if self.composition.is_none()
                        && !text.is_empty()
                        && !commits.contains(&text) =>
                {
                    self.send(GuiAction::TextCommit {
                        target: target.clone(),
                        text,
                    })
                }
                egui::Event::Paste(_) if self.prefix_pending || self.copy_cursor.is_some() => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    self.error = Some(
                        label(
                            self.language,
                            "Paste unavailable in this mode",
                            "此模式無法貼上",
                        )
                        .into(),
                    );
                }
                egui::Event::Paste(text) => self.send(GuiAction::Paste {
                    target: target.clone(),
                    text,
                }),
                egui::Event::Copy if self.prefix_pending => {
                    self.prefix_pending = false;
                    self.prefix_target = None;
                    self.error = Some(
                        label(
                            self.language,
                            "Unbound prefix sequence",
                            "未綁定的前綴鍵組合",
                        )
                        .into(),
                    );
                }
                egui::Event::Copy if self.copy_cursor.is_some() => {
                    if !self.copy_selected(ctx, frame) {
                        self.error = Some(
                            label(
                                self.language,
                                "Press Space to start a selection",
                                "按空白鍵開始選取",
                            )
                            .into(),
                        );
                    }
                }
                egui::Event::Copy => {
                    if !self.copy_selected(ctx, frame) {
                        self.send(GuiAction::Key {
                            target: target.clone(),
                            key: TerminalKey::Character('c'),
                            modifiers: KeyModifiers {
                                control: true,
                                ..Default::default()
                            },
                            repeat: false,
                        });
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if self.composition.is_none() => {
                    if !self.prefix_pending
                        && modifiers.ctrl
                        && modifiers.shift
                        && !modifiers.alt
                        && key == egui::Key::B
                    {
                        if let Some(id) = self.sidebar_toggle_id {
                            ctx.memory_mut(|memory| memory.request_focus(id));
                            self.terminal_focus = false;
                        }
                        continue;
                    }
                    if self
                        .copy_cursor
                        .as_ref()
                        .is_some_and(|(copy_target, _, _)| *copy_target != target)
                    {
                        self.copy_cursor = None;
                        self.selection = None;
                    }
                    if self.copy_cursor.is_some() {
                        self.copy_key(ctx, frame, key);
                        continue;
                    }
                    if let Some(controls) = self.state.controls.clone() {
                        let name = input_key_name(key, modifiers);
                        if self.prefix_pending {
                            if name.is_none() {
                                continue;
                            }
                            let name = name.unwrap();
                            self.prefix_target = None;
                            if name == controls.prefix {
                                self.prefix_pending = false;
                                if let Some(key) = terminal_key(key, modifiers) {
                                    self.send(GuiAction::Key {
                                        target: target.clone(),
                                        key,
                                        modifiers: self::modifiers(modifiers),
                                        repeat,
                                    });
                                }
                            } else if key == egui::Key::Escape {
                                self.prefix_pending = false;
                            } else {
                                self.prefix_pending = false;
                                let binding = controls
                                    .bindings
                                    .iter()
                                    .find(|b| b.key == name)
                                    .map(|b| b.control.clone());
                                let fallback = if self.toolbar_shown()
                                    && !modifiers.shift
                                    && !modifiers.ctrl
                                    && !modifiers.alt
                                    && !modifiers.mac_cmd
                                {
                                    function_number(key)
                                        .and_then(|n| controls.buttons.get(n - 1))
                                        .cloned()
                                } else {
                                    None
                                };
                                if let Some(control) = binding.or(fallback) {
                                    self.activate_control(ctx, &control);
                                } else {
                                    self.error = Some(format!(
                                        "{} {}: {}",
                                        controls.prefix,
                                        name,
                                        label(self.language, "unbound", "未綁定")
                                    ));
                                }
                            }
                            continue;
                        }
                        if name.as_deref() == Some(controls.prefix.as_str()) {
                            self.prefix_pending = true;
                            self.prefix_target = Some(target.clone());
                            continue;
                        }
                        if key == egui::Key::F1
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && !modifiers.mac_cmd
                        {
                            self.set_toolbar_visible(!self.toolbar_shown());
                            continue;
                        }
                        if self.toolbar_shown()
                            && controls.toolbar_fkeys
                            && !modifiers.shift
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && !modifiers.mac_cmd
                            && let Some(control) =
                                function_number(key).and_then(|n| controls.buttons.get(n - 1))
                        {
                            self.activate_control(ctx, control);
                            continue;
                        }
                    }
                    if self.state.controls.is_none()
                        && key == egui::Key::F1
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && !modifiers.mac_cmd
                    {
                        self.set_toolbar_visible(!self.toolbar_shown());
                        continue;
                    }
                    if clipboard_shortcut
                        && modifiers.command
                        && matches!(key, egui::Key::C | egui::Key::V)
                    {
                        continue;
                    }
                    if let Some(key) = terminal_key(key, modifiers) {
                        self.send(GuiAction::Key {
                            target: target.clone(),
                            key,
                            modifiers: KeyModifiers {
                                shift: modifiers.shift,
                                alt: modifiers.alt,
                                control: modifiers.ctrl,
                            },
                            repeat,
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

fn accent_text(accent: Color32) -> Color32 {
    let linear = |value: u8| {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance =
        0.2126 * linear(accent.r()) + 0.7152 * linear(accent.g()) + 0.0722 * linear(accent.b());
    if luminance <= 0.18 {
        Color32::WHITE
    } else {
        Color32::BLACK
    }
}

fn cursor_lead(row: &grid::GridRow, col: u16) -> u16 {
    if col > 0
        && row
            .cells
            .get(col as usize)
            .is_some_and(|cell| cell.width == 0)
        && row
            .cells
            .get((col - 1) as usize)
            .is_some_and(|cell| cell.width == 2)
    {
        col - 1
    } else {
        col
    }
}

fn snap_cell_size(value: f32, pixels_per_point: f32) -> f32 {
    (value * pixels_per_point).round().max(1.0) / pixels_per_point
}

fn control_title(control: &grid::GridControl, lang: Lang) -> String {
    let name = if lang == Lang::ZhTw {
        &control.label_zh_tw
    } else {
        &control.label
    };
    format!("[{}] {}", control.key, name)
}

/// Localized message for a rejected display name. The daemon re-checks the
/// same contract, so this only avoids a pointless round trip.
fn rename_error(error: grid::GridError, lang: Lang) -> String {
    match error {
        grid::GridError::LimitExceeded => format!(
            "{} {} bytes)",
            label(lang, "Name is too long (max", "名稱過長（上限"),
            grid::MAX_DISPLAY_NAME_BYTES
        ),
        _ => label(
            lang,
            "Names cannot be empty, start or end with a space, or contain control characters",
            "名稱不可為空、不可首尾空白，也不可含控制字元",
        )
        .into(),
    }
}

/// Localized message for a daemon rejection of a rename request. The GUI has
/// already checked the local rules, so an `InvalidRequest` from the daemon is
/// most likely a name that another tab or workspace already uses.
fn rename_rejection(error: grid::GridError, lang: Lang) -> String {
    match error {
        grid::GridError::LimitExceeded => rename_error(error, lang),
        grid::GridError::StaleTarget | grid::GridError::WrongEpoch => label(
            lang,
            "Rename cancelled because its tab or workspace changed",
            "分頁或工作區已變更，重新命名已取消",
        )
        .into(),
        grid::GridError::InvalidRequest => label(
            lang,
            "Name is already in use or was rejected by CrewDesk",
            "名稱已被使用，或遭 CrewDesk 拒絕",
        )
        .into(),
        _ => label(
            lang,
            "Rename rejected by CrewDesk",
            "CrewDesk 拒絕了重新命名",
        )
        .into(),
    }
}

/// Cut `text` down to at most `max_bytes` bytes, on a char boundary. Returns
/// true when anything was removed.
fn truncate_to_bytes(text: &mut String, max_bytes: usize) -> bool {
    if text.len() <= max_bytes {
        return false;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    true
}

/// One row of the key-list overlay: the binding key, its localized label and,
/// for unsupported operations, the reason the daemon reported.
fn binding_row(binding: &grid::GridBinding, lang: Lang) -> (String, String, Option<String>) {
    let name = if lang == Lang::ZhTw {
        &binding.control.label_zh_tw
    } else {
        &binding.control.label
    };
    let reason = match &binding.control.action {
        grid::GridControlAction::Unavailable { reason } => Some(reason.clone()),
        _ => None,
    };
    (binding.key.clone(), name.clone(), reason)
}

fn function_number(key: egui::Key) -> Option<usize> {
    use egui::Key::*;
    Some(match key {
        F1 => 1,
        F2 => 2,
        F3 => 3,
        F4 => 4,
        F5 => 5,
        F6 => 6,
        F7 => 7,
        F8 => 8,
        F9 => 9,
        F10 => 10,
        F11 => 11,
        F12 => 12,
        _ => return None,
    })
}

fn input_key_name(key: egui::Key, mods: egui::Modifiers) -> Option<String> {
    // Printable unmodified characters arrive as Text, including keyboard-layout-dependent punctuation.
    if !mods.ctrl && !mods.alt && key.name().chars().count() == 1 {
        return None;
    }
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers as M};
    let code = match terminal_key(key, mods)? {
        TerminalKey::Character(c) => KeyCode::Char(c),
        TerminalKey::Enter => KeyCode::Enter,
        TerminalKey::Tab => KeyCode::Tab,
        TerminalKey::BackTab => KeyCode::BackTab,
        TerminalKey::Backspace => KeyCode::Backspace,
        TerminalKey::Escape => KeyCode::Esc,
        TerminalKey::Up => KeyCode::Up,
        TerminalKey::Down => KeyCode::Down,
        TerminalKey::Left => KeyCode::Left,
        TerminalKey::Right => KeyCode::Right,
        TerminalKey::Home => KeyCode::Home,
        TerminalKey::End => KeyCode::End,
        TerminalKey::Insert => KeyCode::Insert,
        TerminalKey::Delete => KeyCode::Delete,
        TerminalKey::PageUp => KeyCode::PageUp,
        TerminalKey::PageDown => KeyCode::PageDown,
        TerminalKey::Function(n) => KeyCode::F(n),
    };
    let mut m = M::empty();
    if mods.ctrl {
        m |= M::CONTROL;
    }
    if mods.alt {
        m |= M::ALT;
    }
    if mods.shift {
        m |= M::SHIFT;
    }
    crate::commands::key_name(&KeyEvent::new(code, m))
}

fn terminal_key(key: egui::Key, modifiers: egui::Modifiers) -> Option<TerminalKey> {
    use egui::Key as K;
    Some(match key {
        K::Enter => TerminalKey::Enter,
        K::Tab if modifiers.shift => TerminalKey::BackTab,
        K::Tab => TerminalKey::Tab,
        K::Backspace => TerminalKey::Backspace,
        K::Escape => TerminalKey::Escape,
        K::ArrowUp => TerminalKey::Up,
        K::ArrowDown => TerminalKey::Down,
        K::ArrowLeft => TerminalKey::Left,
        K::ArrowRight => TerminalKey::Right,
        K::Home => TerminalKey::Home,
        K::End => TerminalKey::End,
        K::Insert => TerminalKey::Insert,
        K::Delete => TerminalKey::Delete,
        K::PageUp => TerminalKey::PageUp,
        K::PageDown => TerminalKey::PageDown,
        K::F1 => TerminalKey::Function(1),
        K::F2 => TerminalKey::Function(2),
        K::F3 => TerminalKey::Function(3),
        K::F4 => TerminalKey::Function(4),
        K::F5 => TerminalKey::Function(5),
        K::F6 => TerminalKey::Function(6),
        K::F7 => TerminalKey::Function(7),
        K::F8 => TerminalKey::Function(8),
        K::F9 => TerminalKey::Function(9),
        K::F10 => TerminalKey::Function(10),
        K::F11 => TerminalKey::Function(11),
        K::F12 => TerminalKey::Function(12),
        _ if modifiers.ctrl || modifiers.alt => {
            let name = key.name();
            let mut chars = name.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            TerminalKey::Character(ch.to_ascii_lowercase())
        }
        _ => return None,
    })
}

fn theme_color(color: crossterm::style::Color, default: Color32) -> Color32 {
    use crossterm::style::Color;
    let index = match color {
        Color::Reset => return default,
        Color::Rgb { r, g, b } => return Color32::from_rgb(r, g, b),
        Color::AnsiValue(index) => index,
        Color::Black => 0,
        Color::DarkRed => 1,
        Color::DarkGreen => 2,
        Color::DarkYellow => 3,
        Color::DarkBlue => 4,
        Color::DarkMagenta => 5,
        Color::DarkCyan => 6,
        Color::Grey => 7,
        Color::DarkGrey => 8,
        Color::Red => 9,
        Color::Green => 10,
        Color::Yellow => 11,
        Color::Blue => 12,
        Color::Magenta => 13,
        Color::Cyan => 14,
        Color::White => 15,
    };
    grid_color(GridColor::Indexed(index), default)
}

fn grid_color(color: GridColor, default: Color32) -> Color32 {
    match color {
        GridColor::Default => default,
        GridColor::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        GridColor::Indexed(index) => {
            const ANSI: [(u8, u8, u8); 16] = [
                (0, 0, 0),
                (128, 0, 0),
                (0, 128, 0),
                (128, 128, 0),
                (0, 0, 128),
                (128, 0, 128),
                (0, 128, 128),
                (192, 192, 192),
                (128, 128, 128),
                (255, 0, 0),
                (0, 255, 0),
                (255, 255, 0),
                (0, 0, 255),
                (255, 0, 255),
                (0, 255, 255),
                (255, 255, 255),
            ];
            let (r, g, b) = if index < 16 {
                ANSI[index as usize]
            } else if index < 232 {
                let n = index - 16;
                let v = |x| if x == 0 { 0 } else { 55 + 40 * x };
                (v(n / 36), v((n / 6) % 6), v(n % 6))
            } else {
                let v = 8 + (index - 232) * 10;
                (v, v, v)
            };
            Color32::from_rgb(r, g, b)
        }
    }
}

impl eframe::App for Desktop {
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        // Drop egui memory persisted by older builds: it may contain widget state.
        storage.set_string("egui", String::new());
        eframe::set_value(
            storage,
            "crewdesk_preferences_v1",
            &DesktopPreferences {
                version: 1,
                language: if self.language == Lang::ZhTw {
                    "zh-TW"
                } else {
                    "en"
                }
                .into(),
                light: self.light,
                sidebar: self.sidebar,
                sidebar_width: self.sidebar_width,
                split: self.split,
                privacy: self.privacy,
            },
        );
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self
            .instance
            .as_ref()
            .is_some_and(|instance| instance.failed())
        {
            self.error = Some(
                label(
                    self.language,
                    "Window activation stopped working",
                    "視窗啟用功能已停止運作",
                )
                .into(),
            );
        }
        if let Some(state) = self.backend.poll() {
            let previous = self.state.frame.as_ref().and_then(|frame| {
                frame
                    .active_pane
                    .map(|pane| (frame.daemon_epoch.clone(), pane))
            });
            self.state = state;
            self.follow_active_terminal(ctx, previous);
            self.dismiss_stale_rename();
        }
        if self.state.frame.as_ref().is_none_or(|frame| {
            self.app_drag.as_ref().is_some_and(|(target, _)| {
                frame.daemon_epoch != target.daemon_epoch
                    || !frame
                        .panes
                        .iter()
                        .any(|p| p.pane_id == target.pane_id && p.grid_epoch == target.grid_epoch)
            })
        }) {
            self.app_drag = None;
        }
        if self.state.frame.as_ref().is_none_or(|frame| {
            self.local_drag.as_ref().is_some_and(|target| {
                frame.daemon_epoch != target.daemon_epoch
                    || !frame
                        .panes
                        .iter()
                        .any(|p| p.pane_id == target.pane_id && p.grid_epoch == target.grid_epoch)
            })
        }) {
            self.local_drag = None;
        }
        if self.selection.as_ref().is_some_and(|selection| {
            self.state.frame.as_ref().is_none_or(|frame| {
                frame.daemon_epoch != selection.target.daemon_epoch
                    || frame
                        .panes
                        .iter()
                        .find(|p| p.pane_id == selection.target.pane_id)
                        .is_none_or(|pane| {
                            pane.grid_epoch != selection.target.grid_epoch
                                || pane.revision != selection.revision
                                || pane.history.epoch != selection.history_epoch
                                || *self.history.get(&pane.pane_id).unwrap_or(&0)
                                    != selection.history_offset
                        })
            })
        }) {
            self.selection = None;
            self.error = Some(
                label(
                    self.language,
                    "Selection cleared because the displayed history changed",
                    "顯示的歷史紀錄已變更，選取已清除",
                )
                .into(),
            );
        }
        if let Some(frame) = &self.state.frame {
            let ready = self
                .focus_after_pane
                .is_some_and(|id| frame.active_pane == Some(id))
                || self
                    .focus_after_tab
                    .is_some_and(|id| frame.active_tab == Some(id));
            if ready && self.composition.is_none() {
                if let Some(id) = frame.active_pane {
                    ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("terminal", id))));
                }
                self.focus_after_pane = None;
                self.focus_after_tab = None;
            }
        }
        let composition_invalid = self.composition.as_ref().is_some_and(|(target, _)| {
            self.state.connection != ConnectionState::Connected
                || self.sidebar_overlay
                || !ctx.memory(|m| m.has_focus(egui::Id::new(("terminal", target.pane_id))))
                || self
                    .state
                    .frame
                    .as_ref()
                    .is_none_or(|frame| !composition_target_valid(frame, target))
        });
        if composition_invalid {
            self.cancel_composition();
        }
        if !self.initialized_width {
            self.sidebar = ctx.content_rect().width() >= 1100.0;
            self.initialized_width = true;
        }
        self.apply_theme(ctx);
        let lang = self.language;
        // The palette may still open over the narrow-width sidebar overlay, as
        // before; every other capturing surface blocks it.
        if self.composition.is_none()
            && !self.prefix_pending
            && !self.chooser
            && !self.palette_open
            && self.confirm_control.is_none()
            && !self.confirm_quit
            && self.rename.is_none()
            && !self.list_keys
            && ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(event,
                egui::Event::Key { key: egui::Key::P, pressed: true, repeat: false, modifiers, .. }
                    if modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.mac_cmd)
                })
            })
            && ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::P)
            })
        {
            self.palette_previous_focus = ctx.memory(|m| m.focused());
            self.palette_previous_pane = self
                .state
                .frame
                .as_ref()
                .and_then(|frame| frame.active_pane)
                .filter(|id| ctx.memory(|m| m.has_focus(egui::Id::new(("terminal", *id)))));
            self.palette_query.clear();
            self.palette_open = true;
            self.palette_focus_needed = true;
            self.prefix_pending = false;
            self.prefix_target = None;
        }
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
        let width = ctx.content_rect().width();
        let mode = sidebar_mode(width, self.sidebar, self.sidebar_overlay);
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
        let overlay_rect = ctx.available_rect();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(self.tokens().bg0))
            .show(ctx, |ui| self.terminal(ui, ctx));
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
        self.native_size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
        if self.ime_suppressed
            && ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Ime(egui::ImeEvent::Disabled)))
            })
        {
            self.ime_suppressed = false;
        }
        if self.rename.is_some() {
            self.rename_modal(ctx);
        }
        if self.list_keys {
            self.list_keys_overlay(ctx);
        }
        if self.palette_open {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.close_palette(ctx);
            } else {
                egui::Window::new(
                    egui::RichText::new(label(lang, "Commands", "命令"))
                        .font(FontId::monospace(13.0)),
                )
                .collapsible(false)
                .resizable(true)
                .show(ctx, |ui| {
                    let search_label = label(lang, "Search commands", "搜尋命令");
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut self.palette_query)
                            .hint_text(search_label)
                            .font(FontId::monospace(12.5))
                            .return_key(None),
                    );
                    search.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, search_label)
                    });
                    if self.palette_focus_needed {
                        search.request_focus();
                        self.palette_focus_needed = false;
                    }
                    let query = self.palette_query.to_lowercase();
                    if let Some(controls) = self.state.controls.clone() {
                        egui::ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() - 160.0).clamp(48.0, 360.0))
                            .show(ui, |ui| {
                                for control in controls
                                    .buttons
                                    .iter()
                                    .chain(controls.bindings.iter().map(|binding| &binding.control))
                                {
                                    let title = control_title(control, lang);
                                    let reason =
                                        if let grid::GridControlAction::Unavailable { reason } =
                                            &control.action
                                        {
                                            Some(reason.as_str())
                                        } else {
                                            None
                                        };
                                    if !query.is_empty()
                                        && !title.to_lowercase().contains(&query)
                                        && !reason.is_some_and(|reason| {
                                            reason.to_lowercase().contains(&query)
                                        })
                                    {
                                        continue;
                                    }
                                    let text = reason.map_or_else(
                                        || title.clone(),
                                        |reason| format!("{title} — {reason}"),
                                    );
                                    if ui
                                        .button(
                                            egui::RichText::new(text).font(FontId::monospace(12.0)),
                                        )
                                        .clicked()
                                    {
                                        self.palette_open = false;
                                        self.palette_previous_focus = None;
                                        self.palette_previous_pane = None;
                                        self.activate_control(ctx, control);
                                    }
                                }
                            });
                    }
                    if ui.button(label(lang, "Cancel", "取消")).clicked() {
                        self.close_palette(ctx);
                    }
                });
            }
        }
        if (self.chooser || self.confirm_control.is_some())
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.chooser = false;
            self.confirm_control = None;
        }
        if self.chooser {
            egui::Window::new(label(lang, "Choose tab", "選擇分頁"))
                .collapsible(false)
                .resizable(true)
                .show(ctx, |ui| {
                    if let Some(frame) = self.state.frame.clone() {
                        egui::ScrollArea::vertical()
                            .max_height(360.0)
                            .show(ui, |ui| {
                                for workspace in &frame.workspaces {
                                    ui.strong(if self.privacy {
                                        label(lang, "Workspace", "工作區")
                                    } else {
                                        &workspace.name
                                    });
                                    for tab in frame
                                        .tabs
                                        .iter()
                                        .filter(|tab| tab.workspace_id == workspace.workspace_id)
                                    {
                                        let title = if self.privacy {
                                            label(lang, "Tab", "分頁")
                                        } else {
                                            &tab.title
                                        };
                                        if ui.button(title).clicked() {
                                            self.send(GuiAction::SwitchTab { tab_id: tab.tab_id });
                                            self.focus_after_tab = Some(tab.tab_id);
                                            self.terminal_focus = true;
                                            self.chooser = false;
                                        }
                                    }
                                }
                            });
                    }
                    if ui.button(label(lang, "Cancel", "取消")).clicked() {
                        self.chooser = false;
                    }
                });
        }
        if let Some((_, control, target)) = self.confirm_control.clone() {
            egui::Window::new(label(lang, "Confirm action?", "確認操作？"))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{} #{}",
                        control_title(&control, lang),
                        target.pane_id
                    ));
                    ui.horizontal(|ui| {
                        let cancel = ui.button(label(lang, "Cancel", "取消"));
                        if self.confirm_focus_needed {
                            cancel.request_focus();
                            self.confirm_focus_needed = false;
                        }
                        if cancel.clicked() {
                            self.confirm_control = None;
                        }
                        if ui.button(label(lang, "Confirm", "確認")).clicked() {
                            self.accept_control(ctx);
                        }
                    });
                });
        }
        if self.confirm_quit {
            egui::Window::new(label(lang, "Quit all?", "結束全部？"))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(label(
                        lang,
                        "This closes the private CrewDesk daemon and its panes.",
                        "這會關閉私人 CrewDesk 服務及其窗格。",
                    ));
                    ui.horizontal(|ui| {
                        if ui.button(label(lang, "Cancel", "取消")).clicked() {
                            self.confirm_quit = false;
                        }
                        if ui.button(label(lang, "Quit all", "結束全部")).clicked() {
                            self.send(GuiAction::QuitAll);
                            self.confirm_quit = false;
                        }
                    });
                });
        }
    }
}

fn crewdesk_icon() -> egui::IconData {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let frame = ((6..=25).contains(&x) && (7..=8).contains(&y))
                || ((6..=25).contains(&x) && (20..=21).contains(&y))
                || ((6..=7).contains(&x) && (7..=21).contains(&y))
                || ((24..=25).contains(&x) && (7..=21).contains(&y));
            let prompt = (x == 10 && (11..=17).contains(&y) && (y == 11 || y == 17))
                || (x == 11 && (y == 12 || y == 16))
                || (x == 12 && (y == 13 || y == 15))
                || (x == 13 && y == 14)
                || ((15..=21).contains(&x) && y == 17);
            let stand = ((15..=16).contains(&x) && (22..=26).contains(&y))
                || ((10..=21).contains(&x) && (26..=27).contains(&y));
            let color = if prompt || stand {
                [255, 255, 255, 255]
            } else if frame {
                [128, 227, 206, 255]
            } else if (2..=29).contains(&x) && (2..=29).contains(&y) {
                [20, 37, 56, 255]
            } else {
                [0, 0, 0, 0]
            };
            rgba.extend_from_slice(&color);
        }
    }
    egui::IconData {
        rgba,
        width: 32,
        height: 32,
    }
}

fn minimum_window_size(initial_size: [f32; 2]) -> [f32; 2] {
    [
        560.0_f32.min(initial_size[0]),
        300.0_f32.min(initial_size[1]),
    ]
}

pub fn run(
    mut backend: Box<dyn DesktopBackend>,
    persistence_path: std::path::PathBuf,
    theme_cfg: crate::theme::ThemeCfg,
    mut instance: crate::desktop_lifecycle::PrimaryInstance,
) -> eframe::Result {
    let initial_light = theme_cfg.preset == "light";
    let mut configured_cfg = theme_cfg.clone();
    if initial_light {
        configured_cfg.preset = "studio".into();
    }
    let mut light_cfg = theme_cfg;
    light_cfg.preset = "light".into();
    let env = crate::theme::ClientEnv::default();
    let configured_theme = crate::theme::Theme::resolve(&configured_cfg, &env);
    let light_theme = crate::theme::Theme::resolve(&light_cfg, &env);
    let (initial_position, initial_size) = crate::desktop_lifecycle::initial_window_bounds()
        .map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_position(initial_position)
            .with_inner_size(initial_size)
            .with_min_inner_size(minimum_window_size(initial_size))
            .with_icon(crewdesk_icon()),
        renderer: eframe::Renderer::Wgpu,
        persistence_path: Some(persistence_path),
        ..Default::default()
    };
    eframe::run_native(
        "CrewDesk",
        options,
        Box::new(move |cc| {
            // Do not restore generic widget memory left by earlier builds.
            cc.egui_ctx
                .memory_mut(|memory| *memory = Default::default());
            let icons_available = crate::desktop_style::install_fonts(&cc.egui_ctx);
            instance.start(cc.egui_ctx.clone())?;
            let preferences = cc
                .storage
                .and_then(|storage| {
                    eframe::get_value::<DesktopPreferences>(storage, "crewdesk_preferences_v1")
                })
                .filter(DesktopPreferences::valid);
            let context = cc.egui_ctx.clone();
            backend.set_repaint_callback(Arc::new(move || context.request_repaint()));
            Ok(Box::new(Desktop {
                instance: Some(instance),
                backend,
                state: GuiState::default(),
                language: preferences.as_ref().map_or_else(
                    || Lang::detect().unwrap_or_default(),
                    |p| {
                        if p.language == "zh-TW" {
                            Lang::ZhTw
                        } else {
                            Lang::En
                        }
                    },
                ),
                light: preferences.as_ref().map_or(initial_light, |p| p.light),
                applied_light: None,
                icons_available,
                palette_open: false,
                palette_focus_needed: false,
                palette_query: String::new(),
                palette_previous_focus: None,
                palette_previous_pane: None,
                configured_theme,
                light_theme,
                sidebar: preferences.as_ref().is_none_or(|p| p.sidebar),
                sidebar_overlay: false,
                sidebar_toggle_id: None,
                split: preferences.as_ref().map_or(0.55, |p| p.split),
                sidebar_width: preferences.as_ref().and_then(|p| p.sidebar_width),
                search: String::new(),
                privacy: preferences.as_ref().is_some_and(|p| p.privacy),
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
                initialized_width: preferences.is_some(),
                native_size: None,
                initial_resize_pending: true,
                history: HashMap::new(),
                focus_after_pane: None,
                focus_after_tab: None,
            }))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(
        id: &str,
        key: &str,
        action: grid::GridControlAction,
        confirmation: bool,
    ) -> grid::GridControl {
        grid::GridControl {
            id: id.into(),
            key: key.into(),
            label: id.into(),
            label_zh_tw: id.into(),
            action,
            confirmation,
        }
    }

    fn controls_frame() -> GridFrame {
        GridFrame {
            daemon_epoch: "synthetic".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols: 1, rows: 1 },
            workspaces: vec![],
            tabs: vec![],
            active_workspace: None,
            active_tab: Some(1),
            active_pane: Some(7),
            focus: grid::FocusState::default(),
            layouts: vec![],
            pane_metadata: vec![],
            panes: vec![grid::PaneGrid {
                pane_id: 7,
                grid_epoch: 3,
                revision: 1,
                rows: 1,
                cols: 1,
                cursor: grid::GridCursor {
                    row: 0,
                    col: 0,
                    visible: true,
                    shape: grid::CursorShape::Block,
                    blink: false,
                },
                modes: grid::GridModes::default(),
                history: grid::HistoryInfo::default(),
                row_data: vec![grid::GridRow {
                    row: 0,
                    wrapped: false,
                    cells: vec![grid::GridCell {
                        text: "x".into(),
                        ..Default::default()
                    }],
                }],
            }],
        }
    }

    #[test]
    fn prefix_binding_precedes_function_fallback_and_direct_policy() {
        let (mut app, actions) = app();
        let frame = controls_frame();
        let button = control("toolbar:1", "F2", grid::GridControlAction::Core, false);
        let binding = control("binding:F2", "F2", grid::GridControlAction::Core, false);
        app.state.frame = Some(Arc::new(frame.clone()));
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 4,
            toolbar_visible: true,
            toolbar_fkeys: false,
            prefix: "C-b".into(),
            buttons: vec![
                control(
                    "toolbar:0",
                    "F1",
                    grid::GridControlAction::ToggleToolbar,
                    false,
                ),
                button,
            ],
            bindings: vec![grid::GridBinding {
                key: "F2".into(),
                control: binding,
            }],
        }));
        let target = Desktop::target(&frame, &frame.panes[0]);
        let ctx = egui::Context::default();
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let run = |app: &mut Desktop, events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| app.input(ctx, &frame, target.clone(), true),
            );
        };
        run(&mut app, vec![key(egui::Key::F2, egui::Modifiers::NONE)]);
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::Key {
                key: TerminalKey::Function(2),
                ..
            }
        ));
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..egui::Modifiers::NONE
        };
        run(&mut app, vec![key(egui::Key::B, ctrl)]);
        run(&mut app, vec![key(egui::Key::F2, egui::Modifiers::NONE)]);
        assert!(
            matches!(&actions.lock().unwrap()[1], GuiAction::InvokeControl { id, revision: 4, confirmed: false, .. } if id == "binding:F2")
        );
        let shift = egui::Modifiers {
            shift: true,
            ..egui::Modifiers::NONE
        };
        run(&mut app, vec![key(egui::Key::F1, shift)]);
        assert!(!app.toolbar_shown());
        app.set_toolbar_visible(true);
        Arc::make_mut(app.state.controls.as_mut().unwrap())
            .bindings
            .clear();
        run(&mut app, vec![key(egui::Key::B, ctrl)]);
        run(&mut app, vec![key(egui::Key::F2, egui::Modifiers::NONE)]);
        assert!(
            matches!(&actions.lock().unwrap()[2], GuiAction::InvokeControl { id, .. } if id == "toolbar:1")
        );
        Arc::make_mut(app.state.controls.as_mut().unwrap()).toolbar_fkeys = true;
        run(&mut app, vec![key(egui::Key::F2, shift)]);
        assert!(
            matches!(&actions.lock().unwrap()[3], GuiAction::Key { key: TerminalKey::Function(2), modifiers, .. } if modifiers.shift)
        );
    }

    #[test]
    fn paired_key_and_text_keep_space_and_printable_prefix_sequences_distinct() {
        let (mut app, actions) = app();
        let frame = controls_frame();
        app.state.frame = Some(Arc::new(frame.clone()));
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 4,
            toolbar_visible: true,
            toolbar_fkeys: false,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![
                grid::GridBinding {
                    key: "Space".into(),
                    control: control(
                        "binding:Space",
                        "Space",
                        grid::GridControlAction::Core,
                        false,
                    ),
                },
                grid::GridBinding {
                    key: "x".into(),
                    control: control("binding:x", "x", grid::GridControlAction::Core, false),
                },
            ],
        }));
        let target = Desktop::target(&frame, &frame.panes[0]);
        let ctx = egui::Context::default();
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let run = |app: &mut Desktop, events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| app.input(ctx, &frame, target.clone(), true),
            );
        };
        let pair = |key, text: &str| vec![key_event(key), egui::Event::Text(text.into())];
        fn key_event(key: egui::Key) -> egui::Event {
            egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }
        }
        let ctrl = egui::Modifiers {
            ctrl: true,
            ..egui::Modifiers::NONE
        };

        run(&mut app, pair(egui::Key::Space, " "));
        assert!(
            matches!(&actions.lock().unwrap()[0], GuiAction::TextCommit { text, .. } if text == " ")
        );
        run(&mut app, vec![key(egui::Key::B, ctrl)]);
        run(&mut app, pair(egui::Key::Space, " "));
        assert_eq!(actions.lock().unwrap().len(), 2);
        assert!(
            matches!(&actions.lock().unwrap()[1], GuiAction::InvokeControl { id, .. } if id == "binding:Space")
        );
        run(&mut app, vec![key(egui::Key::B, ctrl)]);
        run(&mut app, pair(egui::Key::X, "x"));
        assert_eq!(actions.lock().unwrap().len(), 3);
        assert!(
            matches!(&actions.lock().unwrap()[2], GuiAction::InvokeControl { id, .. } if id == "binding:x")
        );
        run(&mut app, vec![key(egui::Key::B, ctrl)]);
        run(&mut app, pair(egui::Key::Z, "z"));
        assert_eq!(actions.lock().unwrap().len(), 3);
        assert!(app.error.as_deref().is_some_and(|e| e.contains("unbound")));

        Arc::make_mut(app.state.controls.as_mut().unwrap()).prefix = "Space".into();
        run(&mut app, pair(egui::Key::Space, " "));
        assert!(app.prefix_pending);
        assert_eq!(actions.lock().unwrap().len(), 3);
        run(&mut app, pair(egui::Key::Space, " "));
        assert!(!app.prefix_pending);
        assert_eq!(actions.lock().unwrap().len(), 4);
        assert!(
            matches!(&actions.lock().unwrap()[3], GuiAction::TextCommit { text, .. } if text == " ")
        );
    }

    #[test]
    fn confirmation_captures_target_and_keyboard_copy_is_local() {
        let (mut app, actions) = app();
        let frame = controls_frame();
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(frame.clone()));
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 9,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![],
        }));
        let close = control("toolbar:9", "F10", grid::GridControlAction::Core, true);
        app.activate_control(&ctx, &close);
        assert!(
            matches!(&app.confirm_control, Some((9, _, target)) if target.pane_id == 7 && target.grid_epoch == 3)
        );
        assert!(app.confirm_focus_needed);
        assert!(actions.lock().unwrap().is_empty());
        app.confirm_control = None;
        app.activate_control(
            &ctx,
            &control(
                "toolbar:6",
                "F7",
                grid::GridControlAction::Copy { page_up: false },
                false,
            ),
        );
        app.copy_key(&ctx, &frame, egui::Key::Space);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            app.copy_key(ctx, &frame, egui::Key::Enter)
        });
        assert!(
            matches!(&actions.lock().unwrap()[0], GuiAction::SetCopyBuffer { text } if text == "x")
        );
        assert!(app.copy_cursor.is_none());
    }

    #[test]
    fn active_pane_change_follows_terminal_focus_without_stealing_search_or_ime() {
        let (mut app, actions) = app();
        let old = controls_frame();
        let mut next = old.clone();
        next.active_pane = Some(8);
        next.panes[0].pane_id = 8;
        let target = Desktop::target(&next, &next.panes[0]);
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(old.clone()));
        app.terminal_focus = true;
        let previous = Some((old.daemon_epoch.clone(), 7));
        let old_id = egui::Id::new(("terminal", 7_u64));
        let new_id = egui::Id::new(("terminal", 8_u64));
        let search_id = egui::Id::new("crewdesk-recent-search");
        ctx.memory_mut(|m| m.request_focus(old_id));
        app.state.frame = Some(Arc::new(next.clone()));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Text("x".into())],
                ..Default::default()
            },
            |ctx| {
                app.follow_active_terminal(ctx, previous.clone());
                assert!(ctx.memory(|m| m.has_focus(new_id)));
                app.input(ctx, &next, target.clone(), true);
            },
        );
        assert!(
            matches!(&actions.lock().unwrap()[0], GuiAction::TextCommit { target, text } if target.pane_id == 8 && text == "x")
        );
        ctx.memory_mut(|m| m.request_focus(search_id));
        app.follow_active_terminal(&ctx, previous.clone());
        assert!(ctx.memory(|m| m.has_focus(search_id)));
        ctx.memory_mut(|m| m.request_focus(old_id));
        app.composition = Some((Desktop::target(&old, &old.panes[0]), "ㄓ".into()));
        app.follow_active_terminal(&ctx, previous);
        assert!(ctx.memory(|m| m.has_focus(old_id)));
    }

    #[test]
    fn closing_palette_after_pane_change_restores_current_terminal_or_search() {
        let (mut app, actions) = app();
        let mut frame = controls_frame();
        frame.active_pane = Some(8);
        frame.panes[0].pane_id = 8;
        let target = Desktop::target(&frame, &frame.panes[0]);
        app.state.frame = Some(Arc::new(frame.clone()));
        let ctx = egui::Context::default();
        app.palette_open = true;
        app.palette_previous_pane = Some(7);
        app.palette_previous_focus = Some(egui::Id::new(("terminal", 7_u64)));
        app.close_palette(&ctx);
        let current = egui::Id::new(("terminal", 8_u64));
        assert!(ctx.memory(|m| m.has_focus(current)));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Text("x".into())],
                ..Default::default()
            },
            |ctx| {
                app.input(ctx, &frame, target.clone(), true);
            },
        );
        assert!(
            matches!(&actions.lock().unwrap()[0], GuiAction::TextCommit { target, text } if target.pane_id == 8 && text == "x")
        );
        let search = egui::Id::new("crewdesk-recent-search");
        app.palette_open = true;
        app.palette_previous_focus = Some(search);
        app.close_palette(&ctx);
        assert!(ctx.memory(|m| m.has_focus(search)));
    }

    #[test]
    fn cursor_lead_and_accent_ink_cover_wide_chinese_and_low_contrast_accent() {
        let row = grid::GridRow {
            row: 0,
            wrapped: false,
            cells: vec![
                grid::GridCell {
                    text: "中".into(),
                    width: 2,
                    ..Default::default()
                },
                grid::GridCell {
                    text: String::new(),
                    width: 0,
                    ..Default::default()
                },
                grid::GridCell {
                    text: "x".into(),
                    width: 1,
                    ..Default::default()
                },
            ],
        };
        assert_eq!(cursor_lead(&row, 0), 0);
        assert_eq!(cursor_lead(&row, 1), 0);
        assert_eq!(cursor_lead(&row, 2), 2);
        assert_eq!(accent_text(Color32::from_gray(128)), Color32::BLACK);
    }

    #[test]
    fn confirmed_local_controls_execute_and_stale_targets_are_rejected() {
        let (mut app, actions) = app();
        let frame = controls_frame();
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(frame));
        app.state.connection = ConnectionState::Connected;
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 9,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![],
        }));
        let copy = control(
            "binding:copy",
            "[",
            grid::GridControlAction::Copy { page_up: false },
            true,
        );
        app.activate_control(&ctx, &copy);
        assert!(app.copy_cursor.is_none());
        assert!(app.confirm_focus_needed);
        app.accept_control(&ctx);
        assert!(app.confirm_control.is_none());
        assert!(app.copy_cursor.is_some());
        assert!(actions.lock().unwrap().is_empty());
        app.copy_cursor = None;

        let hide = control(
            "binding:hide",
            "h",
            grid::GridControlAction::SetToolbar { visible: false },
            true,
        );
        app.activate_control(&ctx, &hide);
        assert!(app.toolbar_shown());
        app.accept_control(&ctx);
        assert!(!app.toolbar_shown());
        assert!(actions.lock().unwrap().is_empty());
        app.set_toolbar_visible(true);

        app.activate_control(&ctx, &hide);
        Arc::make_mut(app.state.controls.as_mut().unwrap()).revision += 1;
        app.accept_control(&ctx);
        assert!(app.toolbar_shown());
        assert!(app.confirm_control.is_none());
        assert!(
            app.error
                .as_deref()
                .is_some_and(|message| message.contains("changed"))
        );

        app.activate_control(&ctx, &copy);
        Arc::make_mut(app.state.frame.as_mut().unwrap()).panes[0].grid_epoch += 1;
        app.accept_control(&ctx);
        assert!(app.copy_cursor.is_none());
        assert!(actions.lock().unwrap().is_empty());

        let close = control("binding:close", "x", grid::GridControlAction::Core, true);
        app.activate_control(&ctx, &close);
        app.accept_control(&ctx);
        assert!(
            matches!(&actions.lock().unwrap()[0], GuiAction::InvokeControl {
            revision: 10, id, pane_id: 7, confirmed: true,
        } if id == "binding:close")
        );
    }

    #[test]
    fn toolbar_visibility_requests_resize_only_on_change() {
        let (mut app, _) = app();
        app.initial_resize_pending = false;
        app.set_toolbar_visible(true);
        assert!(!app.initial_resize_pending);
        app.set_toolbar_visible(false);
        assert!(app.initial_resize_pending);
        app.initial_resize_pending = false;
        app.set_toolbar_visible(false);
        assert!(!app.initial_resize_pending);
        app.set_toolbar_visible(true);
        assert!(app.initial_resize_pending);
    }

    #[test]
    fn key_normalization_keeps_shifted_function_distinct() {
        let shift = egui::Modifiers {
            shift: true,
            ..egui::Modifiers::NONE
        };
        assert_eq!(
            input_key_name(egui::Key::F2, shift).as_deref(),
            Some("S-F2")
        );
        assert_eq!(
            input_key_name(egui::Key::F2, egui::Modifiers::NONE).as_deref(),
            Some("F2")
        );
        assert!(input_key_name(egui::Key::A, egui::Modifiers::NONE).is_none());
    }

    #[test]
    fn native_theme_command_is_sent_only_on_initial_apply_and_transition() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        let draw =
            |app: &mut Desktop| ctx.run(egui::RawInput::default(), |ctx| app.apply_theme(ctx));
        let first = draw(&mut app);
        let commands = &first.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(commands.contains(&egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark)));
        let unchanged = draw(&mut app);
        assert!(
            !unchanged.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::SetTheme(_)))
        );
        app.light = true;
        let light = draw(&mut app);
        assert!(
            light.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::SetTheme(egui::SystemTheme::Light))
        );
    }

    #[test]
    fn cell_dimensions_snap_to_physical_pixels_at_fractional_dpi() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            for dimension in [8.3_f32, 22.0] {
                let pixels = snap_cell_size(dimension, scale) * scale;
                assert!((pixels - pixels.round()).abs() < 0.0001);
                assert!(pixels >= 1.0);
            }
        }
    }

    #[test]
    fn minimum_size_fits_small_high_dpi_work_area() {
        assert_eq!(minimum_window_size([600.0, 260.0]), [560.0, 260.0]);
        assert_eq!(minimum_window_size([500.0, 260.0]), [500.0, 260.0]);
        assert_eq!(minimum_window_size([1280.0, 768.0]), [560.0, 300.0]);
    }

    #[test]
    fn preferences_are_versioned_and_reject_invalid_geometry() {
        let mut prefs = DesktopPreferences {
            version: 1,
            language: "zh-TW".into(),
            light: true,
            sidebar: true,
            sidebar_width: Some(320.0),
            split: 0.55,
            privacy: true,
        };
        assert!(prefs.valid());
        let encoded = serde_json::to_string(&prefs).unwrap();
        assert!(
            !encoded.contains("search")
                && !encoded.contains("title")
                && !encoded.contains("transcript")
        );
        let restored: DesktopPreferences = serde_json::from_str(&encoded).unwrap();
        assert!(restored.valid() && restored.privacy && restored.language == "zh-TW");
        prefs.sidebar_width = Some(f32::NAN);
        assert!(!prefs.valid());
        prefs.sidebar_width = Some(320.0);
        prefs.version = 2;
        assert!(!prefs.valid());
    }

    struct RecordingBackend(Arc<std::sync::Mutex<Vec<GuiAction>>>);
    impl DesktopBackend for RecordingBackend {
        fn poll(&mut self) -> Option<GuiState> {
            None
        }
        fn send(&mut self, action: GuiAction) -> Result<(), String> {
            self.0.lock().unwrap().push(action);
            Ok(())
        }
    }

    fn app() -> (Desktop, Arc<std::sync::Mutex<Vec<GuiAction>>>) {
        let actions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let theme = crate::theme::Theme::resolve(
            &crate::theme::ThemeCfg::default(),
            &crate::theme::ClientEnv::default(),
        );
        (
            Desktop {
                instance: None,
                backend: Box::new(RecordingBackend(actions.clone())),
                state: GuiState::default(),
                language: Lang::En,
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
                privacy: false,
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
                native_size: None,
                initial_resize_pending: false,
                history: HashMap::new(),
                focus_after_pane: None,
                focus_after_tab: None,
            },
            actions,
        )
    }
    #[test]
    fn resume_row_suppresses_double_click_and_repeated_enter_after_fast_ack() {
        fn draw(
            app: &mut Desktop,
            ctx: &egui::Context,
            row: &RecentRow,
            time: f64,
            events: Vec<egui::Event>,
        ) -> (egui::Response, egui::Response) {
            let mut responses = None;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    responses = Some(app.resume_buttons(ui, row, "Session".into()));
                });
            });
            responses.unwrap()
        }
        let row = RecentRow {
            id: "synthetic".into(),
            title: "Session".into(),
            agent: "Agent".into(),
            project: "Project".into(),
            activity: String::new(),
            activity_source: crate::desktop_sessions::ActivitySource::Unknown,
            message_count: None,
            resume_unavailable: None,
            generic_title: false,
            activity_at: None,
            stale: false,
        };
        let (mut mouse_app, mouse_actions) = app();
        let ctx = egui::Context::default();
        let point = draw(&mut mouse_app, &ctx, &row, 0.0, vec![])
            .0
            .rect
            .center();
        let button = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            &mut mouse_app,
            &ctx,
            &row,
            0.05,
            vec![egui::Event::PointerMoved(point), button(true)],
        );
        draw(&mut mouse_app, &ctx, &row, 0.10, vec![button(false)]);
        assert_eq!(mouse_actions.lock().unwrap().len(), 1);
        assert!(
            matches!(&mouse_actions.lock().unwrap()[0], GuiAction::Resume { id, new_tab: false } if id == "synthetic")
        );
        let pending_buttons = draw(&mut mouse_app, &ctx, &row, 0.12, vec![]);
        assert!(!pending_buttons.0.enabled() && !pending_buttons.1.enabled());
        // Simulate an ACK arriving between the two releases.
        mouse_app.state.pending_resumes.clear();
        draw(&mut mouse_app, &ctx, &row, 0.15, vec![button(true)]);
        draw(&mut mouse_app, &ctx, &row, 0.20, vec![button(false)]);
        assert_eq!(mouse_actions.lock().unwrap().len(), 1);

        let (mut key_app, key_actions) = app();
        let key_ctx = egui::Context::default();
        let id = draw(&mut key_app, &key_ctx, &row, 0.0, vec![]).0.id;
        key_ctx.memory_mut(|memory| memory.request_focus(id));
        let enter = |repeat| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        };
        draw(&mut key_app, &key_ctx, &row, 0.05, vec![enter(false)]);
        assert_eq!(key_actions.lock().unwrap().len(), 1);
        key_app.state.pending_resumes.clear();
        draw(&mut key_app, &key_ctx, &row, 0.10, vec![enter(true)]);
        assert_eq!(key_actions.lock().unwrap().len(), 1);
        assert!(
            matches!(&key_actions.lock().unwrap()[0], GuiAction::Resume { id, new_tab: false } if id == "synthetic")
        );
    }

    #[test]
    fn search_retains_focus_across_ime_candidate_enter_and_commits() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        let search_id = egui::Id::new("crewdesk-recent-search");
        fn draw_search(app: &mut Desktop, ctx: &egui::Context, events: Vec<egui::Event>) {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.recent_list(ui));
            });
        }
        draw_search(&mut app, &ctx, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(search_id));
        let candidate = |preedit: &str| {
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit(preedit.into())),
            ]
        };
        let choose = |text: &str| {
            vec![
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::Ime(egui::ImeEvent::Commit(text.into())),
            ]
        };
        draw_search(&mut app, &ctx, candidate("ㄓㄨㄥ"));
        draw_search(&mut app, &ctx, choose("中"));
        assert!(ctx.memory(|memory| memory.has_focus(search_id)));
        assert_eq!(app.search, "中");
        // Release Enter before the second candidate, just as a physical keyboard does.
        draw_search(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw_search(&mut app, &ctx, candidate("ㄨㄣ"));
        draw_search(&mut app, &ctx, choose("文"));
        assert!(ctx.memory(|memory| memory.has_focus(search_id)));
        assert_eq!(app.search, "中文");
    }

    #[test]
    fn hidden_cursor_still_delivers_focused_key_text_and_paste() {
        let pane = grid::PaneGrid {
            pane_id: 7,
            grid_epoch: 3,
            revision: 1,
            rows: 1,
            cols: 1,
            cursor: grid::GridCursor {
                row: 0,
                col: 0,
                visible: false,
                shape: grid::CursorShape::Block,
                blink: false,
            },
            modes: grid::GridModes::default(),
            history: grid::HistoryInfo::default(),
            row_data: vec![grid::GridRow {
                row: 0,
                wrapped: false,
                cells: vec![grid::GridCell {
                    text: "x".into(),
                    ..Default::default()
                }],
            }],
        };
        let frame = GridFrame {
            daemon_epoch: "epoch".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols: 1, rows: 1 },
            workspaces: vec![],
            tabs: vec![],
            active_workspace: None,
            active_tab: Some(4),
            active_pane: Some(7),
            focus: grid::FocusState::default(),
            layouts: vec![grid::PaneRect {
                pane_id: 7,
                tab_id: 4,
                row: 0,
                col: 0,
                rows: 1,
                cols: 1,
            }],
            panes: vec![pane],
            pane_metadata: vec![],
        };
        let actions = Arc::new(std::sync::Mutex::new(Vec::new()));
        let theme = crate::theme::Theme::resolve(
            &crate::theme::ThemeCfg::default(),
            &crate::theme::ClientEnv::default(),
        );
        let mut app = Desktop {
            instance: None,
            backend: Box::new(RecordingBackend(actions.clone())),
            state: GuiState {
                frame: Some(Arc::new(frame)),
                connection: ConnectionState::Connected,
                ..Default::default()
            },
            language: Lang::En,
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
            privacy: false,
            terminal_focus: true,
            selection: Some(Selection {
                target: GridTarget {
                    daemon_epoch: "epoch".into(),
                    pane_id: 7,
                    grid_epoch: 3,
                },
                revision: 1,
                history_epoch: 0,
                history_offset: 0,
                start: (0, 0),
                end: (0, 0),
            }),
            composition: None,
            ime_suppressed: true,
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
            native_size: None,
            initial_resize_pending: false,
            history: HashMap::new(),
            focus_after_pane: None,
            focus_after_tab: None,
        };
        let ctx = egui::Context::default();
        let raw = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
            ..Default::default()
        };
        let _ = ctx.run(raw(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.terminal(ui, ctx));
        });
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(("terminal", 7_u64))));
        // Copy the acknowledged selection before Enter activates the focused widget and clears it.
        let mut copy_input = raw();
        copy_input.events = vec![egui::Event::Copy];
        let copy_output = ctx.run(copy_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.terminal(ui, ctx));
        });
        assert!(
            copy_output
                .platform_output
                .commands
                .iter()
                .any(|command| matches!(command,egui::OutputCommand::CopyText(text) if text=="x"))
        );
        let mut input = raw();
        input.events = vec![
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("typed".into()),
            egui::Event::Paste("pasted".into()),
            egui::Event::Ime(egui::ImeEvent::Commit("late".into())),
        ];
        let output = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.terminal(ui, ctx));
        });
        let sent = actions.lock().unwrap();
        assert!(sent.iter().any(
            |a| matches!(a,GuiAction::Key {target,key:TerminalKey::Enter,..} if target.pane_id==7)
        ));
        assert!(sent.iter().any(|a| matches!(a,GuiAction::TextCommit {target,text} if target.pane_id==7 && text=="typed")));
        assert!(sent.iter().any(
            |a| matches!(a,GuiAction::Paste {target,text} if target.pane_id==7 && text=="pasted")
        ));
        assert!(
            !sent
                .iter()
                .any(|a| matches!(a,GuiAction::TextCommit {text,..} if text=="late"))
        );
        assert!(output.platform_output.ime.is_none());
    }

    #[test]
    fn state_presentation_uses_existing_localization_and_configured_glyphs() {
        let cfg = crate::theme::ThemeCfg {
            ascii_glyphs: "on".into(),
            ..Default::default()
        };
        let theme = crate::theme::Theme::resolve(&cfg, &crate::theme::ClientEnv::default());
        for (state, en, zh, glyph) in [
            (grid::PaneState::Idle, "idle", "閒置", "-"),
            (grid::PaneState::Working, "working", "執行中", "@"),
            (grid::PaneState::Blocked, "needs input", "待回應", "!"),
            (grid::PaneState::Done, "done", "已完成", "+"),
            (grid::PaneState::Unknown, "unknown", "未知", "?"),
        ] {
            let status = agent_status(state);
            let presentation = crate::semantic::Presentation::from(status);
            assert_eq!(presentation.word(Lang::En), en);
            assert_eq!(presentation.word(Lang::ZhTw), zh);
            assert_eq!(theme.status(status).0, glyph);
        }
    }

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

    #[test]
    fn shift_is_always_local_selection_override() {
        for mode in [
            grid::MouseProtocol::Press,
            grid::MouseProtocol::PressRelease,
            grid::MouseProtocol::ButtonMotion,
            grid::MouseProtocol::AnyMotion,
        ] {
            assert!(app_mouse_enabled(mode, false));
            assert!(!app_mouse_enabled(mode, true));
        }
        assert!(!app_mouse_enabled(grid::MouseProtocol::None, false));
    }

    #[test]
    fn composition_fails_closed_when_target_changes_or_cursor_disappears() {
        let target = GridTarget {
            daemon_epoch: "epoch".into(),
            pane_id: 7,
            grid_epoch: 3,
        };
        let pane = grid::PaneGrid {
            pane_id: 7,
            grid_epoch: 3,
            revision: 1,
            rows: 1,
            cols: 1,
            cursor: grid::GridCursor {
                row: 0,
                col: 0,
                visible: true,
                shape: grid::CursorShape::Block,
                blink: false,
            },
            modes: grid::GridModes::default(),
            history: grid::HistoryInfo::default(),
            row_data: vec![],
        };
        let mut frame = GridFrame {
            daemon_epoch: "epoch".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols: 1, rows: 1 },
            workspaces: vec![],
            tabs: vec![],
            active_workspace: None,
            active_tab: Some(4),
            active_pane: Some(7),
            focus: grid::FocusState::default(),
            layouts: vec![grid::PaneRect {
                pane_id: 7,
                tab_id: 4,
                row: 0,
                col: 0,
                rows: 1,
                cols: 1,
            }],
            panes: vec![pane],
            pane_metadata: Vec::new(),
        };
        assert!(composition_target_valid(&frame, &target));
        frame.active_pane = Some(8);
        assert!(!composition_target_valid(&frame, &target));
        frame.active_pane = Some(7);
        frame.active_tab = Some(5);
        assert!(!composition_target_valid(&frame, &target));
        frame.active_tab = Some(4);
        frame.panes[0].cursor.visible = false;
        assert!(!composition_target_valid(&frame, &target));
        frame.panes[0].cursor.visible = true;
        frame.panes[0].grid_epoch += 1;
        assert!(!composition_target_valid(&frame, &target));
        frame.panes[0].grid_epoch = 3;
        frame.daemon_epoch = "replacement".into();
        assert!(!composition_target_valid(&frame, &target));
    }

    /// A frame with one workspace, one tab and the test pane from
    /// [`controls_frame`], so rename prompts can resolve a stable target.
    fn named_frame() -> GridFrame {
        let mut frame = controls_frame();
        frame.workspaces = vec![grid::WorkspaceMeta {
            workspace_id: 11,
            name: "Workspace A".into(),
        }];
        frame.tabs = vec![grid::TabMeta {
            tab_id: 4,
            workspace_id: 11,
            title: "Tab A".into(),
        }];
        frame.active_workspace = Some(11);
        frame.active_tab = Some(4);
        frame.layouts = vec![grid::PaneRect {
            pane_id: 7,
            tab_id: 4,
            row: 0,
            col: 0,
            rows: 1,
            cols: 1,
        }];
        frame
    }

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// Draw the modal only; this keeps the assertions focused on prompt and
    /// overlay behaviour instead of the whole window chrome.
    fn draw_modal(app: &mut Desktop, ctx: &egui::Context, events: Vec<egui::Event>, rename: bool) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            if rename {
                app.rename_modal(ctx);
            } else {
                app.list_keys_overlay(ctx);
            }
        });
    }

    fn rename_control(target: grid::RenameTarget) -> grid::GridControl {
        control(
            "binding:rename",
            ",",
            grid::GridControlAction::Rename { target },
            false,
        )
    }

    /// Minimal published controls model so `activate_control` reaches the
    /// rename/list-keys arms instead of returning early.
    fn with_controls(app: &mut Desktop, frame: GridFrame) -> GridFrame {
        app.state.frame = Some(Arc::new(frame.clone()));
        app.state.connection = ConnectionState::Connected;
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 3,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![grid::GridBinding {
                key: ",".into(),
                control: rename_control(grid::RenameTarget::Window),
            }],
        }));
        frame
    }

    #[test]
    fn rename_prompt_prefills_the_resolved_target_and_submits_a_valid_name() {
        let (mut app, actions) = app();
        let frame = named_frame();
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(frame.clone()));
        app.state.connection = ConnectionState::Connected;
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 3,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![grid::GridBinding {
                key: ",".into(),
                control: rename_control(grid::RenameTarget::Window),
            }],
        }));

        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        let prompt = app.rename.as_ref().expect("prompt opens");
        assert_eq!(prompt.target, grid::RenameTarget::Window);
        assert_eq!(prompt.id, 4, "resolved from the pane's layout rect");
        assert_eq!(prompt.text, "Tab A");
        assert!(prompt.focus_needed);
        assert!(actions.lock().unwrap().is_empty());

        draw_modal(&mut app, &ctx, vec![], true);
        assert!(
            ctx.memory(|m| m.has_focus(egui::Id::new("crewdesk-rename-name"))),
            "the prompt owns the keyboard"
        );

        app.rename.as_mut().unwrap().text = "Build".into();
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameTab { tab_id: 4, name } if name == "Build"
        ));
        // The prompt waits for the daemon's answer instead of closing at send time.
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_some()));
        assert!(app.error.is_none());
        answer_rename(
            &mut app,
            grid::RenameTarget::Window,
            4,
            "Build",
            RenameReply::Applied,
        );
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(app.rename.is_none());
    }

    #[test]
    fn rename_prompt_targets_the_workspace_of_the_active_tab_for_sessions() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Session));
        let prompt = app.rename.as_ref().expect("prompt opens");
        assert_eq!(prompt.target, grid::RenameTarget::Session);
        assert_eq!(prompt.id, 11);
        assert_eq!(prompt.text, "Workspace A");

        app.rename.as_mut().unwrap().text = "主工作區".into();
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameWorkspace { workspace_id: 11, name } if name == "主工作區"
        ));
    }

    #[test]
    fn rename_prompt_rejects_invalid_names_inline_and_keeps_the_prompt_open() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));

        for (bad, expect) in [
            (String::new(), "cannot be empty"),
            (" padded".to_owned(), "cannot be empty"),
            ("x".repeat(grid::MAX_DISPLAY_NAME_BYTES + 1), "too long"),
            ("bad\ttab".to_owned(), "cannot be empty"),
        ] {
            app.rename.as_mut().unwrap().text = bad;
            draw_modal(
                &mut app,
                &ctx,
                vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
                true,
            );
            let prompt = app.rename.as_ref().expect("invalid input keeps the prompt");
            assert!(
                prompt
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains(expect)),
                "unexpected message for {expect}"
            );
        }
        assert!(actions.lock().unwrap().is_empty());
    }

    #[test]
    fn rename_prompt_closes_on_escape_and_cancel_without_sending() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
            true,
        );
        assert!(app.rename.is_none());
        assert!(actions.lock().unwrap().is_empty());

        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        app.close_rename(&ctx);
        assert!(app.rename.is_none());
        assert!(actions.lock().unwrap().is_empty());
        assert!(!app.capture());
    }

    #[test]
    fn rename_prompt_blocks_submission_while_composition_is_active() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text = "工作".into();

        // Candidate selection: Enter together with an IME commit must not rename.
        draw_modal(
            &mut app,
            &ctx,
            vec![
                key_event(egui::Key::Enter, egui::Modifiers::NONE),
                egui::Event::Ime(egui::ImeEvent::Commit("工作".into())),
            ],
            true,
        );
        assert!(app.rename.is_some());
        assert!(actions.lock().unwrap().is_empty());

        // A live pre-edit is also enough to refuse the name.
        app.rename.as_mut().unwrap().composing = true;
        app.submit_rename();
        assert!(app.rename.is_some());
        assert!(actions.lock().unwrap().is_empty());

        // Once composition settles, the explicit submit succeeds.
        app.rename.as_mut().unwrap().composing = false;
        app.submit_rename();
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameTab { tab_id: 4, name } if name == "工作"
        ));
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_some()));
    }

    #[test]
    fn rename_prompt_refuses_a_pane_without_a_visible_tab() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        let mut frame = named_frame();
        frame.layouts.clear();
        frame.tabs.clear();
        frame.workspaces.clear();
        frame.active_tab = None;
        with_controls(&mut app, frame);
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert!(app.rename.is_none());
        assert!(
            app.error
                .as_deref()
                .is_some_and(|error| error.contains("no visible tab"))
        );
        assert!(actions.lock().unwrap().is_empty());
    }

    #[test]
    fn rename_prompt_uses_the_pane_layout_then_falls_back_to_the_active_tab() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        // No layout rects: the prompt must still resolve the active tab for the
        // active pane instead of failing outright.
        let mut frame = named_frame();
        frame.layouts.clear();
        with_controls(&mut app, frame);
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        let prompt = app.rename.as_ref().expect("active-tab fallback");
        assert_eq!(prompt.id, 4);
        assert_eq!(prompt.text, "Tab A");
        app.rename.as_mut().unwrap().text = "Fallback".into();
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameTab { tab_id: 4, name } if name == "Fallback"
        ));

        // Without a layout rect and without an active tab there is nothing to
        // rename, so the prompt refuses instead of guessing. The first prompt is
        // still waiting on its answer, so dismiss it before trying again.
        app.rename = None;
        let mut frame = named_frame();
        frame.layouts.clear();
        frame.active_tab = None;
        with_controls(&mut app, frame);
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert!(app.rename.is_none());
    }

    /// Stand in for the backend publishing the daemon's answer to a rename.
    fn answer_rename(
        app: &mut Desktop,
        target: grid::RenameTarget,
        id: u64,
        name: &str,
        reply: RenameReply,
    ) {
        app.state.rename_outcome = Some(RenameOutcome {
            attempt: RenameAttempt {
                target,
                id,
                name: name.into(),
            },
            reply,
        });
    }

    fn prompt_error(app: &Desktop) -> Option<&str> {
        app.rename.as_ref().and_then(|p| p.error.as_deref())
    }

    #[test]
    fn rename_prompt_refuses_reserved_names_locally_for_each_target() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        // A tab may not use a tab ID shape or the name: prefix.
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        for bad in ["t1", "name:x"] {
            app.rename.as_mut().unwrap().text = bad.into();
            app.submit_rename();
            assert!(
                prompt_error(&app).is_some_and(|e| e.contains("reserved")),
                "{bad}"
            );
        }
        assert!(actions.lock().unwrap().is_empty(), "no request was sent");

        // A workspace reserves w<digits> instead.
        app.rename = None;
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Session));
        for bad in ["w1", "name:x"] {
            app.rename.as_mut().unwrap().text = bad.into();
            app.submit_rename();
            assert!(
                prompt_error(&app).is_some_and(|e| e.contains("reserved")),
                "{bad}"
            );
        }
        assert!(actions.lock().unwrap().is_empty(), "no request was sent");

        // Each target reserves only its own prefix, so w1 is a valid tab name.
        app.rename = None;
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        app.rename.as_mut().unwrap().text = "w1".into();
        app.submit_rename();
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameTab { tab_id: 4, name } if name == "w1"
        ));
    }

    #[test]
    fn rename_prompt_prefill_hides_the_current_name_in_privacy_mode() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.privacy = true;
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert_eq!(app.rename.as_ref().map(|p| p.text.as_str()), Some(""));
        app.rename = None;
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Session));
        assert_eq!(app.rename.as_ref().map(|p| p.text.as_str()), Some(""));

        app.rename = None;
        app.privacy = false;
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Session));
        assert_eq!(
            app.rename.as_ref().map(|p| p.text.as_str()),
            Some("Workspace A")
        );
    }

    #[test]
    fn rename_prompt_clears_its_message_once_the_name_is_edited() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text.clear();
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert!(prompt_error(&app).is_some_and(|e| e.contains("cannot be empty")));

        draw_modal(&mut app, &ctx, vec![egui::Event::Text("B".into())], true);
        let prompt = app.rename.as_ref().expect("the prompt stays open");
        assert_eq!(prompt.text, "B");
        assert!(prompt.error.is_none(), "an edit clears the stale message");
        assert!(actions.lock().unwrap().is_empty());
    }

    #[test]
    fn rename_prompt_limits_names_in_bytes_and_keeps_char_boundaries() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text.clear();
        // 22 CJK characters are 66 bytes: over the byte limit, under 64 characters.
        let typed: Vec<egui::Event> = (0..22).map(|_| egui::Event::Text("工".into())).collect();
        draw_modal(&mut app, &ctx, typed, true);
        let prompt = app.rename.as_ref().expect("the prompt stays open");
        assert_eq!(prompt.text.chars().count(), 21);
        assert!(prompt.text.len() <= grid::MAX_DISPLAY_NAME_BYTES);
        assert!(
            prompt
                .error
                .as_deref()
                .is_some_and(|e| e.contains("too long"))
        );

        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameTab { tab_id: 4, name } if name.chars().count() == 21
        ));
    }

    #[test]
    fn name_truncation_fits_the_byte_budget_on_char_boundaries() {
        let mut text = "a工".to_owned();
        assert!(!truncate_to_bytes(&mut text, 4));
        // A 3-byte character does not fit in the 2 bytes left, so it is dropped.
        assert!(truncate_to_bytes(&mut text, 2));
        assert_eq!(text, "a");
        let mut emoji = "x😀".to_owned();
        assert!(truncate_to_bytes(&mut emoji, 3));
        assert_eq!(emoji, "x");
        let mut exact = "工".repeat(21);
        assert!(!truncate_to_bytes(&mut exact, grid::MAX_DISPLAY_NAME_BYTES));
        assert_eq!(exact.len(), 63);
    }

    #[test]
    fn rename_prompt_composition_ends_when_the_field_loses_focus() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        let field = egui::Id::new("crewdesk-rename-name");
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text = "Build".into();
        // A pre-edit whose Commit, Disabled or empty pre-edit never arrived.
        app.rename.as_mut().unwrap().composing = true;
        ctx.memory_mut(|m| m.surrender_focus(field));
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(
            !app.rename.as_ref().unwrap().composing,
            "losing focus ends the composition"
        );

        ctx.memory_mut(|m| m.request_focus(field));
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert!(matches!(
            &actions.lock().unwrap()[0],
            GuiAction::RenameTab { tab_id: 4, name } if name == "Build"
        ));

        // A prompt opened later never inherits a composition from an earlier one.
        app.rename = None;
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert!(!app.rename.as_ref().unwrap().composing);
    }

    #[test]
    fn rename_prompt_stays_pending_until_the_answer_for_its_own_attempt() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text = "Build".into();
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert_eq!(actions.lock().unwrap().len(), 1);
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_some()));

        // Enter while waiting must not send the same name again.
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        assert_eq!(actions.lock().unwrap().len(), 1);

        // An answer for another name is not this attempt's answer.
        answer_rename(
            &mut app,
            grid::RenameTarget::Window,
            4,
            "Other",
            RenameReply::Applied,
        );
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_some()));

        answer_rename(
            &mut app,
            grid::RenameTarget::Window,
            4,
            "Build",
            RenameReply::Applied,
        );
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(app.rename.is_none());
        assert!(app.error.is_none());
        assert!(app.terminal_focus, "focus returns to the terminal");
    }

    #[test]
    fn rename_prompt_shows_a_daemon_rejection_inline_and_keeps_the_text() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text = "Taken".into();
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            true,
        );
        answer_rename(
            &mut app,
            grid::RenameTarget::Window,
            4,
            "Taken",
            RenameReply::Rejected(grid::GridError::InvalidRequest),
        );
        draw_modal(&mut app, &ctx, vec![], true);
        let prompt = app
            .rename
            .as_ref()
            .expect("a rejection keeps the prompt open");
        assert!(prompt.pending.is_none());
        assert_eq!(prompt.text, "Taken");
        assert!(
            prompt
                .error
                .as_deref()
                .is_some_and(|e| e.contains("already in use"))
        );
        assert!(app.error.is_none(), "the message stays in the prompt");
        assert!(
            ctx.memory(|m| m.has_focus(egui::Id::new("crewdesk-rename-name"))),
            "focus returns to the field for a new name"
        );
    }

    #[test]
    fn rename_prompt_reports_uncertain_delivery_and_a_lost_connection_inline() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        app.rename.as_mut().unwrap().text = "Build".into();
        app.submit_rename();
        answer_rename(
            &mut app,
            grid::RenameTarget::Window,
            4,
            "Build",
            RenameReply::Uncertain,
        );
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_none()));
        assert!(prompt_error(&app).is_some_and(|e| e.contains("uncertain")));

        // A deliberate retry sends again, and a dropped connection before the
        // answer is reported rather than left pending.
        app.submit_rename();
        assert_eq!(actions.lock().unwrap().len(), 2);
        app.state.connection = ConnectionState::Disconnected;
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_none()));
        assert!(prompt_error(&app).is_some_and(|e| e.contains("not confirmed")));
    }

    #[test]
    fn key_list_overlay_shows_prefix_and_bindings_and_closes_on_escape() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(named_frame()));
        app.state.connection = ConnectionState::Connected;
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 5,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![
                grid::GridBinding {
                    key: ",".into(),
                    control: control(
                        "rename-window",
                        ",",
                        grid::GridControlAction::Rename {
                            target: grid::RenameTarget::Window,
                        },
                        false,
                    ),
                },
                grid::GridBinding {
                    key: "R".into(),
                    control: control(
                        "resume-pane",
                        "R",
                        grid::GridControlAction::Unavailable {
                            reason: "Use the Recent sidebar to resume a session".into(),
                        },
                        false,
                    ),
                },
            ],
        }));
        app.activate_control(
            &ctx,
            &control("list-keys", "?", grid::GridControlAction::ListKeys, false),
        );
        assert!(app.list_keys);
        assert_eq!(app.list_keys_scroll, 0.0);
        assert!(app.capture());
        let rows: Vec<_> = app
            .state
            .controls
            .as_ref()
            .unwrap()
            .bindings
            .iter()
            .map(|binding| binding_row(binding, Lang::En))
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, ",");
        assert_eq!(rows[0].1, "rename-window");
        assert!(rows[0].2.is_none());
        assert_eq!(rows[1].0, "R");
        assert_eq!(
            rows[1].2.as_deref(),
            Some("Use the Recent sidebar to resume a session")
        );
        // zh-TW uses the localized label, not the English one.
        assert_eq!(
            binding_row(
                &grid::GridBinding {
                    key: "R".into(),
                    control: control(
                        "resume-pane",
                        "R",
                        grid::GridControlAction::Unavailable { reason: "x".into() },
                        false,
                    ),
                },
                Lang::ZhTw,
            )
            .1,
            "resume-pane"
        );
        assert_eq!(
            control_title(
                &control(
                    "resume-pane",
                    "R",
                    grid::GridControlAction::Unavailable { reason: "x".into() },
                    false,
                ),
                Lang::En,
            ),
            "[R] resume-pane"
        );

        draw_modal(&mut app, &ctx, vec![], false);
        assert!(app.list_keys, "the overlay stays open until dismissed");
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
            false,
        );
        assert!(!app.list_keys);
        assert!(!app.capture());
        assert!(actions.lock().unwrap().is_empty());
    }

    #[test]
    fn key_list_overlay_reports_overflow_so_long_lists_stay_reachable() {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        let raw = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0))),
            events,
            ..Default::default()
        };

        // A short list fits, so no overflow hint is painted.
        app.open_list_keys();
        assert!(app.list_keys);
        assert!(!app.list_keys_overflow);
        let _ = ctx.run(raw(vec![]), |ctx| app.list_keys_overlay(ctx));
        assert!(!app.list_keys_overflow);
        assert!(app.list_keys);

        // A long list is laid out inside a ScrollArea and overflows it, so the
        // overlay tells the user it scrolls instead of silently truncating.
        let bindings: Vec<_> = (0..40)
            .map(|index| grid::GridBinding {
                key: format!("k{index}"),
                control: control(
                    &format!("binding:{index}"),
                    &format!("k{index}"),
                    grid::GridControlAction::Core,
                    false,
                ),
            })
            .collect();
        Arc::make_mut(app.state.controls.as_mut().unwrap()).bindings = bindings;
        app.open_list_keys();
        assert!(!app.list_keys_overflow, "reset when the overlay opens");
        let _ = ctx.run(raw(vec![]), |ctx| app.list_keys_overlay(ctx));
        assert!(
            app.list_keys_overflow,
            "bindings exceed the scroll area height"
        );
        assert_eq!(app.list_keys_scroll, 0.0);
        assert!(app.list_keys);
    }

    #[test]
    fn rename_prompt_is_dismissed_when_its_tab_disappears() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert!(app.rename.is_some());
        assert!(!app.rename_target_stale());

        // A republished frame without the captured tab invalidates the prompt.
        let mut frame = named_frame();
        frame.tabs.clear();
        frame.active_tab = None;
        Arc::make_mut(app.state.frame.as_mut().unwrap()).tabs = frame.tabs;
        assert!(app.rename_target_stale());
        app.dismiss_stale_rename();
        assert!(app.rename.is_none());
        assert!(
            app.error
                .as_deref()
                .is_some_and(|error| error.contains("changed"))
        );

        // Submitting against a vanished target never sends an action.
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert!(app.rename.is_none(), "no prompt for a missing target");
        assert!(actions.lock().unwrap().is_empty());
    }

    #[test]
    fn prompts_keep_terminal_keys_and_prefix_sequences_out() {
        let (mut app, actions) = app();
        let frame = named_frame();
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(frame.clone()));
        app.state.connection = ConnectionState::Connected;
        app.state.controls = Some(Arc::new(grid::GridControls {
            revision: 3,
            toolbar_visible: true,
            toolbar_fkeys: true,
            prefix: "C-b".into(),
            buttons: vec![],
            bindings: vec![grid::GridBinding {
                key: ",".into(),
                control: rename_control(grid::RenameTarget::Window),
            }],
        }));
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        assert!(app.rename.is_some());
        let target = Desktop::target(&frame, &frame.panes[0]);
        let _ = ctx.run(
            egui::RawInput {
                events: vec![
                    egui::Event::Text("x".into()),
                    key_event(egui::Key::A, egui::Modifiers::NONE),
                ],
                ..Default::default()
            },
            |ctx| app.input(ctx, &frame, target.clone(), true),
        );
        assert!(
            actions.lock().unwrap().is_empty(),
            "the modal owns the keyboard"
        );
        assert!(!app.prefix_pending);
    }
}
