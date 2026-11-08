//! Plain data the chrome draws, built once per frame from the controller. Chrome painting
//! depends only on this, so it is unit tested without a daemon or a window.
use crate::desktop_protocol::PaneState;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabModel {
    pub tab_id: u64,
    pub title: String,
    pub state: Option<PaneState>,
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkspaceModel {
    pub workspace_id: u64,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentModel {
    pub pane_id: u64,
    pub tab_id: u64,
    pub title: String,
    pub state: PaneState,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentModel {
    pub id: String,
    pub title: String,
    /// "agent · project"
    pub detail: String,
    /// A resume is pending or unavailable: drawn dimmed and not clickable.
    pub pending: bool,
}

/// Which modal dialog is open, if any.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Dialog {
    #[default]
    None,
    Quit,
    About,
    Rename(RenameField),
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChromeModel {
    pub zh: bool,
    pub sidebar_open: bool,
    /// "connecting" | "connected" | "disconnected" | "unavailable"
    pub connection: &'static str,
    /// AutoFocus mode label; "off" when disabled.
    pub autofocus: String,
    /// Notice text for the status bar (empty = none).
    pub notice: String,
    pub tabs: Vec<TabModel>,
    pub workspaces: Vec<WorkspaceModel>,
    pub agents: Vec<AgentModel>,
    /// At most 12 entries.
    pub recent: Vec<RecentModel>,
    /// Vertical scroll offset of the recent list, in pixels (>= 0).
    pub recent_scroll: f32,
    /// No panes are visible in the active tab.
    pub no_panes: bool,
    pub dialog: Dialog,
}
