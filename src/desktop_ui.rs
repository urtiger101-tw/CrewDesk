//! Native CrewDesk presentation. The backend supplies validated, atomic frames.
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::desktop_protocol::{
    self as grid, GridColor, GridFrame, GridTarget, KeyModifiers, TerminalKey,
};
use crate::i18n::Lang;
use eframe::egui::{self, Color32, FontId};

mod panes;
mod sidebar;
mod toolbar;

use self::sidebar::sidebar_mode;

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
            None if connection_may_still_answer(self.state.connection) => return,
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
                    // each growing edit by `limit_edit_to_bytes`.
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
            // Editing clears a stale message. The limit only cuts growth, and only
            // the inserted text, so an over-long existing name is still reported on
            // submit. A composition in progress is left alone; its preedit is still
            // changing.
            prompt.error = None;
            if !composing
                && limit_edit_to_bytes(&before, &mut prompt.text, grid::MAX_DISPLAY_NAME_BYTES)
            {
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

/// Enforce the byte limit after one edit. Only growth is cut, and only the
/// inserted text is shortened: the unchanged prefix and suffix keep their place,
/// so a shrinking edit, or a name that was already over the limit, never loses
/// its tail. Returns true when inserted text was removed.
fn limit_edit_to_bytes(before: &str, after: &mut String, max_bytes: usize) -> bool {
    if after.len() <= before.len() || after.len() <= max_bytes {
        return false;
    }
    let prefix = common_prefix_bytes(before, after);
    let suffix = common_suffix_bytes(&before[prefix..], &after[prefix..]);
    let inserted_end = after.len() - suffix;
    let room = max_bytes.saturating_sub(prefix + suffix);
    let mut kept = after[prefix..inserted_end].to_owned();
    let removed = truncate_to_bytes(&mut kept, room);
    after.replace_range(prefix..inserted_end, &kept);
    removed
}

/// Byte length of the longest shared leading run of characters.
fn common_prefix_bytes(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum()
}

/// Byte length of the longest shared trailing run of characters.
fn common_suffix_bytes(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum()
}

/// A rename answer can still arrive while the backend reports `Connecting`,
/// because a resync keeps the same request in flight. Only a dropped connection
/// can never answer.
fn connection_may_still_answer(connection: ConnectionState) -> bool {
    match connection {
        ConnectionState::Connecting | ConnectionState::Connected => true,
        ConnectionState::Disconnected | ConnectionState::Unavailable => false,
    }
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
        self.tab_strip(ctx, lang);
        self.status_bar(ctx, lang);
        let width = ctx.content_rect().width();
        let mode = sidebar_mode(width, self.sidebar, self.sidebar_overlay);
        self.sidebar_panels(ctx, lang, width, mode);
        let overlay_rect = ctx.available_rect();
        self.central_panel(ctx);
        self.sidebar_overlay_modal(ctx, lang, width, mode, overlay_rect);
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
    use eframe::egui::Vec2;
    use eframe::egui::{Pos2, Rect};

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

    pub(super) fn controls_frame() -> GridFrame {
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
            next_attention: None,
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
            next_attention: None,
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
            next_attention: None,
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
    fn confirmed_local_controls_execute_and_stale_targets_are_rejected() {
        let (mut app, actions) = app();
        let frame = controls_frame();
        let ctx = egui::Context::default();
        app.state.frame = Some(Arc::new(frame));
        app.state.connection = ConnectionState::Connected;
        app.state.controls = Some(Arc::new(grid::GridControls {
            next_attention: None,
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

    pub(super) fn app() -> (Desktop, Arc<std::sync::Mutex<Vec<GuiAction>>>) {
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
            state: None,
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
            next_attention: None,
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
            next_attention: None,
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

    /// Byte budget used by the pure edit-limit tests below.
    const LIMIT: usize = 64;

    #[test]
    fn edit_limit_never_cuts_a_shrinking_or_same_size_edit() {
        // Backspace on a name that was already over the limit.
        let before = "a".repeat(70);
        let mut after = "a".repeat(69);
        assert!(!limit_edit_to_bytes(&before, &mut after, LIMIT));
        assert_eq!(after, "a".repeat(69));
        // A same-size replacement keeps the tail too.
        let mut replaced = "b".repeat(70);
        assert!(!limit_edit_to_bytes(&before, &mut replaced, LIMIT));
        assert_eq!(replaced, "b".repeat(70));
    }

    #[test]
    fn edit_limit_cuts_the_inserted_text_and_keeps_the_tail() {
        // Typing a CJK run into the middle: the 4 bytes of room keep one character.
        let before = format!("{}{}", "a".repeat(40), "b".repeat(20));
        let mut after = format!("{}{}{}", "a".repeat(40), "工".repeat(5), "b".repeat(20));
        assert!(limit_edit_to_bytes(&before, &mut after, LIMIT));
        assert_eq!(after, format!("{}工{}", "a".repeat(40), "b".repeat(20)));
        assert_eq!(after.len(), 63);

        // A paste over a selection in the middle keeps both ends.
        let before = format!("xx{}yy", "a".repeat(60));
        let mut after = format!("xx{}yy", "b".repeat(70));
        assert!(limit_edit_to_bytes(&before, &mut after, LIMIT));
        assert_eq!(after, format!("xx{}yy", "b".repeat(60)));
    }

    #[test]
    fn edit_limit_drops_growth_past_an_existing_over_long_name_without_chopping_it() {
        let before = "a".repeat(70);
        let mut after = format!("{before}z");
        assert!(limit_edit_to_bytes(&before, &mut after, LIMIT));
        assert_eq!(after, before);

        // A 63-byte name leaves one byte of room, too little for a 3-byte character.
        let before = "a".repeat(63);
        let mut after = format!("{before}工");
        assert!(limit_edit_to_bytes(&before, &mut after, LIMIT));
        assert_eq!(after, before);
    }

    #[test]
    fn edit_limit_leaves_edits_under_the_limit_alone() {
        let mut after = "abc".to_owned();
        assert!(!limit_edit_to_bytes("ab", &mut after, LIMIT));
        assert_eq!(after, "abc");
        let mut exact = "a".repeat(LIMIT);
        assert!(!limit_edit_to_bytes(
            &"a".repeat(LIMIT - 1),
            &mut exact,
            LIMIT
        ));
        assert_eq!(exact.len(), LIMIT);
    }

    #[test]
    fn rename_prompt_backspace_on_an_over_long_name_does_not_chop_its_tail() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        // A prefilled name over the byte limit, as an older build could have stored.
        app.rename.as_mut().unwrap().text = "a".repeat(70);
        draw_modal(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Backspace, egui::Modifiers::NONE)],
            true,
        );
        let prompt = app.rename.as_ref().expect("the prompt stays open");
        assert_eq!(prompt.text, "a".repeat(69));
        assert!(prompt.error.is_none(), "a shrinking edit reports nothing");
        assert!(actions.lock().unwrap().is_empty());

        // Submitting still reports the over-long name instead of sending a cut one.
        app.submit_rename();
        assert!(actions.lock().unwrap().is_empty());
        assert!(prompt_error(&app).is_some_and(|e| e.contains("too long")));
    }

    #[test]
    fn rename_prompt_waits_through_a_resync_until_its_own_answer_arrives() {
        let (mut app, actions) = app();
        let ctx = egui::Context::default();
        with_controls(&mut app, named_frame());
        app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
        draw_modal(&mut app, &ctx, vec![], true);
        app.rename.as_mut().unwrap().text = "Build".into();
        app.submit_rename();
        assert_eq!(actions.lock().unwrap().len(), 1);

        // A resync reports Connecting while the reply can still arrive.
        app.state.connection = ConnectionState::Connecting;
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(app.rename.as_ref().is_some_and(|p| p.pending.is_some()));
        assert!(prompt_error(&app).is_none());

        answer_rename(
            &mut app,
            grid::RenameTarget::Window,
            4,
            "Build",
            RenameReply::Applied,
        );
        draw_modal(&mut app, &ctx, vec![], true);
        assert!(
            app.rename.is_none(),
            "the matching answer closes the prompt"
        );
        assert!(app.error.is_none());
    }

    #[test]
    fn rename_prompt_fails_only_when_the_connection_can_no_longer_answer() {
        for (connection, still_pending) in [
            (ConnectionState::Connecting, true),
            (ConnectionState::Connected, true),
            (ConnectionState::Disconnected, false),
            (ConnectionState::Unavailable, false),
        ] {
            let (mut app, _) = app();
            let ctx = egui::Context::default();
            with_controls(&mut app, named_frame());
            app.activate_control(&ctx, &rename_control(grid::RenameTarget::Window));
            draw_modal(&mut app, &ctx, vec![], true);
            app.rename.as_mut().unwrap().text = "Build".into();
            app.submit_rename();
            app.state.connection = connection;
            draw_modal(&mut app, &ctx, vec![], true);
            let prompt = app.rename.as_ref().expect("the prompt stays open");
            assert_eq!(prompt.pending.is_some(), still_pending, "{connection:?}");
            assert_eq!(
                prompt_error(&app).is_some_and(|e| e.contains("not confirmed")),
                !still_pending,
                "{connection:?}"
            );
        }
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
            next_attention: None,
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
            next_attention: None,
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
