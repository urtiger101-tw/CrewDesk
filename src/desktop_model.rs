//! Toolkit-neutral desktop model shared by the grid backend and the Slint shell.
//! The backend supplies validated, atomic frames; the GUI only renders and forwards input.
use std::collections::HashSet;
use std::sync::Arc;

use crate::desktop_protocol::{self as grid, GridFrame, GridTarget, KeyModifiers, TerminalKey};

/// A resize action was refused by a full (not disconnected) outgoing queue.
pub(crate) const RESIZE_QUEUE_FULL: &str = "Desktop resize action queue full";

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
pub type HubId = String;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubInfo {
    pub id: HubId,
    pub label: String,
    pub lan: bool,
    pub connection: ConnectionState,
    pub profiles: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct GuiState {
    pub hubs: Vec<HubInfo>,
    pub active_hub: HubId,
    pub frame: Option<Arc<GridFrame>>,
    pub controls: Option<Arc<grid::GridControls>>,
    pub connection: ConnectionState,
    /// Negotiated for this hub only; older daemons leave pane resizing inert.
    pub pane_resize: bool,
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
    /// Latest OSC 52 copy an app made in a pane. `seq` grows with each one, so the UI
    /// handles every copy once even when two carry the same text.
    pub app_clipboard: Option<Arc<AppClipboard>>,
    /// Latest child list from this hub; `None` until the hub has sent one.
    pub subagents: Option<Arc<crate::subagent::Snapshot>>,
}

impl Default for GuiState {
    fn default() -> Self {
        Self {
            hubs: Vec::new(),
            active_hub: "local".into(),
            frame: None,
            controls: None,
            connection: ConnectionState::default(),
            pane_resize: false,
            agents: Vec::new(),
            recent: Vec::new(),
            pending_resumes: HashSet::new(),
            session_index: SessionIndexState::default(),
            session_sources: Vec::new(),
            autofocus: String::new(),
            notice: None,
            rename_outcome: None,
            app_clipboard: None,
            subagents: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppClipboard {
    pub seq: u64,
    pub pane_id: u64,
    pub text: String,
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
    /// Create next to a specific pane, as selected by a context menu.
    NewPaneAt {
        pane_id: u64,
    },
    NewTab,
    SwitchHub {
        hub: HubId,
    },
    NewPaneWith {
        profile: Option<String>,
    },
    NewTabWith {
        profile: Option<String>,
    },
    RefreshHubs,
    /// Close one pane; `confirmed` must be true (the shell asks first).
    ClosePane {
        pane_id: u64,
        confirmed: bool,
    },
    /// Close one tab and every pane in it; `confirmed` must be true (the shell asks first).
    CloseTab {
        tab_id: u64,
        confirmed: bool,
    },
    /// Absolute boundary position in layout cells, or reset to 50/50.
    ResizePane {
        tab_id: u64,
        pane_id: u64,
        other_pane_id: u64,
        dir: crate::layout::Dir,
        position: Option<f32>,
    },
    /// Move `pane_id` into `other_pane_id`'s slot by swapping the two.
    SwapPanes {
        pane_id: u64,
        other_pane_id: u64,
    },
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
