//! Plain data the chrome draws, built once per frame from the controller. Chrome painting
//! depends only on this, so it is unit tested without a daemon or a window.
use super::canvas::UiAction;
use crate::desktop_model::{ConnectionState, HubInfo};
use crate::desktop_protocol::PaneState;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabModel {
    pub tab_id: u64,
    pub title: String,
    pub state: Option<PaneState>,
    pub active: bool,
    /// Remote hub this tab runs on; `None` = local (no badge).
    pub host: Option<HostBadge>,
}

/// Remote machine marker on a tab: a 2px colour strip plus `· name` when wide enough.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostBadge {
    pub name: String,
    /// Index into the six accent tokens (fnv1a(name) % 6).
    pub hue: u8,
}

/// The `▾` new-tab menu: "machine › agent profile" rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewTabMenu {
    pub entries: Vec<NewTabEntry>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewTabEntry {
    /// "local:default", "<machine_id>\u{1f}<profile>", or
    /// "<machine_id>\u{1f}<profile>\u{1f}<account>" (an empty profile is the default shell).
    pub id: String,
    pub machine: String,
    pub machine_is_local: bool,
    pub profile: String,
    /// Display glyph hint (C/X/A/>).
    pub agent: Option<String>,
    /// false = drawn dimmed, click is a no-op.
    pub enabled: bool,
}

impl NewTabMenu {
    pub fn from_hubs(hubs: &[HubInfo]) -> Self {
        let mut entries = Vec::new();
        if !hubs.iter().any(|hub| hub.id == "local") {
            entries.push(NewTabEntry {
                id: "local:default".into(),
                machine: "Local".into(),
                machine_is_local: true,
                profile: "Default shell".into(),
                agent: Some(">".into()),
                enabled: true,
            });
        }
        for hub in hubs {
            let local = hub.id == "local";
            let enabled = hub.connection == ConnectionState::Connected;
            entries.push(NewTabEntry {
                id: if local {
                    "local:default".into()
                } else {
                    format!("{}\u{1f}", hub.id)
                },
                machine: hub.label.clone(),
                machine_is_local: local,
                profile: "Default shell".into(),
                agent: Some(">".into()),
                enabled,
            });
            entries.extend(hub.profiles.iter().map(|profile| NewTabEntry {
                id: format!("{}\u{1f}{profile}", hub.id),
                machine: hub.label.clone(),
                machine_is_local: local,
                profile: profile.clone(),
                agent: None,
                enabled,
            }));
            entries.extend(hub.accounts.iter().map(|account| NewTabEntry {
                id: format!("{}\u{1f}\u{1f}{account}", hub.id),
                machine: hub.label.clone(),
                machine_is_local: local,
                profile: format!("Default shell · @{account}"),
                agent: Some(">".into()),
                enabled,
            }));
        }
        Self { entries }
    }

    #[cfg(test)]
    /// Local default shell (enabled) plus disabled agent rows until hub profiles exist.
    pub fn placeholder() -> Self {
        let row = |id: &str, profile: &str, agent: &str, enabled: bool| NewTabEntry {
            id: id.into(),
            machine: "Local".into(),
            machine_is_local: true,
            profile: profile.into(),
            agent: Some(agent.into()),
            enabled,
        };
        Self {
            entries: vec![
                row("local:default", "Default shell", ">", true),
                row("local:claude", "claude", "C", false),
                row("local:codex", "codex", "X", false),
                row("local:agy", "agy", "A", false),
            ],
        }
    }
}

/// Which popup menu is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuKind {
    NewTab,
    Overflow,
    Context {
        target: ContextTarget,
        at: (f32, f32),
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextTarget {
    Pane(u64),
    Tab(u64),
    /// Empty space: actions on the active workspace.
    Workspace,
    /// A workspace's own row in the sidebar.
    WorkspaceRow(u64),
}

/// One open popup menu and its keyboard selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuState {
    pub kind: MenuKind,
    pub selected: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentModel {
    pub pane_id: u64,
    pub tab_id: u64,
    pub title: String,
    pub state: PaneState,
    /// Existing optional pane metadata; not inferred from the title.
    pub agent: Option<String>,
    /// Workspace name, not a filesystem path (the frame has no cwd).
    pub project: String,
    /// Seconds since this GUI first observed the current state, not task runtime.
    pub observed_secs: u64,
    /// Running, not stop-reported subagents of this pane; lifts Done/Idle to Working.
    pub subagents_running: usize,
    /// This pane holds keyboard focus (the frame's active pane).
    pub focused: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentModel {
    pub id: String,
    /// A live CrewDesk tab is focused directly; other rows resume indexed sessions.
    pub tab_id: Option<u64>,
    pub title: String,
    /// "agent · project"
    pub detail: String,
    /// A resume is pending or unavailable: drawn dimmed and not clickable.
    pub pending: bool,
}

/// Stable key of a collapsible sidebar tree node. Workspace expansion is local and
/// opt-in; tab and recent-group keys retain the existing collapsed-set semantics.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NodeKey {
    Workspace(u64),
    Tab(u64),
    /// A recent-session group, keyed by its project label.
    RecentGroup(String),
}

/// A pane leaf under its tab. Only the active tab's panes are known to the shell.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneNode {
    pub pane_id: u64,
    pub tab_id: u64,
    pub title: String,
    pub state: PaneState,
    pub focused: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabNode {
    pub tab_id: u64,
    pub title: String,
    pub state: Option<PaneState>,
    pub active: bool,
    pub expanded: bool,
    /// Empty for tabs other than the active one (the daemon sends no metadata).
    pub panes: Vec<PaneNode>,
}

/// Workspace ▸ tab ▸ pane tree drawn at the top of the sidebar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceNode {
    pub workspace_id: u64,
    pub name: String,
    pub active: bool,
    pub expanded: bool,
    pub tabs: Vec<TabNode>,
}

/// Sessions grouped by tool, with live CrewDesk tabs in their own group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentGroup {
    /// Stable tool key; also the `NodeKey::RecentGroup` key.
    pub key: String,
    pub expanded: bool,
    pub items: Vec<RecentModel>,
}

/// Which modal dialog is open, if any.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Dialog {
    #[default]
    None,
    Quit,
    RestartHub {
        expected_epoch: String,
    },
    About,
    Settings,
    /// The status bar's message, in full.
    Notice(String),
    Machines(super::lan::MachinesDialog),
    Lan(super::lan::HubDialog),
    Controller(Box<super::controller::Panel>),
    Launch(super::launch::LaunchDialog),
    Rename(RenameField),
    RenameWorkspace(RenameField),
    /// Confirm closing one pane (its process is killed).
    ClosePane {
        pane_id: u64,
        title: String,
    },
    /// Confirm closing one tab and all its panes. `panes` is the pane count when the frame
    /// shows it (the active tab); `is_last` warns that the daemon exits with the last tab.
    CloseTab {
        tab_id: u64,
        title: String,
        panes: Option<usize>,
        is_last: bool,
    },
}

/// The rename dialog's single-line field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenameField {
    /// Committed text.
    pub text: String,
    /// Caret position in chars (never bytes) within `text`.
    pub caret: usize,
    /// IME composition shown at the caret, not yet committed.
    pub preedit: String,
    /// Validation or daemon error, shown under the field.
    pub error: String,
}

/// Reuse the existing char-indexed field editor and IME path.
pub(super) fn editable_field(dialog: &mut Dialog) -> Option<&mut RenameField> {
    match dialog {
        Dialog::Rename(field) | Dialog::RenameWorkspace(field) => Some(field),
        Dialog::Machines(state) if !state.busy => Some(&mut state.field),
        Dialog::Controller(panel) if panel.editing() => Some(panel.field_mut()),
        Dialog::Launch(state) => Some(&mut state.field),
        _ => None,
    }
}

impl RenameField {
    /// Bound both scanning and insertion: even a clipboard full of newlines is cheap.
    pub(super) fn machine_paste(&self, text: &str) -> String {
        let remaining = 600usize.saturating_sub(self.text.chars().take(600).count());
        text.chars()
            .take(600)
            .filter(|c| !c.is_control() && !matches!(*c, '\u{2028}' | '\u{2029}'))
            .take(remaining)
            .collect::<String>()
            .trim()
            .to_owned()
    }
}

/// How much of the left sidebar is shown. `Rail` is a narrow icon strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarMode {
    #[default]
    Expanded,
    Rail,
    Hidden,
}

impl SidebarMode {
    /// Titlebar button / Ctrl+Shift+B: Expanded <-> Rail; Hidden opens the full sidebar.
    pub fn toggled(self) -> Self {
        match self {
            Self::Expanded => Self::Rail,
            Self::Rail | Self::Hidden => Self::Expanded,
        }
    }

    /// Lenient parse of the persisted name; anything unknown is `Expanded`.
    pub fn from_name(name: &str) -> Self {
        match name {
            "rail" => Self::Rail,
            "hidden" => Self::Hidden,
            _ => Self::Expanded,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChromeModel {
    pub zh: bool,
    pub sidebar_mode: SidebarMode,
    /// "connecting" | "connected" | "disconnected" | "unavailable"
    pub connection: &'static str,
    /// This hub was connected before and is not now.
    pub connection_lost: bool,
    /// AutoFocus mode label; "off" when disabled.
    pub autofocus: String,
    /// Notice text for the status bar (empty = none).
    pub notice: String,
    pub can_restart_hub: bool,
    pub tabs: Vec<TabModel>,
    /// Workspace ▸ tab ▸ pane tree.
    pub tree: Vec<WorkspaceNode>,
    /// Recent sessions grouped by project.
    pub recent_groups: Vec<RecentGroup>,
    pub agents: Vec<AgentModel>,
    /// Vertical scroll offset of the recent list, in pixels (>= 0).
    pub recent_scroll: f32,
    pub recent_collapsed: bool,
    /// Independent scroll offset for the agent groups.
    pub agent_scroll: f32,
    /// Vertical scroll offset of the session tree, in pixels (>= 0).
    pub tree_scroll: f32,
    /// Panes and tabs whose agent is blocked on the user (drives the "needs you" chip).
    pub attention: usize,
    /// Terminal font size in logical points (shown in the status bar when not default).
    pub font_size: f32,
    /// r11 titlebar: window is maximized (max/restore glyph, no resize edges).
    pub maximized: bool,
    /// r11 titlebar: window has focus (dim tab and caption text otherwise).
    pub window_focused: bool,
    /// r11 titlebar: CrewDesk draws caption buttons and resize edges (Windows).
    pub custom_caption: bool,
    /// r11 titlebar: the daemon supports closing tabs (shows tab ×).
    pub can_close_tab: bool,
    /// r11 titlebar: open popup menu.
    pub menu: Option<MenuState>,
    /// A nonempty terminal selection, used to enable the matching context-menu Copy.
    pub copy_pane: Option<u64>,
    /// r11 titlebar: rows of the `▾` menu.
    pub new_tab_menu: NewTabMenu,
    /// No panes are visible in the active tab.
    pub no_panes: bool,
    /// Snap (magnetic) pane mode is on.
    pub snap: bool,
    pub dialog: Dialog,
    /// The dialog button keys act on, which gets a focus outline.
    pub dialog_focus: Option<UiAction>,
    /// Scroll offset of a dialog that is only text.
    pub dialog_scroll: f32,
}

/// PTY activity says Done/Idle while a subagent still runs; the parent is then Working.
pub fn effective_state(base: PaneState, subagents_running: usize) -> PaneState {
    match base {
        PaneState::Done | PaneState::Idle if subagents_running > 0 => PaneState::Working,
        other => other,
    }
}
