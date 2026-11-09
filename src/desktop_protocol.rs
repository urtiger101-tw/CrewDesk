//! Portable, bounded CrewDesk grid transport. Terminal state comes only from the daemon.
//!
//! Add these DTOs under distinct AttachGrid/Grid tags; do not change legacy TUI framing.
//! A receiver commits only SnapshotEnd after validating the entire transaction. Callers
//! must disable pane-directed input while `TransactionAssembler::is_stale()` is true.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

pub const GRID_PROTOCOL: &str = "crewdesk-grid";
pub const MAX_FRAME_BYTES: u32 = 1024 * 1024;
pub const ACK_TIMEOUT: Duration = Duration::from_secs(10);
// Leave room for the enclosing legacy ServerMsg::Grid tag without depending on it.
const ENVELOPE_RESERVE: usize = 64;
const MAX_METADATA_BYTES: usize = 256;
const MAX_METADATA_ITEMS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridVersion {
    pub major: u16,
    pub minor: u16,
}

#[cfg(test)]
mod profile_wire_tests {
    use super::GridAction;

    #[test]
    fn profile_none_preserves_legacy_new_pane_and_tab_bytes() {
        for (action, legacy) in [
            (
                GridAction::NewPane {
                    pane_id: 3,
                    profile: None,
                },
                r#"{"type":"new_pane","pane_id":3}"#,
            ),
            (
                GridAction::NewTab {
                    workspace_id: 1,
                    profile: None,
                },
                r#"{"type":"new_tab","workspace_id":1}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&action).unwrap(), legacy);
            assert_eq!(serde_json::from_str::<GridAction>(legacy).unwrap(), action);
        }
        let action = GridAction::NewPane {
            pane_id: 3,
            profile: Some("work".into()),
        };
        let json = serde_json::to_string(&action).unwrap();
        assert!(json.contains("\"profile\":\"work\""));
        assert_eq!(serde_json::from_str::<GridAction>(&json).unwrap(), action);
    }
}

pub const GRID_VERSION: GridVersion = GridVersion { major: 1, minor: 0 };

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridLimits {
    pub frame_bytes: u32,
    pub pending_bytes: u32,
    pub staging_bytes: u32,
    pub max_cols: u16,
    pub max_rows: u16,
    pub max_panes: u16,
    pub max_cell_bytes: u16,
    pub max_text_bytes: u32,
    pub max_history_rows: u16,
}

impl Default for GridLimits {
    fn default() -> Self {
        Self {
            frame_bytes: MAX_FRAME_BYTES,
            pending_bytes: 8 * 1024 * 1024,
            staging_bytes: 32 * 1024 * 1024,
            max_cols: 512,
            max_rows: 256,
            max_panes: 16,
            max_cell_bytes: 256,
            max_text_bytes: 256 * 1024,
            max_history_rows: 256,
        }
    }
}

impl GridLimits {
    pub fn validate(&self) -> Result<(), GridError> {
        let hard = Self::default();
        if self.frame_bytes < 2048
            || self.frame_bytes > hard.frame_bytes
            || self.pending_bytes < self.frame_bytes
            || self.pending_bytes > hard.pending_bytes
            || self.staging_bytes < self.frame_bytes
            || self.staging_bytes > hard.staging_bytes
            || self.max_cols == 0
            || self.max_cols > hard.max_cols
            || self.max_rows == 0
            || self.max_rows > hard.max_rows
            || self.max_panes == 0
            || self.max_panes > hard.max_panes
            || self.max_cell_bytes == 0
            || self.max_cell_bytes > hard.max_cell_bytes
            || self.max_text_bytes == 0
            || self.max_text_bytes > hard.max_text_bytes
            || self.max_history_rows == 0
            || self.max_history_rows > hard.max_history_rows
        {
            return Err(GridError::LimitExceeded);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridHello {
    pub request_id: u64,
    pub protocol: String,
    pub versions: Vec<GridVersion>,
    pub required_capabilities: Vec<String>,
    pub optional_capabilities: Vec<String>,
    pub viewport: Viewport,
    pub workspace_id: Option<u64>,
    pub expected_daemon_epoch: Option<String>,
    pub create: bool,
    pub locale: String,
    pub theme: String,
    pub receive_limits: GridLimits,
}

impl Default for GridHello {
    fn default() -> Self {
        Self {
            request_id: 1,
            protocol: GRID_PROTOCOL.into(),
            versions: vec![GRID_VERSION],
            required_capabilities: vec!["full".into()],
            optional_capabilities: Vec::new(),
            viewport: Viewport { cols: 80, rows: 24 },
            workspace_id: None,
            expected_daemon_epoch: None,
            create: false,
            locale: "zh-TW".into(),
            theme: "dark".into(),
            receive_limits: GridLimits::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridWelcome {
    pub request_id: u64,
    pub protocol: String,
    pub version: GridVersion,
    pub daemon_epoch: String,
    pub client_id: u64,
    pub enabled_capabilities: Vec<String>,
    pub limits: GridLimits,
    pub terminal_engine: String,
    pub terminal_version: String,
    pub attributes: Vec<String>,
    pub modes: Vec<String>,
    pub focus_model: String,
    pub resize_policy: String,
}

/// Negotiate only capabilities the integration actually implements (W1 may be full-only).
pub fn negotiate(
    hello: &GridHello,
    daemon_epoch: &str,
    client_id: u64,
    supported_capabilities: &[&str],
) -> Result<GridWelcome, GridError> {
    hello.receive_limits.validate()?;
    bounded_string(daemon_epoch)?;
    if hello.protocol != GRID_PROTOCOL
        || hello.versions.is_empty()
        || hello.versions.len() > 16
        || !hello.versions.iter().any(|v| v.major == GRID_VERSION.major)
    {
        return Err(GridError::UnsupportedVersion);
    }
    if hello.create || hello.viewport.cols == 0 || hello.viewport.rows == 0 {
        return Err(GridError::InvalidRequest);
    }
    if hello
        .expected_daemon_epoch
        .as_deref()
        .is_some_and(|epoch| epoch != daemon_epoch)
    {
        return Err(GridError::WrongEpoch);
    }
    bounded_string(&hello.locale)?;
    bounded_string(&hello.theme)?;
    if hello.required_capabilities.len() + hello.optional_capabilities.len() > 32 {
        return Err(GridError::LimitExceeded);
    }
    let mut enabled = BTreeSet::new();
    for (required, capabilities) in [
        (true, &hello.required_capabilities),
        (false, &hello.optional_capabilities),
    ] {
        for capability in capabilities {
            bounded_string(capability)?;
            if supported_capabilities.contains(&capability.as_str()) {
                enabled.insert(capability.clone());
            } else if required {
                return Err(GridError::UnsupportedCapability);
            }
        }
    }
    Ok(GridWelcome {
        request_id: hello.request_id,
        protocol: GRID_PROTOCOL.into(),
        version: GRID_VERSION,
        daemon_epoch: daemon_epoch.into(),
        client_id,
        enabled_capabilities: enabled.into_iter().collect(),
        limits: hello.receive_limits.clone(),
        terminal_engine: "vt100".into(),
        terminal_version: "0.16.2".into(),
        attributes: ["bold", "dim", "italic", "underline", "inverse"]
            .map(str::to_owned)
            .to_vec(),
        modes: [
            "alternate_screen",
            "application_cursor",
            "application_keypad",
            "bracketed_paste",
            "mouse",
        ]
        .map(str::to_owned)
        .to_vec(),
        focus_model: "shared".into(),
        resize_policy: "last-explicit-foreground".into(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridAttrs {
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCell {
    pub text: String,
    /// Authoritative daemon width: 0 continuation, 1 narrow/blank, 2 wide leader.
    pub width: u8,
    pub fg: GridColor,
    pub bg: GridColor,
    pub attrs: GridAttrs,
}

impl Default for GridCell {
    fn default() -> Self {
        Self {
            text: String::new(),
            width: 1,
            fg: GridColor::Default,
            bg: GridColor::Default,
            attrs: GridAttrs::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridRow {
    pub row: u16,
    pub wrapped: bool,
    pub cells: Vec<GridCell>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    Block,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridCursor {
    pub row: u16,
    /// `cols` is allowed for vt100's deferred wrap; clamp only when painting.
    pub col: u16,
    pub visible: bool,
    /// Client policy; not a parsed DECSCUSR claim.
    pub shape: CursorShape,
    pub blink: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseProtocol {
    #[default]
    None,
    Press,
    PressRelease,
    ButtonMotion,
    AnyMotion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseEncoding {
    #[default]
    Default,
    Utf8,
    Sgr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridModes {
    pub alternate_screen: bool,
    pub application_cursor: bool,
    pub application_keypad: bool,
    pub bracketed_paste: bool,
    pub mouse_protocol: MouseProtocol,
    pub mouse_encoding: MouseEncoding,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryInfo {
    pub epoch: u64,
    pub available_rows: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneGrid {
    pub pane_id: u64,
    pub grid_epoch: u64,
    pub revision: u64,
    pub rows: u16,
    pub cols: u16,
    pub cursor: GridCursor,
    pub modes: GridModes,
    pub history: HistoryInfo,
    pub row_data: Vec<GridRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMeta {
    pub workspace_id: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabMeta {
    pub tab_id: u64,
    pub workspace_id: u64,
    pub title: String,
    /// Highest-urgency state across the tab, including hidden/zoomed panes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<PaneState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneState {
    Idle,
    Working,
    Blocked,
    Done,
    #[default]
    Unknown,
}

/// Bounded display metadata only; never a transcript, command, or launch plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneMeta {
    pub pane_id: u64,
    pub title: String,
    pub agent: Option<String>,
    pub state: PaneState,
    pub autofocus: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusState {
    pub autofocus: bool,
    pub composition_pane: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneRect {
    pub pane_id: u64,
    pub tab_id: u64,
    pub row: u16,
    pub col: u16,
    pub rows: u16,
    pub cols: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridFrame {
    pub daemon_epoch: String,
    pub view_revision: u64,
    pub viewport: Viewport,
    pub workspaces: Vec<WorkspaceMeta>,
    pub tabs: Vec<TabMeta>,
    #[serde(default)]
    pub pane_metadata: Vec<PaneMeta>,
    pub active_workspace: Option<u64>,
    pub active_tab: Option<u64>,
    pub active_pane: Option<u64>,
    pub focus: FocusState,
    pub layouts: Vec<PaneRect>,
    pub panes: Vec<PaneGrid>,
}

/// Cell-free metadata permits a bounded transaction declaration before allocation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneHeader {
    pub pane_id: u64,
    pub grid_epoch: u64,
    pub revision: u64,
    pub rows: u16,
    pub cols: u16,
    pub cursor: GridCursor,
    pub modes: GridModes,
    pub history: HistoryInfo,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameHeader {
    pub viewport: Viewport,
    pub workspaces: Vec<WorkspaceMeta>,
    pub tabs: Vec<TabMeta>,
    #[serde(default)]
    pub pane_metadata: Vec<PaneMeta>,
    pub active_workspace: Option<u64>,
    pub active_tab: Option<u64>,
    pub active_pane: Option<u64>,
    pub focus: FocusState,
    pub layouts: Vec<PaneRect>,
    pub panes: Vec<PaneHeader>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionKind {
    Full,
    Patch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotBegin {
    pub stream_id: u64,
    pub seq: u64,
    pub base_seq: Option<u64>,
    pub daemon_epoch: String,
    pub view_revision: u64,
    pub kind: TransactionKind,
    pub frame: FrameHeader,
    pub replaced_panes: Vec<u64>,
    pub removed_panes: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridSpan {
    pub pane_id: u64,
    pub row: u16,
    pub col: u16,
    pub wrapped: bool,
    pub cells: Vec<GridCell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotChunk {
    pub stream_id: u64,
    pub seq: u64,
    pub index: u32,
    pub spans: Vec<GridSpan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotEnd {
    pub stream_id: u64,
    pub seq: u64,
    pub chunks: u32,
    pub panes: u16,
    /// Number of transmitted cells, including all blank/continuation cells in fulls.
    pub cells: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridTarget {
    pub daemon_epoch: String,
    pub pane_id: u64,
    pub grid_epoch: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyModifiers {
    pub shift: bool,
    pub alt: bool,
    pub control: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKey {
    Character(char),
    Enter,
    Tab,
    BackTab,
    Backspace,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Insert,
    Delete,
    PageUp,
    PageDown,
    Function(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    None,
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerKind {
    Press,
    Release,
    Move,
}

/// Configured controls expose display metadata and local semantics, never command text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridControls {
    /// Optional ID of an existing configured forward-attention Core control.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attention: Option<String>,
    pub revision: u64,
    pub toolbar_visible: bool,
    pub toolbar_fkeys: bool,
    pub prefix: String,
    pub buttons: Vec<GridControl>,
    pub bindings: Vec<GridBinding>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridControl {
    pub id: String,
    pub key: String,
    pub label: String,
    pub label_zh_tw: String,
    pub action: GridControlAction,
    pub confirmation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridBinding {
    pub key: String,
    pub control: GridControl,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GridControlAction {
    Core,
    ToggleToolbar,
    SetToolbar {
        visible: bool,
    },
    Copy {
        page_up: bool,
    },
    Choose {
        windows_only: bool,
    },
    ToggleSidebar,
    Detach,
    /// GUI-local prompt prefilled with the current name; the result is sent as
    /// [`GridAction::RenameTab`] (window) or [`GridAction::RenameWorkspace`] (session).
    Rename {
        target: RenameTarget,
    },
    /// GUI-local overlay listing the effective bindings already present in
    /// [`GridControls::bindings`]; no daemon round trip.
    ListKeys,
    Unavailable {
        reason: String,
    },
}

/// What a configured rename command renames in the native client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenameTarget {
    /// `rename-window`: the tab that contains the target pane.
    Window,
    /// `rename-session`: the workspace that contains the target pane.
    Session,
}

impl GridControls {
    pub fn validate(&self) -> Result<(), GridError> {
        if self.revision == 0 || self.buttons.len() > 12 || self.bindings.len() > 256 {
            return Err(GridError::LimitExceeded);
        }
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for value in std::iter::once(self.prefix.as_str()).chain(
            self.buttons
                .iter()
                .chain(self.bindings.iter().map(|binding| &binding.control))
                .flat_map(|control| {
                    [
                        control.id.as_str(),
                        control.key.as_str(),
                        control.label.as_str(),
                        control.label_zh_tw.as_str(),
                    ]
                }),
        ) {
            bounded_string(value)?;
            if value.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            }) {
                return Err(GridError::InvalidRequest);
            }
        }
        for control in self
            .buttons
            .iter()
            .chain(self.bindings.iter().map(|binding| &binding.control))
        {
            if !ids.insert(&control.id) {
                return Err(GridError::InvalidRequest);
            }
            if let GridControlAction::Unavailable { reason } = &control.action {
                bounded_string(reason)?;
                if reason.chars().any(|c| {
                    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                }) {
                    return Err(GridError::InvalidRequest);
                }
            }
        }
        for (index, control) in self.buttons.iter().enumerate() {
            if control.key != format!("F{}", index + 1) {
                return Err(GridError::InvalidRequest);
            }
        }
        for binding in &self.bindings {
            if binding.key != binding.control.key || !keys.insert(&binding.key) {
                return Err(GridError::InvalidRequest);
            }
        }
        if let Some(id) = &self.next_attention
            && self
                .control(id)
                .is_none_or(|control| control.action != GridControlAction::Core)
        {
            return Err(GridError::InvalidRequest);
        }
        Ok(())
    }

    pub fn control(&self, id: &str) -> Option<&GridControl> {
        self.buttons
            .iter()
            .chain(self.bindings.iter().map(|binding| &binding.control))
            .find(|control| control.id == id)
    }
}

/// Explicit native actions. The daemon validates stable IDs and known layout
/// names before mutation; this contract accepts no arbitrary command or program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GridAction {
    NewPane {
        pane_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    NewTab {
        workspace_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
    },
    Layout {
        pane_id: u64,
        name: String,
    },
    SetAutoFocus {
        pane_id: u64,
        enabled: bool,
    },
    InvokeControl {
        revision: u64,
        id: String,
        pane_id: u64,
        confirmed: bool,
        input_seq: u64,
    },
    SetCopyBuffer {
        text: String,
    },
    /// Rename a tab by stable ID; `name` must pass [`validate_display_name`].
    RenameTab {
        tab_id: u64,
        name: String,
    },
    /// Rename a workspace by stable ID; `name` must pass [`validate_display_name`].
    RenameWorkspace {
        workspace_id: u64,
        name: String,
    },
    /// Close one pane of the viewer's workspace by stable ID. Closing kills the
    /// pane's process, so the daemon refuses it unless the user confirmed.
    ClosePane {
        pane_id: u64,
        confirmed: bool,
    },
    /// Close one tab of the viewer's workspace by stable ID and kill its panes. Like
    /// `ClosePane`, the daemon refuses it unless the user confirmed.
    CloseTab {
        tab_id: u64,
        confirmed: bool,
    },
    /// Set the boundary of the common split of two ordered panes (left/top first).
    /// `position` is an absolute layout-cell coordinate, not an accumulated delta;
    /// `None` restores the split's ratio to 0.5. The daemon validates both IDs,
    /// the axis, tab/workspace scope, finite coordinates and minimum sizes.
    ResizePane {
        tab_id: u64,
        pane_id: u64,
        other_pane_id: u64,
        dir: crate::layout::Dir,
        position: Option<f32>,
    },
    /// Swap two panes of the same tab (move a pane to another pane's slot). PTYs,
    /// buffers and agent identities move with their pane.
    SwapPanes {
        pane_id: u64,
        other_pane_id: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GridClientMessage {
    Ack {
        request_id: u64,
        stream_id: u64,
        applied_seq: u64,
    },
    Resync {
        request_id: u64,
        last_applied_seq: Option<u64>,
        reason: GridError,
    },
    TextCommit {
        request_id: u64,
        target: GridTarget,
        input_seq: u64,
        text: String,
    },
    Paste {
        request_id: u64,
        target: GridTarget,
        input_seq: u64,
        text: String,
    },
    Key {
        request_id: u64,
        target: GridTarget,
        input_seq: u64,
        key: TerminalKey,
        modifiers: KeyModifiers,
        repeat: bool,
    },
    Pointer {
        request_id: u64,
        target: GridTarget,
        input_seq: u64,
        row: u16,
        col: u16,
        button: PointerButton,
        kind: PointerKind,
        modifiers: KeyModifiers,
    },
    Composition {
        request_id: u64,
        target: GridTarget,
        active: bool,
    },
    SelectPane {
        request_id: u64,
        target: GridTarget,
    },
    SelectTab {
        request_id: u64,
        daemon_epoch: String,
        tab_id: u64,
    },
    SelectWorkspace {
        request_id: u64,
        daemon_epoch: String,
        workspace_id: u64,
    },
    ResizeViewport {
        request_id: u64,
        daemon_epoch: String,
        viewport: Viewport,
        foreground: bool,
    },
    SetScroll {
        request_id: u64,
        target: GridTarget,
        offset_from_live_rows: u32,
    },
    HistoryPage {
        request_id: u64,
        target: GridTarget,
        history_epoch: u64,
        offset_from_live_rows: u32,
        count: u16,
    },
    Action {
        request_id: u64,
        daemon_epoch: String,
        action: GridAction,
    },
    Resume {
        request_id: u64,
        daemon_epoch: String,
        session_key: String,
        activation_nonce: u64,
        new_tab: bool,
    },
    Detach {
        request_id: u64,
    },
    QuitAll {
        request_id: u64,
        expected_epoch: String,
        explicit_confirmation: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Delivered,
    Rejected,
    DeliveryUncertain,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridReply {
    pub request_id: u64,
    pub view_revision: u64,
    pub workspace_id: Option<u64>,
    pub pane_id: Option<u64>,
    pub status: DeliveryStatus,
    pub error: Option<GridError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub request_id: u64,
    pub pane_id: u64,
    pub grid_epoch: u64,
    pub history_epoch: u64,
    pub revision: u64,
    pub actual_offset: u32,
    pub available_rows: u32,
    pub cols: u16,
    pub rows: Vec<GridRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum GridServerMessage {
    Welcome(GridWelcome),
    Controls(GridControls),
    SnapshotBegin(SnapshotBegin),
    SnapshotChunk(SnapshotChunk),
    SnapshotEnd(SnapshotEnd),
    Reply(GridReply),
    HistoryPage(HistoryPage),
    ResyncRequired(GridError),
    /// Sent only to clients that enabled the `clipboard` capability.
    Clipboard(GridClipboard),
    /// Full child list; sent only to clients that enabled the `subagents` capability.
    Subagents(crate::subagent::Snapshot),
}

/// An app in a pane copied text with OSC 52. The daemon never writes the system
/// clipboard itself: the frontend writes it only while its window has focus and the
/// pane is on screen, as Windows Terminal does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridClipboard {
    pub pane_id: u64,
    pub text: String,
}

/// Diagnostics deliberately contain no terminal/session content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridError {
    UnsupportedVersion,
    UnsupportedCapability,
    LimitExceeded,
    InvalidRequest,
    InvalidGeometry,
    InvalidCell,
    InvalidWidePair,
    WrongEpoch,
    WrongSequence,
    WrongBase,
    MissingChunk,
    OverlappingSpan,
    HistoryChanged,
    StaleTarget,
    IncompleteTransaction,
    UnexpectedMessage,
    AwaitingAck,
    ResumeUnavailable,
    InputUnavailable,
    SpawnFailed,
}

impl fmt::Display for GridError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for GridError {}

fn bounded_string(value: &str) -> Result<(), GridError> {
    if value.is_empty() || value.len() > MAX_METADATA_BYTES {
        Err(GridError::LimitExceeded)
    } else {
        Ok(())
    }
}

/// Maximum bytes of a user-entered tab or workspace name.
pub const MAX_DISPLAY_NAME_BYTES: usize = 64;

/// Validate a user-entered tab/workspace name sent in a rename action.
/// Rejects empty or whitespace-only names, names over
/// [`MAX_DISPLAY_NAME_BYTES`], leading/trailing whitespace, control characters
/// and bidirectional override/isolate characters. Both the GUI (before sending)
/// and the daemon (before mutating) call this; the daemon is authoritative.
pub fn validate_display_name(name: &str) -> Result<(), GridError> {
    if name.trim().is_empty() || name.trim() != name {
        return Err(GridError::InvalidRequest);
    }
    if name.len() > MAX_DISPLAY_NAME_BYTES {
        return Err(GridError::LimitExceeded);
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err(GridError::InvalidRequest);
    }
    Ok(())
}

struct LimitedWriter {
    bytes: Vec<u8>,
    limit: usize,
    count: usize,
    retain: bool,
}

impl Write for LimitedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self
            .count
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limit)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "grid frame exceeds negotiated limit",
                )
            })?;
        if self.retain {
            self.bytes.extend_from_slice(bytes);
        }
        self.count = count;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encoded_size<T: Serialize>(value: &T, limit: usize) -> Result<usize, GridError> {
    let mut writer = LimitedWriter {
        bytes: Vec::new(),
        limit,
        count: 0,
        retain: false,
    };
    serde_json::to_writer(&mut writer, value).map_err(|_| GridError::LimitExceeded)?;
    Ok(writer.count)
}

/// Whether `value` serializes within one frame of `frame_bytes`, measured exactly as
/// [`write_frame`] measures it, so a message that passes never fails to be written.
pub fn fits_frame<T: Serialize>(value: &T, frame_bytes: u32) -> bool {
    encoded_size(value, frame_bytes.min(MAX_FRAME_BYTES) as usize).is_ok()
}

/// Length is checked before any allocation based on the untrusted header.
pub fn read_frame<T: DeserializeOwned>(reader: &mut dyn Read, frame_bytes: u32) -> io::Result<T> {
    let cap = frame_bytes.min(MAX_FRAME_BYTES);
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let size = u32::from_le_bytes(header);
    if size == 0 || size > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid grid frame length",
        ));
    }
    let mut bytes = vec![0; size as usize];
    reader.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

pub fn write_frame<T: Serialize>(
    writer: &mut dyn Write,
    value: &T,
    frame_bytes: u32,
) -> io::Result<()> {
    let mut data = LimitedWriter {
        bytes: Vec::new(),
        limit: frame_bytes.min(MAX_FRAME_BYTES) as usize,
        count: 0,
        retain: true,
    };
    serde_json::to_writer(&mut data, value).map_err(io::Error::other)?;
    writer.write_all(&(data.count as u32).to_le_bytes())?;
    writer.write_all(&data.bytes)?;
    writer.flush()
}

fn grid_color(color: vt100::Color) -> GridColor {
    match color {
        vt100::Color::Default => GridColor::Default,
        vt100::Color::Idx(i) => GridColor::Indexed(i),
        vt100::Color::Rgb(r, g, b) => GridColor::Rgb(r, g, b),
    }
}

fn screen_row(
    screen: &vt100::Screen,
    source_row: u16,
    row: u16,
    cols: u16,
) -> Result<GridRow, GridError> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    for col in 0..cols {
        let cell = screen
            .cell(source_row, col)
            .ok_or(GridError::InvalidGeometry)?;
        cells.push(GridCell {
            text: cell.contents().into(),
            width: if cell.is_wide_continuation() {
                0
            } else if cell.is_wide() {
                2
            } else {
                1
            },
            fg: grid_color(cell.fgcolor()),
            bg: grid_color(cell.bgcolor()),
            attrs: GridAttrs {
                bold: cell.bold(),
                dim: cell.dim(),
                italic: cell.italic(),
                underline: cell.underline(),
                inverse: cell.inverse(),
            },
        });
    }
    Ok(GridRow {
        row,
        wrapped: screen.row_wrapped(source_row),
        cells,
    })
}

/// Clone before changing scrollback; never mutate the shared TUI/copy offset.
pub fn pane_from_screen(
    pane_id: u64,
    grid_epoch: u64,
    revision: u64,
    history_epoch: u64,
    screen: &vt100::Screen,
) -> Result<PaneGrid, GridError> {
    let (rows, cols) = screen.size();
    validate_geometry(rows, cols, &GridLimits::default())?;
    let mut live = screen.clone();
    live.set_scrollback(usize::MAX);
    let available_rows = u32::try_from(live.scrollback()).map_err(|_| GridError::LimitExceeded)?;
    live.set_scrollback(0);
    let (row, col) = live.cursor_position();
    let pane = PaneGrid {
        pane_id,
        grid_epoch,
        revision,
        rows,
        cols,
        cursor: GridCursor {
            row,
            col,
            visible: !live.hide_cursor(),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: GridModes {
            alternate_screen: live.alternate_screen(),
            application_cursor: live.application_cursor(),
            application_keypad: live.application_keypad(),
            bracketed_paste: live.bracketed_paste(),
            mouse_protocol: match live.mouse_protocol_mode() {
                vt100::MouseProtocolMode::None => MouseProtocol::None,
                vt100::MouseProtocolMode::Press => MouseProtocol::Press,
                vt100::MouseProtocolMode::PressRelease => MouseProtocol::PressRelease,
                vt100::MouseProtocolMode::ButtonMotion => MouseProtocol::ButtonMotion,
                vt100::MouseProtocolMode::AnyMotion => MouseProtocol::AnyMotion,
            },
            mouse_encoding: match live.mouse_protocol_encoding() {
                vt100::MouseProtocolEncoding::Default => MouseEncoding::Default,
                vt100::MouseProtocolEncoding::Utf8 => MouseEncoding::Utf8,
                vt100::MouseProtocolEncoding::Sgr => MouseEncoding::Sgr,
            },
        },
        history: HistoryInfo {
            epoch: history_epoch,
            available_rows,
        },
        row_data: (0..rows)
            .map(|r| screen_row(&live, r, r, cols))
            .collect::<Result<_, _>>()?,
    };
    validate_pane(&pane, &GridLimits::default())?;
    Ok(pane)
}

/// A bounded independent history page; the caller checks the requested history epoch.
pub fn history_page_from_screen(
    request_id: u64,
    pane: &PaneGrid,
    screen: &vt100::Screen,
    offset: u32,
    count: u16,
    limits: &GridLimits,
) -> Result<HistoryPage, GridError> {
    if count == 0 || count > limits.max_history_rows || screen.size() != (pane.rows, pane.cols) {
        return Err(GridError::InvalidRequest);
    }
    let mut view = screen.clone();
    view.set_scrollback(usize::MAX);
    let available_rows = u32::try_from(view.scrollback()).map_err(|_| GridError::LimitExceeded)?;
    let actual_offset = offset.min(available_rows);
    let count = u32::from(count).min(actual_offset + u32::from(pane.rows));
    let mut rows = Vec::with_capacity(count as usize);
    for row in 0..count {
        let source_row = if row < actual_offset {
            view.set_scrollback((actual_offset - row) as usize);
            0
        } else {
            view.set_scrollback(0);
            (row - actual_offset) as u16
        };
        rows.push(screen_row(&view, source_row, row as u16, pane.cols)?);
    }
    let page = HistoryPage {
        request_id,
        pane_id: pane.pane_id,
        grid_epoch: pane.grid_epoch,
        history_epoch: pane.history.epoch,
        revision: pane.revision,
        actual_offset,
        available_rows,
        cols: pane.cols,
        rows,
    };
    // History pages are atomic; callers requesting a smaller page can retry on this limit.
    encoded_size(
        &GridServerMessage::HistoryPage(page.clone()),
        limits.frame_bytes as usize - ENVELOPE_RESERVE,
    )?;
    Ok(page)
}

fn validate_geometry(rows: u16, cols: u16, limits: &GridLimits) -> Result<(), GridError> {
    if rows == 0 || cols == 0 || rows > limits.max_rows || cols > limits.max_cols {
        Err(GridError::InvalidGeometry)
    } else {
        Ok(())
    }
}

fn validate_cells(cells: &[GridCell], limits: &GridLimits) -> Result<(), GridError> {
    let mut continuation = false;
    for cell in cells {
        if cell.text.len() > usize::from(limits.max_cell_bytes) || cell.width > 2 {
            return Err(GridError::InvalidCell);
        }
        if continuation {
            if cell.width != 0 || !cell.text.is_empty() {
                return Err(GridError::InvalidWidePair);
            }
            continuation = false;
        } else if cell.width == 0 {
            return Err(GridError::InvalidWidePair);
        } else if cell.width == 2 {
            if cell.text.is_empty() {
                return Err(GridError::InvalidWidePair);
            }
            continuation = true;
        }
    }
    if continuation {
        Err(GridError::InvalidWidePair)
    } else {
        Ok(())
    }
}

fn validate_pane(pane: &PaneGrid, limits: &GridLimits) -> Result<(), GridError> {
    validate_geometry(pane.rows, pane.cols, limits)?;
    if pane.cursor.row >= pane.rows
        || pane.cursor.col > pane.cols
        || pane.row_data.len() != usize::from(pane.rows)
    {
        return Err(GridError::InvalidGeometry);
    }
    for (index, row) in pane.row_data.iter().enumerate() {
        if usize::from(row.row) != index || row.cells.len() != usize::from(pane.cols) {
            return Err(GridError::InvalidGeometry);
        }
        validate_cells(&row.cells, limits)?;
    }
    Ok(())
}

impl GridFrame {
    pub fn validate(&self, limits: &GridLimits) -> Result<(), GridError> {
        limits.validate()?;
        let header = self.header();
        validate_header(&header, limits)?;
        bounded_string(&self.daemon_epoch)?;
        for pane in &self.panes {
            validate_pane(pane, limits)?;
        }
        frame_memory(&header)?
            .checked_add(encoded_size(self, limits.staging_bytes as usize)?)
            .filter(|size| *size <= limits.staging_bytes as usize)
            .ok_or(GridError::LimitExceeded)?;
        Ok(())
    }

    fn header(&self) -> FrameHeader {
        FrameHeader {
            viewport: self.viewport,
            workspaces: self.workspaces.clone(),
            tabs: self.tabs.clone(),
            pane_metadata: self.pane_metadata.clone(),
            active_workspace: self.active_workspace,
            active_tab: self.active_tab,
            active_pane: self.active_pane,
            focus: self.focus,
            layouts: self.layouts.clone(),
            panes: self
                .panes
                .iter()
                .map(|p| PaneHeader {
                    pane_id: p.pane_id,
                    grid_epoch: p.grid_epoch,
                    revision: p.revision,
                    rows: p.rows,
                    cols: p.cols,
                    cursor: p.cursor,
                    modes: p.modes,
                    history: p.history,
                })
                .collect(),
        }
    }
}

fn validate_header(header: &FrameHeader, limits: &GridLimits) -> Result<(), GridError> {
    if header.viewport.rows == 0
        || header.viewport.cols == 0
        || header.panes.len() > usize::from(limits.max_panes)
        || header.workspaces.len() > MAX_METADATA_ITEMS
        || header.tabs.len() > MAX_METADATA_ITEMS
        || header.pane_metadata.len() > usize::from(limits.max_panes)
        || header.layouts.len() > usize::from(limits.max_panes)
    {
        return Err(GridError::LimitExceeded);
    }
    let mut workspace_ids = BTreeSet::new();
    for workspace in &header.workspaces {
        bounded_string(&workspace.name)?;
        if !workspace_ids.insert(workspace.workspace_id) {
            return Err(GridError::InvalidRequest);
        }
    }
    let mut tab_ids = BTreeSet::new();
    for tab in &header.tabs {
        bounded_string(&tab.title)?;
        if !workspace_ids.contains(&tab.workspace_id) || !tab_ids.insert(tab.tab_id) {
            return Err(GridError::InvalidRequest);
        }
    }
    let mut pane_ids = BTreeSet::new();
    for pane in &header.panes {
        validate_geometry(pane.rows, pane.cols, limits)?;
        if pane.cursor.row >= pane.rows
            || pane.cursor.col > pane.cols
            || !pane_ids.insert(pane.pane_id)
        {
            return Err(GridError::InvalidGeometry);
        }
    }
    let mut metadata_ids = BTreeSet::new();
    for metadata in &header.pane_metadata {
        if metadata.title.len() > MAX_METADATA_BYTES
            || metadata
                .agent
                .as_ref()
                .is_some_and(|agent| agent.len() > MAX_METADATA_BYTES)
        {
            return Err(GridError::LimitExceeded);
        }
        if metadata.title.chars().any(char::is_control)
            || metadata
                .agent
                .as_ref()
                .is_some_and(|agent| agent.is_empty() || agent.chars().any(char::is_control))
            || !metadata_ids.insert(metadata.pane_id)
        {
            return Err(GridError::InvalidRequest);
        }
        if !pane_ids.contains(&metadata.pane_id) {
            return Err(GridError::StaleTarget);
        }
    }
    let mut layout_ids = BTreeSet::new();
    for rect in &header.layouts {
        let pane = header
            .panes
            .iter()
            .find(|p| p.pane_id == rect.pane_id)
            .ok_or(GridError::InvalidGeometry)?;
        if !pane_ids.contains(&rect.pane_id)
            || !tab_ids.contains(&rect.tab_id)
            || !layout_ids.insert(rect.pane_id)
            || rect.rows != pane.rows
            || rect.cols != pane.cols
            || u32::from(rect.row) + u32::from(rect.rows) > u32::from(header.viewport.rows)
            || u32::from(rect.col) + u32::from(rect.cols) > u32::from(header.viewport.cols)
        {
            return Err(GridError::InvalidGeometry);
        }
    }
    if layout_ids != pane_ids {
        return Err(GridError::InvalidGeometry);
    }
    for (index, rect) in header.layouts.iter().enumerate() {
        if header.layouts[index + 1..].iter().any(|other| {
            other.tab_id == rect.tab_id
                && u32::from(rect.row) < u32::from(other.row) + u32::from(other.rows)
                && u32::from(other.row) < u32::from(rect.row) + u32::from(rect.rows)
                && u32::from(rect.col) < u32::from(other.col) + u32::from(other.cols)
                && u32::from(other.col) < u32::from(rect.col) + u32::from(rect.cols)
        }) {
            return Err(GridError::InvalidGeometry);
        }
    }
    if header
        .active_workspace
        .is_some_and(|id| !workspace_ids.contains(&id))
        || header.active_tab.is_some_and(|id| !tab_ids.contains(&id))
        || header.active_pane.is_some_and(|id| !pane_ids.contains(&id))
        || header
            .focus
            .composition_pane
            .is_some_and(|id| !pane_ids.contains(&id))
    {
        return Err(GridError::StaleTarget);
    }
    Ok(())
}

// Include actual in-memory cells/coverage plus wire bytes, rather than treating
// compact empty-cell JSON as the full cost of a staged cloned frame.
fn frame_memory(header: &FrameHeader) -> Result<usize, GridError> {
    // Begin retains its declaration while Frame owns a separate metadata copy.
    let mut bytes = std::mem::size_of::<GridFrame>()
        + std::mem::size_of::<SnapshotBegin>()
        + header.layouts.len() * std::mem::size_of::<PaneRect>() * 2
        + header.panes.len()
            * (std::mem::size_of::<PaneGrid>() + std::mem::size_of::<PaneHeader>() + 16);
    for workspace in &header.workspaces {
        bytes = bytes
            .checked_add((std::mem::size_of::<WorkspaceMeta>() + workspace.name.len()) * 2)
            .ok_or(GridError::LimitExceeded)?;
    }
    for tab in &header.tabs {
        bytes = bytes
            .checked_add((std::mem::size_of::<TabMeta>() + tab.title.len()) * 2)
            .ok_or(GridError::LimitExceeded)?;
    }
    for metadata in &header.pane_metadata {
        bytes = bytes
            .checked_add(
                (std::mem::size_of::<PaneMeta>()
                    + metadata.title.len()
                    + metadata.agent.as_ref().map_or(0, String::len))
                    * 2,
            )
            .ok_or(GridError::LimitExceeded)?;
    }
    for pane in &header.panes {
        let cells = usize::from(pane.rows) * usize::from(pane.cols);
        bytes = bytes
            .checked_add(cells * (std::mem::size_of::<GridCell>() + 1))
            .and_then(|n| {
                n.checked_add(usize::from(pane.rows) * (std::mem::size_of::<GridRow>() + 2))
            })
            .ok_or(GridError::LimitExceeded)?;
    }
    Ok(bytes)
}

#[derive(Clone, Debug)]
pub struct DisplayTransaction {
    pub stream_id: u64,
    pub seq: u64,
    pub messages: Vec<GridServerMessage>,
    pub wire_bytes: usize,
}

pub fn full_transaction(
    frame: &GridFrame,
    stream_id: u64,
    seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    if seq != 1 || stream_id == 0 {
        return Err(GridError::WrongSequence);
    }
    frame.validate(limits)?;
    let spans = frame
        .panes
        .iter()
        .flat_map(|pane| {
            pane.row_data.iter().map(move |row| GridSpan {
                pane_id: pane.pane_id,
                row: row.row,
                col: 0,
                wrapped: row.wrapped,
                cells: row.cells.clone(),
            })
        })
        .collect();
    transaction_messages(
        SnapshotBegin {
            stream_id,
            seq,
            base_seq: None,
            daemon_epoch: frame.daemon_epoch.clone(),
            view_revision: frame.view_revision,
            kind: TransactionKind::Full,
            frame: frame.header(),
            replaced_panes: frame.panes.iter().map(|p| p.pane_id).collect(),
            removed_panes: Vec::new(),
        },
        spans,
        None,
        limits,
    )
}

/// Diff only against the acknowledged baseline; a changed epoch/size is a full pane replacement.
pub fn patch_transaction(
    previous: &GridFrame,
    next: &GridFrame,
    stream_id: u64,
    seq: u64,
    base_seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    previous.validate(limits)?;
    next.validate(limits)?;
    if stream_id == 0 || base_seq.checked_add(1) != Some(seq) {
        return Err(GridError::WrongSequence);
    }
    if previous.daemon_epoch != next.daemon_epoch {
        return Err(GridError::WrongEpoch);
    }
    if next.view_revision < previous.view_revision {
        return Err(GridError::WrongSequence);
    }
    let mut spans = Vec::new();
    let mut replaced_panes = Vec::new();
    for pane in &next.panes {
        let old = previous
            .panes
            .iter()
            .find(|old| old.pane_id == pane.pane_id);
        let replacement = old.is_none_or(|old| {
            old.grid_epoch != pane.grid_epoch || old.rows != pane.rows || old.cols != pane.cols
        });
        if replacement {
            replaced_panes.push(pane.pane_id);
        }
        if let Some(old) = old
            && (pane.revision < old.revision
                || ((old.rows != pane.rows
                    || old.cols != pane.cols
                    || old.modes.alternate_screen != pane.modes.alternate_screen)
                    && old.grid_epoch == pane.grid_epoch))
        {
            return Err(GridError::WrongEpoch);
        }
        for row in &pane.row_data {
            if replacement {
                spans.push(GridSpan {
                    pane_id: pane.pane_id,
                    row: row.row,
                    col: 0,
                    wrapped: row.wrapped,
                    cells: row.cells.clone(),
                });
                continue;
            }
            let old_row = &old.ok_or(GridError::InvalidRequest)?.row_data[usize::from(row.row)];
            let first = row
                .cells
                .iter()
                .zip(&old_row.cells)
                .position(|(a, b)| a != b);
            if let Some(mut start) = first {
                let mut end = row
                    .cells
                    .iter()
                    .zip(&old_row.cells)
                    .rposition(|(a, b)| a != b)
                    .unwrap_or(start)
                    + 1;
                if row.cells[start].width == 0 || old_row.cells[start].width == 0 {
                    start -= 1;
                }
                if row.cells[end - 1].width == 2 || old_row.cells[end - 1].width == 2 {
                    end += 1;
                }
                spans.push(GridSpan {
                    pane_id: pane.pane_id,
                    row: row.row,
                    col: start as u16,
                    wrapped: row.wrapped,
                    cells: row.cells[start..end].to_vec(),
                });
            } else if row.wrapped != old_row.wrapped {
                spans.push(GridSpan {
                    pane_id: pane.pane_id,
                    row: row.row,
                    col: 0,
                    wrapped: row.wrapped,
                    cells: Vec::new(),
                });
            }
        }
    }
    let removed_panes = previous
        .panes
        .iter()
        .filter(|old| !next.panes.iter().any(|p| p.pane_id == old.pane_id))
        .map(|p| p.pane_id)
        .collect();
    transaction_messages(
        SnapshotBegin {
            stream_id,
            seq,
            base_seq: Some(base_seq),
            daemon_epoch: next.daemon_epoch.clone(),
            view_revision: next.view_revision,
            kind: TransactionKind::Patch,
            frame: next.header(),
            replaced_panes,
            removed_panes,
        },
        spans,
        Some(previous),
        limits,
    )
}

fn transaction_messages(
    begin: SnapshotBegin,
    spans: Vec<GridSpan>,
    previous: Option<&GridFrame>,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    let budget = limits.frame_bytes as usize - ENVELOPE_RESERVE;
    let mut messages = vec![GridServerMessage::SnapshotBegin(begin.clone())];
    let mut wire_bytes = encoded_size(&messages[0], budget)? + ENVELOPE_RESERVE + 4;
    let mut chunk = SnapshotChunk {
        stream_id: begin.stream_id,
        seq: begin.seq,
        index: 0,
        spans: Vec::new(),
    };
    let mut cells = 0u64;
    // Split a large row at whole-wide-pair boundaries; never assume it fits a frame.
    let mut pending: std::collections::VecDeque<GridSpan> = spans.into();
    while let Some(span) = pending.pop_front() {
        chunk.spans.push(span);
        if encoded_size(&GridServerMessage::SnapshotChunk(chunk.clone()), budget).is_err() {
            let mut span = chunk.spans.pop().ok_or(GridError::InvalidRequest)?;
            if !chunk.spans.is_empty() {
                wire_bytes +=
                    encoded_size(&GridServerMessage::SnapshotChunk(chunk.clone()), budget)?
                        + ENVELOPE_RESERVE
                        + 4;
                messages.push(GridServerMessage::SnapshotChunk(chunk.clone()));
                chunk.index = chunk.index.checked_add(1).ok_or(GridError::LimitExceeded)?;
                chunk.spans.clear();
                pending.push_front(span);
            } else {
                let mut middle = span.cells.len() / 2;
                let old_row = previous
                    .and_then(|frame| frame.panes.iter().find(|p| p.pane_id == span.pane_id))
                    .filter(|_| !begin.replaced_panes.contains(&span.pane_id))
                    .map(|p| &p.row_data[usize::from(span.row)]);
                while middle > 0
                    && (span.cells[middle].width == 0
                        || old_row.is_some_and(|row| {
                            row.cells[usize::from(span.col) + middle].width == 0
                        }))
                {
                    middle -= 1;
                }
                if middle == 0 {
                    return Err(GridError::LimitExceeded);
                }
                let right = span.cells.split_off(middle);
                let tail = GridSpan {
                    pane_id: span.pane_id,
                    row: span.row,
                    col: span.col + middle as u16,
                    wrapped: span.wrapped,
                    cells: right,
                };
                pending.push_front(tail);
                pending.push_front(span);
            }
        } else {
            cells += chunk
                .spans
                .last()
                .ok_or(GridError::InvalidRequest)?
                .cells
                .len() as u64;
        }
        if wire_bytes > limits.pending_bytes as usize || wire_bytes > limits.staging_bytes as usize
        {
            return Err(GridError::LimitExceeded);
        }
    }
    if !chunk.spans.is_empty() {
        wire_bytes += encoded_size(&GridServerMessage::SnapshotChunk(chunk.clone()), budget)?
            + ENVELOPE_RESERVE
            + 4;
        messages.push(GridServerMessage::SnapshotChunk(chunk));
    }
    let chunks = u32::try_from(messages.len() - 1).map_err(|_| GridError::LimitExceeded)?;
    let end = GridServerMessage::SnapshotEnd(SnapshotEnd {
        stream_id: begin.stream_id,
        seq: begin.seq,
        chunks,
        panes: begin.frame.panes.len() as u16,
        cells,
    });
    wire_bytes += encoded_size(&end, budget)? + ENVELOPE_RESERVE + 4;
    if wire_bytes > limits.pending_bytes as usize || wire_bytes > limits.staging_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    messages.push(end);
    Ok(DisplayTransaction {
        stream_id: begin.stream_id,
        seq: begin.seq,
        messages,
        wire_bytes,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedFrame {
    pub stream_id: u64,
    pub seq: u64,
    pub frame: GridFrame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedTransaction {
    pub stream_id: u64,
    pub seq: u64,
}

struct StagedPane {
    seen: Vec<bool>,
    wraps: Vec<Option<bool>>,
    replacement: bool,
}
struct StagedTransaction {
    begin: SnapshotBegin,
    frame: GridFrame,
    coverage: Vec<StagedPane>,
    next_chunk: u32,
    cells: u64,
    bytes: usize,
}

pub struct TransactionAssembler {
    daemon_epoch: String,
    limits: GridLimits,
    current: Option<AppliedFrame>,
    staged: Option<StagedTransaction>,
    stale: bool,
}

impl TransactionAssembler {
    pub fn new(daemon_epoch: String, limits: GridLimits) -> Result<Self, GridError> {
        bounded_string(&daemon_epoch)?;
        limits.validate()?;
        Ok(Self {
            daemon_epoch,
            limits,
            current: None,
            staged: None,
            stale: true,
        })
    }
    pub fn current(&self) -> Option<&AppliedFrame> {
        self.current.as_ref()
    }
    pub fn is_stale(&self) -> bool {
        self.stale
    }
    pub fn finish_eof(&mut self) -> Result<(), GridError> {
        self.staged = None;
        self.stale = true;
        Err(GridError::IncompleteTransaction)
    }
    pub fn resync_request(&self, request_id: u64, reason: GridError) -> GridClientMessage {
        GridClientMessage::Resync {
            request_id,
            last_applied_seq: self.current.as_ref().map(|f| f.seq),
            reason,
        }
    }

    pub fn push(
        &mut self,
        message: GridServerMessage,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let result = self.push_inner(message);
        if result.is_err() {
            self.staged = None;
            self.stale = true;
        }
        result
    }

    fn push_inner(
        &mut self,
        message: GridServerMessage,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let incoming_bytes = encoded_size(
            &message,
            self.limits.frame_bytes as usize - ENVELOPE_RESERVE,
        )?;
        match message {
            GridServerMessage::SnapshotBegin(begin) => {
                if self.staged.is_some() {
                    return Err(GridError::IncompleteTransaction);
                }
                if begin.daemon_epoch != self.daemon_epoch {
                    return Err(GridError::WrongEpoch);
                }
                validate_header(&begin.frame, &self.limits)?;
                let replacement: BTreeSet<_> = begin.replaced_panes.iter().copied().collect();
                let removed: BTreeSet<_> = begin.removed_panes.iter().copied().collect();
                let pane_ids: BTreeSet<_> = begin.frame.panes.iter().map(|p| p.pane_id).collect();
                if replacement.len() != begin.replaced_panes.len()
                    || removed.len() != begin.removed_panes.len()
                    || !replacement.is_subset(&pane_ids)
                    || !removed.is_disjoint(&pane_ids)
                {
                    return Err(GridError::InvalidRequest);
                }
                match begin.kind {
                    TransactionKind::Full => {
                        if begin.base_seq.is_some()
                            || begin.seq != 1
                            || begin.stream_id == 0
                            || replacement != pane_ids
                            || !removed.is_empty()
                            || self
                                .current
                                .as_ref()
                                .is_some_and(|f| f.stream_id == begin.stream_id)
                        {
                            return Err(GridError::WrongSequence);
                        }
                    }
                    TransactionKind::Patch => {
                        let old = self
                            .current
                            .as_ref()
                            .filter(|_| !self.stale)
                            .ok_or(GridError::WrongBase)?;
                        if begin.stream_id != old.stream_id || begin.base_seq != Some(old.seq) {
                            return Err(GridError::WrongBase);
                        }
                        if old.seq.checked_add(1) != Some(begin.seq)
                            || begin.view_revision < old.frame.view_revision
                        {
                            return Err(GridError::WrongSequence);
                        }
                        let expected_removed: BTreeSet<_> = old
                            .frame
                            .panes
                            .iter()
                            .filter(|p| !pane_ids.contains(&p.pane_id))
                            .map(|p| p.pane_id)
                            .collect();
                        if expected_removed != removed {
                            return Err(GridError::InvalidRequest);
                        }
                    }
                }
                let memory = frame_memory(&begin.frame)?;
                let old_wire = if begin.kind == TransactionKind::Patch {
                    self.current
                        .as_ref()
                        .map(|f| encoded_size(&f.frame, self.limits.staging_bytes as usize))
                        .transpose()?
                        .unwrap_or(0)
                } else {
                    0
                };
                let bytes = memory
                    .checked_add(old_wire)
                    .and_then(|n| n.checked_add(incoming_bytes))
                    .filter(|n| *n <= self.limits.staging_bytes as usize)
                    .ok_or(GridError::LimitExceeded)?;
                let mut panes = Vec::with_capacity(begin.frame.panes.len());
                let mut coverage = Vec::with_capacity(begin.frame.panes.len());
                for header in &begin.frame.panes {
                    let old = self
                        .current
                        .as_ref()
                        .and_then(|f| f.frame.panes.iter().find(|p| p.pane_id == header.pane_id));
                    let replacing = replacement.contains(&header.pane_id);
                    if begin.kind == TransactionKind::Patch {
                        if let Some(old) = old {
                            if header.revision < old.revision
                                || ((!replacing || old.grid_epoch == header.grid_epoch)
                                    && (old.rows != header.rows || old.cols != header.cols))
                                || (!replacing && old.grid_epoch != header.grid_epoch)
                                || (old.grid_epoch == header.grid_epoch
                                    && old.modes.alternate_screen != header.modes.alternate_screen)
                            {
                                return Err(GridError::WrongEpoch);
                            }
                        } else if !replacing {
                            return Err(GridError::WrongEpoch);
                        }
                    }
                    let row_data = if replacing {
                        (0..header.rows)
                            .map(|row| GridRow {
                                row,
                                wrapped: false,
                                cells: vec![GridCell::default(); usize::from(header.cols)],
                            })
                            .collect()
                    } else {
                        old.ok_or(GridError::WrongBase)?.row_data.clone()
                    };
                    panes.push(PaneGrid {
                        pane_id: header.pane_id,
                        grid_epoch: header.grid_epoch,
                        revision: header.revision,
                        rows: header.rows,
                        cols: header.cols,
                        cursor: header.cursor,
                        modes: header.modes,
                        history: header.history,
                        row_data,
                    });
                    coverage.push(StagedPane {
                        seen: vec![false; usize::from(header.rows) * usize::from(header.cols)],
                        wraps: vec![None; usize::from(header.rows)],
                        replacement: replacing,
                    });
                }
                let header = &begin.frame;
                let frame = GridFrame {
                    daemon_epoch: begin.daemon_epoch.clone(),
                    view_revision: begin.view_revision,
                    viewport: header.viewport,
                    workspaces: header.workspaces.clone(),
                    tabs: header.tabs.clone(),
                    pane_metadata: header.pane_metadata.clone(),
                    active_workspace: header.active_workspace,
                    active_tab: header.active_tab,
                    active_pane: header.active_pane,
                    focus: header.focus,
                    layouts: header.layouts.clone(),
                    panes,
                };
                self.staged = Some(StagedTransaction {
                    begin,
                    frame,
                    coverage,
                    next_chunk: 0,
                    cells: 0,
                    bytes,
                });
                Ok(None)
            }
            GridServerMessage::SnapshotChunk(chunk) => {
                let stage = self.staged.as_mut().ok_or(GridError::UnexpectedMessage)?;
                if chunk.stream_id != stage.begin.stream_id || chunk.seq != stage.begin.seq {
                    return Err(GridError::WrongSequence);
                }
                if chunk.index != stage.next_chunk || chunk.spans.is_empty() {
                    return Err(GridError::MissingChunk);
                }
                stage.bytes = stage
                    .bytes
                    .checked_add(incoming_bytes)
                    .filter(|n| *n <= self.limits.staging_bytes as usize)
                    .ok_or(GridError::LimitExceeded)?;
                for span in chunk.spans {
                    let pane_index = stage
                        .frame
                        .panes
                        .iter()
                        .position(|p| p.pane_id == span.pane_id)
                        .ok_or(GridError::StaleTarget)?;
                    let pane = &mut stage.frame.panes[pane_index];
                    let coverage = &mut stage.coverage[pane_index];
                    let start = usize::from(span.col);
                    let end = start
                        .checked_add(span.cells.len())
                        .ok_or(GridError::InvalidGeometry)?;
                    if span.row >= pane.rows
                        || start >= usize::from(pane.cols)
                        || end > usize::from(pane.cols)
                        || (span.cells.is_empty() && (span.col != 0 || coverage.replacement))
                    {
                        return Err(GridError::InvalidGeometry);
                    }
                    validate_cells(&span.cells, &self.limits)?;
                    let row = &mut pane.row_data[usize::from(span.row)];
                    let row_base = usize::from(span.row) * usize::from(pane.cols);
                    if coverage.seen[row_base + start..row_base + end]
                        .iter()
                        .any(|seen| *seen)
                    {
                        return Err(GridError::OverlappingSpan);
                    }
                    if !coverage.replacement
                        && !span.cells.is_empty()
                        && (row.cells[start].width == 0 || row.cells[end - 1].width == 2)
                    {
                        return Err(GridError::InvalidWidePair);
                    }
                    let wrap = &mut coverage.wraps[usize::from(span.row)];
                    if wrap.is_some_and(|value| value != span.wrapped) {
                        return Err(GridError::OverlappingSpan);
                    }
                    *wrap = Some(span.wrapped);
                    row.wrapped = span.wrapped;
                    stage.cells += span.cells.len() as u64;
                    row.cells[start..end].clone_from_slice(&span.cells);
                    coverage.seen[row_base + start..row_base + end].fill(true);
                }
                stage.next_chunk = stage
                    .next_chunk
                    .checked_add(1)
                    .ok_or(GridError::LimitExceeded)?;
                Ok(None)
            }
            GridServerMessage::SnapshotEnd(end) => {
                let stage = self.staged.take().ok_or(GridError::UnexpectedMessage)?;
                if stage
                    .bytes
                    .checked_add(incoming_bytes)
                    .is_none_or(|bytes| bytes > self.limits.staging_bytes as usize)
                {
                    return Err(GridError::LimitExceeded);
                }
                if end.stream_id != stage.begin.stream_id || end.seq != stage.begin.seq {
                    return Err(GridError::WrongSequence);
                }
                if end.chunks != stage.next_chunk
                    || end.cells != stage.cells
                    || usize::from(end.panes) != stage.frame.panes.len()
                {
                    return Err(GridError::MissingChunk);
                }
                for coverage in &stage.coverage {
                    if coverage.replacement
                        && (coverage.seen.iter().any(|seen| !seen)
                            || coverage.wraps.iter().any(Option::is_none))
                    {
                        return Err(GridError::MissingChunk);
                    }
                }
                for pane in &stage.frame.panes {
                    validate_pane(pane, &self.limits)?;
                }
                let applied = AppliedTransaction {
                    stream_id: end.stream_id,
                    seq: end.seq,
                };
                self.current = Some(AppliedFrame {
                    stream_id: end.stream_id,
                    seq: end.seq,
                    frame: stage.frame,
                });
                self.stale = false;
                Ok(Some(applied))
            }
            GridServerMessage::ResyncRequired(reason) => Err(reason),
            _ => Err(GridError::UnexpectedMessage),
        }
    }
}

/// One in-flight display transaction. Dirty marks coalesce while waiting; no diff chain.
/// Keep the acknowledged frame outside this helper; advance it only after a valid ACK.
pub struct DisplayOutbox {
    limits: GridLimits,
    pending: Option<(DisplayTransaction, Instant)>,
    dirty: bool,
}

impl DisplayOutbox {
    pub fn new(limits: GridLimits) -> Result<Self, GridError> {
        limits.validate()?;
        Ok(Self {
            limits,
            pending: None,
            dirty: false,
        })
    }
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
    pub fn offer(
        &mut self,
        transaction: DisplayTransaction,
        now: Instant,
    ) -> Result<bool, GridError> {
        if self.pending.is_some() {
            self.dirty = true;
            return Ok(false);
        }
        if transaction.wire_bytes > self.limits.pending_bytes as usize {
            return Err(GridError::LimitExceeded);
        }
        self.pending = Some((transaction, now));
        self.dirty = false;
        Ok(true)
    }
    pub fn pending(&self) -> Option<&DisplayTransaction> {
        self.pending.as_ref().map(|(tx, _)| tx)
    }
    pub fn timed_out(&self, now: Instant) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, sent)| now.saturating_duration_since(*sent) >= ACK_TIMEOUT)
    }
    /// Returns whether a newer capture is needed. Invalid ACKs leave the pending frame intact.
    pub fn acknowledge(&mut self, stream_id: u64, seq: u64) -> Result<bool, GridError> {
        let (tx, _) = self.pending.as_ref().ok_or(GridError::WrongSequence)?;
        if tx.stream_id != stream_id || tx.seq != seq {
            return Err(GridError::WrongSequence);
        }
        self.pending = None;
        Ok(std::mem::take(&mut self.dirty))
    }
    pub fn discard_for_resync(&mut self) {
        self.pending = None;
        self.dirty = true;
    }
}

pub fn committed_text_bytes(text: &str, limits: &GridLimits) -> Result<Vec<u8>, GridError> {
    if text.len() > limits.max_text_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    Ok(text.as_bytes().to_vec())
}

pub fn paste_bytes(
    text: &str,
    bracketed_paste: bool,
    limits: &GridLimits,
) -> Result<Vec<u8>, GridError> {
    if text.len() > limits.max_text_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    Ok(if bracketed_paste {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    })
}

#[derive(Default)]
pub struct InputSequence {
    last: u64,
}

impl InputSequence {
    /// Invoke after target validation and before the checked write. Even uncertain
    /// delivery consumes the sequence; reconnect never replays it automatically.
    pub fn accept(&mut self, seq: u64) -> Result<(), GridError> {
        if seq <= self.last {
            return Err(GridError::WrongSequence);
        }
        self.last = seq;
        Ok(())
    }
}

/// Inclusive cell selection within one acknowledged pane/page. Wide halves expand
/// to their complete pair; only VT wrapped rows join without a newline.
pub fn selection_text(
    pane: &PaneGrid,
    anchor: (u16, u16),
    focus: (u16, u16),
) -> Result<String, GridError> {
    let (start, end) = if anchor <= focus {
        (anchor, focus)
    } else {
        (focus, anchor)
    };
    if end.0 >= pane.rows || start.1 >= pane.cols || end.1 >= pane.cols {
        return Err(GridError::InvalidGeometry);
    }
    let mut text = String::new();
    for row_index in start.0..=end.0 {
        let row = &pane.row_data[usize::from(row_index)];
        let mut left = if row_index == start.0 {
            usize::from(start.1)
        } else {
            0
        };
        let mut right = if row_index == end.0 {
            usize::from(end.1) + 1
        } else {
            usize::from(pane.cols)
        };
        if row.cells[left].width == 0 {
            left -= 1;
        }
        if row.cells[right - 1].width == 2 {
            right += 1;
        }
        for cell in &row.cells[left..right] {
            if cell.width != 0 {
                if cell.text.is_empty() {
                    text.push(' ');
                } else {
                    text.push_str(&cell.text);
                }
            }
        }
        if row_index != end.0 && !row.wrapped {
            text.push('\n');
        }
    }
    Ok(text)
}

/// Same xterm key policy as the retained CLI encoder, with a portable named enum.
pub fn key_bytes(
    key: TerminalKey,
    modifiers: KeyModifiers,
    app_cursor: bool,
) -> Result<Vec<u8>, GridError> {
    let modnum = 1
        + u8::from(modifiers.shift)
        + 2 * u8::from(modifiers.alt)
        + 4 * u8::from(modifiers.control);
    let mut alt_prefix = modifiers.alt;
    let bytes = match key {
        TerminalKey::Character(c) => {
            if modifiers.control {
                match c.to_ascii_lowercase() {
                    'a'..='z' => vec![c.to_ascii_lowercase() as u8 - b'a' + 1],
                    '@' | ' ' | '2' => vec![0],
                    '[' | '3' => vec![27],
                    '\\' | '4' => vec![28],
                    ']' | '5' => vec![29],
                    '^' | '6' => vec![30],
                    '_' | '7' | '/' | '-' => vec![31],
                    '8' | '?' => vec![127],
                    _ => c.to_string().into_bytes(),
                }
            } else {
                c.to_string().into_bytes()
            }
        }
        TerminalKey::Enter => vec![b'\r'],
        TerminalKey::Tab => vec![b'\t'],
        TerminalKey::BackTab => b"\x1b[Z".to_vec(),
        TerminalKey::Backspace => vec![if modifiers.control { 8 } else { 127 }],
        TerminalKey::Escape => vec![27],
        TerminalKey::Up
        | TerminalKey::Down
        | TerminalKey::Left
        | TerminalKey::Right
        | TerminalKey::Home
        | TerminalKey::End => {
            alt_prefix = false;
            let end = match key {
                TerminalKey::Up => 'A',
                TerminalKey::Down => 'B',
                TerminalKey::Right => 'C',
                TerminalKey::Left => 'D',
                TerminalKey::Home => 'H',
                _ => 'F',
            };
            if modnum > 1 {
                format!("\x1b[1;{modnum}{end}").into_bytes()
            } else if app_cursor {
                format!("\x1bO{end}").into_bytes()
            } else {
                format!("\x1b[{end}").into_bytes()
            }
        }
        TerminalKey::Function(1..=4) => {
            alt_prefix = false;
            let TerminalKey::Function(n) = key else {
                unreachable!()
            };
            let end = char::from(b'P' + n - 1);
            if modnum > 1 {
                format!("\x1b[1;{modnum}{end}").into_bytes()
            } else {
                format!("\x1bO{end}").into_bytes()
            }
        }
        TerminalKey::Function(0 | 13..=255) => return Err(GridError::InvalidRequest),
        _ => {
            alt_prefix = false;
            let n = match key {
                TerminalKey::Insert => 2,
                TerminalKey::Delete => 3,
                TerminalKey::PageUp => 5,
                TerminalKey::PageDown => 6,
                TerminalKey::Function(n) => [15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)],
                _ => unreachable!(),
            };
            if modnum > 1 {
                format!("\x1b[{n};{modnum}~").into_bytes()
            } else {
                format!("\x1b[{n}~").into_bytes()
            }
        }
    };
    if alt_prefix {
        let mut result = vec![27];
        result.extend(bytes);
        Ok(result)
    } else {
        Ok(bytes)
    }
}

/// Encode an already target/geometry-checked pane event using its current modes.
/// No-button movement is meaningful only in AnyMotion; unsupported event kinds
/// produce no bytes. Coordinates that the legacy encoding cannot represent reject.
/// Policy follows https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h3-Mouse-Tracking.
pub fn pointer_bytes(
    row: u16,
    col: u16,
    button: PointerButton,
    kind: PointerKind,
    modifiers: KeyModifiers,
    modes: &GridModes,
) -> Result<Vec<u8>, GridError> {
    let wheel = matches!(button, PointerButton::WheelUp | PointerButton::WheelDown);
    if (button == PointerButton::None && kind != PointerKind::Move)
        || (wheel && kind == PointerKind::Move)
    {
        return Err(GridError::InvalidRequest);
    }
    if modes.mouse_protocol == MouseProtocol::None
        || (wheel && kind == PointerKind::Release)
        || (kind == PointerKind::Release && modes.mouse_protocol == MouseProtocol::Press)
        || (kind == PointerKind::Move
            && matches!(
                modes.mouse_protocol,
                MouseProtocol::Press | MouseProtocol::PressRelease
            ))
        || (kind == PointerKind::Move
            && button == PointerButton::None
            && modes.mouse_protocol == MouseProtocol::ButtonMotion)
    {
        return Ok(Vec::new());
    }
    let mut code = match button {
        PointerButton::Left => 0u32,
        PointerButton::Middle => 1,
        PointerButton::Right => 2,
        PointerButton::None => 3,
        PointerButton::WheelUp => 64,
        PointerButton::WheelDown => 65,
    };
    let modifiers = if modes.mouse_protocol == MouseProtocol::Press {
        0
    } else {
        4 * u32::from(modifiers.shift)
            + 8 * u32::from(modifiers.alt)
            + 16 * u32::from(modifiers.control)
    };
    code += modifiers;
    if kind == PointerKind::Move {
        code += 32;
    }
    let x = u32::from(col) + 1;
    let y = u32::from(row) + 1;
    if modes.mouse_encoding == MouseEncoding::Sgr {
        let final_byte = if kind == PointerKind::Release {
            'm'
        } else {
            'M'
        };
        return Ok(format!("\x1b[<{code};{x};{y}{final_byte}").into_bytes());
    }
    if kind == PointerKind::Release {
        code = 3 + modifiers;
    }
    let maximum = if modes.mouse_encoding == MouseEncoding::Utf8 {
        2015
    } else {
        223
    };
    if x > maximum || y > maximum {
        return Err(GridError::InvalidGeometry);
    }
    let mut output = b"\x1b[M".to_vec();
    for value in [code + 32, x + 32, y + 32] {
        if modes.mouse_encoding == MouseEncoding::Utf8 {
            let value = char::from_u32(value).ok_or(GridError::InvalidGeometry)?;
            let mut bytes = [0; 4];
            output.extend_from_slice(value.encode_utf8(&mut bytes).as_bytes());
        } else {
            output.push(value as u8);
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(rows: u16, cols: u16, bytes: &[u8]) -> GridFrame {
        let mut parser = vt100::Parser::new(rows, cols, 100);
        parser.process(bytes);
        GridFrame {
            daemon_epoch: "synthetic-daemon".into(),
            view_revision: 1,
            viewport: Viewport { rows, cols },
            workspaces: vec![WorkspaceMeta {
                workspace_id: 1,
                name: "合成工作區".into(),
            }],
            tabs: vec![TabMeta {
                state: None,
                tab_id: 2,
                workspace_id: 1,
                title: "synthetic tab".into(),
            }],
            pane_metadata: Vec::new(),
            active_workspace: Some(1),
            active_tab: Some(2),
            active_pane: Some(3),
            focus: FocusState::default(),
            layouts: vec![PaneRect {
                pane_id: 3,
                tab_id: 2,
                row: 0,
                col: 0,
                rows,
                cols,
            }],
            panes: vec![pane_from_screen(3, 1, 1, 1, parser.screen()).unwrap()],
        }
    }

    #[test]
    fn status_metadata_is_additive_and_attention_control_must_exist() {
        let mut tab: TabMeta =
            serde_json::from_value(serde_json::json!({"tab_id":2,"workspace_id":1,"title":"old"}))
                .unwrap();
        assert_eq!(tab.state, None);
        tab.state = Some(PaneState::Blocked);
        assert_eq!(serde_json::to_value(tab).unwrap()["state"], "blocked");
        let mut model: GridControls = serde_json::from_value(serde_json::json!({
            "revision":1,"toolbar_visible":true,"toolbar_fkeys":false,"prefix":"C-b",
            "buttons":[],"bindings":[{"key":"a","control":{"id":"binding:0","key":"a","label":"a","label_zh_tw":"a","action":{"type":"core"},"confirmation":false}}]
        })).unwrap();
        assert_eq!(model.next_attention, None);
        model.next_attention = Some("missing".into());
        assert_eq!(model.validate(), Err(GridError::InvalidRequest));
        model.next_attention = Some("binding:0".into());
        assert_eq!(model.validate(), Ok(()));
        assert_eq!(
            serde_json::to_value(&model).unwrap()["bindings"][0]["control"]["action"]["type"],
            "core"
        );
    }

    #[test]
    fn rename_and_list_keys_contract_wire_shape() {
        let rename = GridControlAction::Rename {
            target: RenameTarget::Session,
        };
        assert_eq!(
            serde_json::to_value(&rename).unwrap(),
            serde_json::json!({"type": "rename", "target": "session"})
        );
        assert_eq!(
            serde_json::to_value(GridControlAction::ListKeys).unwrap(),
            serde_json::json!({"type": "list_keys"})
        );
        let action = GridAction::RenameTab {
            tab_id: 7,
            name: "build".into(),
        };
        let value = serde_json::to_value(&action).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"type": "rename_tab", "tab_id": 7, "name": "build"})
        );
        assert_eq!(serde_json::from_value::<GridAction>(value).unwrap(), action);
        assert_eq!(
            serde_json::to_value(GridAction::RenameWorkspace {
                workspace_id: 2,
                name: "主工作區".into()
            })
            .unwrap(),
            serde_json::json!({"type": "rename_workspace", "workspace_id": 2, "name": "主工作區"})
        );
    }

    #[test]
    fn display_names_are_trimmed_bounded_and_free_of_controls() {
        assert_eq!(validate_display_name("build"), Ok(()));
        assert_eq!(validate_display_name("主工作區 2"), Ok(()));
        assert_eq!(
            validate_display_name(&"a".repeat(MAX_DISPLAY_NAME_BYTES)),
            Ok(())
        );
        assert_eq!(
            validate_display_name(&"a".repeat(MAX_DISPLAY_NAME_BYTES + 1)),
            Err(GridError::LimitExceeded)
        );
        for bad in [
            "",
            "   ",
            " lead",
            "trail ",
            "a\u{7}b",
            "a\nb",
            "a\u{202e}b",
            "a\u{2066}b",
        ] {
            assert_eq!(
                validate_display_name(bad),
                Err(GridError::InvalidRequest),
                "{bad:?}"
            );
        }
    }

    fn apply(
        cache: &mut TransactionAssembler,
        transaction: &DisplayTransaction,
    ) -> AppliedTransaction {
        let mut applied = None;
        for message in &transaction.messages {
            // Exercise real length-prefixed JSON, not only in-memory DTO cloning.
            let mut wire = Vec::new();
            write_frame(&mut wire, message, cache.limits.frame_bytes).unwrap();
            let decoded: GridServerMessage =
                read_frame(&mut &wire[..], cache.limits.frame_bytes).unwrap();
            let result = cache.push(decoded).unwrap();
            assert!(applied.is_none(), "a transaction may commit only once");
            if result.is_some() {
                applied = result;
            }
        }
        applied.unwrap()
    }

    fn cache_with(frame: &GridFrame, limits: &GridLimits) -> TransactionAssembler {
        let mut cache =
            TransactionAssembler::new(frame.daemon_epoch.clone(), limits.clone()).unwrap();
        apply(&mut cache, &full_transaction(frame, 10, 1, limits).unwrap());
        cache
    }

    #[test]
    fn negotiate_rejects_versions_required_capabilities_and_legacy_create() {
        let mut hello = GridHello {
            optional_capabilities: vec!["future_optional".into(), "input".into()],
            ..Default::default()
        };
        let welcome = negotiate(&hello, "synthetic-daemon", 7, &["full", "input"]).unwrap();
        assert_eq!(welcome.enabled_capabilities, ["full", "input"]);
        assert_eq!(welcome.version, GRID_VERSION);
        hello.required_capabilities.push("future_required".into());
        assert_eq!(
            negotiate(&hello, "synthetic-daemon", 7, &["full"]),
            Err(GridError::UnsupportedCapability)
        );
        hello.versions = vec![GridVersion { major: 2, minor: 0 }];
        assert_eq!(
            negotiate(&hello, "synthetic-daemon", 7, &["full"]),
            Err(GridError::UnsupportedVersion)
        );
        hello.versions = vec![GRID_VERSION];
        hello.create = true;
        assert_eq!(
            negotiate(&hello, "synthetic-daemon", 7, &["full"]),
            Err(GridError::InvalidRequest)
        );
    }

    #[test]
    fn header_cap_is_checked_before_body_read_and_writer_does_not_emit_partial_frames() {
        struct HeaderOnly {
            reads: usize,
        }
        impl Read for HeaderOnly {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                self.reads += 1;
                assert_eq!(self.reads, 1, "oversized header must not read its body");
                bytes.copy_from_slice(&(MAX_FRAME_BYTES + 1).to_le_bytes());
                Ok(4)
            }
        }
        let mut reader = HeaderOnly { reads: 0 };
        assert_eq!(
            read_frame::<GridHello>(&mut reader, MAX_FRAME_BYTES)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(reader.reads, 1);
        let mut output = Vec::new();
        assert!(write_frame(&mut output, &"oversize", 2).is_err());
        assert!(output.is_empty());
        let mut short = 100u32.to_le_bytes().to_vec();
        short.extend_from_slice(b"{}");
        assert_eq!(
            read_frame::<GridHello>(&mut &short[..], MAX_FRAME_BYTES)
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn cjk_combining_all_retained_attributes_modes_wrap_and_cursor_roundtrip() {
        let bytes = "\x1b[1;3;4;7;38;5;196;48;2;1;2;3m中e\u{301}\x1b[2mD\x1b[0m\x1b[?1h\x1b=\x1b[?2004h\x1b[?1003h\x1b[?1006h\x1b[?25l";
        let original = frame(3, 8, bytes.as_bytes());
        let pane = &original.panes[0];
        assert_eq!(pane.row_data[0].cells[0].text, "中");
        assert_eq!(pane.row_data[0].cells[0].width, 2);
        assert_eq!(pane.row_data[0].cells[1].width, 0);
        assert_eq!(pane.row_data[0].cells[2].text, "e\u{301}");
        assert!(pane.row_data[0].cells[0].attrs.bold);
        assert!(pane.row_data[0].cells[0].attrs.italic);
        assert!(pane.row_data[0].cells[0].attrs.underline);
        assert!(pane.row_data[0].cells[0].attrs.inverse);
        assert!(pane.row_data[0].cells[3].attrs.dim);
        assert_eq!(pane.row_data[0].cells[0].fg, GridColor::Indexed(196));
        assert_eq!(pane.row_data[0].cells[0].bg, GridColor::Rgb(1, 2, 3));
        assert!(!pane.cursor.visible);
        assert!(
            pane.modes.application_cursor
                && pane.modes.application_keypad
                && pane.modes.bracketed_paste
        );
        assert_eq!(pane.modes.mouse_protocol, MouseProtocol::AnyMotion);
        assert_eq!(pane.modes.mouse_encoding, MouseEncoding::Sgr);
        let cache = cache_with(&original, &GridLimits::default());
        assert_eq!(&cache.current().unwrap().frame, &original);
        let wrap = frame(2, 4, b"ABCDE");
        assert!(wrap.panes[0].row_data[0].wrapped);
        assert_eq!(wrap.panes[0].cursor.row, 1);
        assert_eq!(frame(1, 4, b"ABCD").panes[0].cursor.col, 4);
    }

    #[test]
    fn bounded_chunks_include_every_blank_cell_and_commit_only_on_end() {
        let limits = GridLimits {
            frame_bytes: 2048,
            ..GridLimits::default()
        };
        let original = frame(4, 40, "中e\u{301}".as_bytes());
        let tx = full_transaction(&original, 1, 1, &limits).unwrap();
        assert!(tx.messages.len() > 4);
        assert!(tx.wire_bytes <= limits.pending_bytes as usize);
        let mut cache =
            TransactionAssembler::new(original.daemon_epoch.clone(), limits.clone()).unwrap();
        for message in &tx.messages[..tx.messages.len() - 1] {
            assert!(encoded_size(message, limits.frame_bytes as usize - ENVELOPE_RESERVE).is_ok());
            assert_eq!(cache.push(message.clone()).unwrap(), None);
            assert!(cache.current().is_none());
        }
        assert!(
            cache
                .push(tx.messages.last().unwrap().clone())
                .unwrap()
                .is_some()
        );
        assert_eq!(&cache.current().unwrap().frame, &original);
    }

    #[test]
    fn maximum_width_row_and_escaped_text_are_chunked_below_one_mib() {
        let mut original = frame(2, 512, b"");
        for row in &mut original.panes[0].row_data {
            for cell in &mut row.cells {
                cell.text = "\u{0001}".repeat(256);
            }
        }
        let limits = GridLimits::default();
        let tx = full_transaction(&original, 1, 1, &limits).unwrap();
        assert!(tx.messages.len() >= 4);
        for message in &tx.messages {
            assert!(encoded_size(message, MAX_FRAME_BYTES as usize - ENVELOPE_RESERVE).is_ok());
        }
        let mut cache = TransactionAssembler::new(original.daemon_epoch.clone(), limits).unwrap();
        apply(&mut cache, &tx);
        assert_eq!(&cache.current().unwrap().frame, &original);
    }

    #[test]
    fn patch_includes_old_and_new_wide_halves_and_cursor_only_changes() {
        let limits = GridLimits::default();
        let original = frame(2, 8, "中abc".as_bytes());
        let mut next = frame(2, 8, b"XYabc");
        next.view_revision = 2;
        next.panes[0].revision = 2;
        let mut cache = cache_with(&original, &limits);
        let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
        apply(&mut cache, &tx);
        assert_eq!(&cache.current().unwrap().frame, &next);
        let mut cursor_only = next.clone();
        cursor_only.view_revision = 3;
        cursor_only.panes[0].revision = 3;
        cursor_only.panes[0].cursor.col = 0;
        let tx = patch_transaction(&next, &cursor_only, 10, 3, 2, &limits).unwrap();
        assert_eq!(tx.messages.len(), 2);
        apply(&mut cache, &tx);
        assert_eq!(&cache.current().unwrap().frame, &cursor_only);
    }

    #[test]
    fn missing_reordered_repeated_bad_base_and_wrong_epoch_retain_frame_then_resync() {
        let limits = GridLimits {
            frame_bytes: 2048,
            ..GridLimits::default()
        };
        let original = frame(4, 32, b"original");
        let mut next = original.clone();
        next.view_revision = 2;
        next.panes[0].revision = 2;
        for row in &mut next.panes[0].row_data {
            for cell in &mut row.cells {
                cell.text = "changed".into();
            }
        }
        let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
        let chunk_indices: Vec<_> = tx
            .messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| matches!(m, GridServerMessage::SnapshotChunk(_)).then_some(i))
            .collect();
        assert!(chunk_indices.len() > 1);
        for case in 0..6 {
            let mut messages = tx.messages.clone();
            match case {
                0 => {
                    messages.remove(chunk_indices[0]);
                }
                1 => messages.swap(chunk_indices[0], chunk_indices[1]),
                2 => messages.insert(chunk_indices[0] + 1, messages[chunk_indices[0]].clone()),
                3 => {
                    if let GridServerMessage::SnapshotBegin(begin) = &mut messages[0] {
                        begin.base_seq = Some(99);
                    }
                }
                4 => {
                    if let GridServerMessage::SnapshotBegin(begin) = &mut messages[0] {
                        begin.daemon_epoch = "other-daemon".into();
                    }
                }
                _ => {
                    if let GridServerMessage::SnapshotBegin(begin) = &mut messages[0] {
                        begin.frame.panes[0].grid_epoch += 1;
                    }
                }
            }
            let mut cache = cache_with(&original, &limits);
            let failure = messages
                .into_iter()
                .find_map(|message| cache.push(message).err());
            assert!(failure.is_some(), "case {case}");
            assert!(cache.is_stale());
            assert_eq!(&cache.current().unwrap().frame, &original);
            apply(
                &mut cache,
                &full_transaction(&next, 11, 1, &limits).unwrap(),
            );
            assert!(!cache.is_stale());
            assert_eq!(&cache.current().unwrap().frame, &next);
        }
    }

    #[test]
    fn eof_partial_wide_pair_and_overlap_never_apply() {
        let limits = GridLimits::default();
        let original = frame(2, 8, "中abc".as_bytes());
        let mut next = frame(2, 8, b"XYabc");
        next.view_revision = 2;
        next.panes[0].revision = 2;
        let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
        for case in 0..3 {
            let mut cache = cache_with(&original, &limits);
            cache.push(tx.messages[0].clone()).unwrap();
            if case == 0 {
                assert_eq!(cache.finish_eof(), Err(GridError::IncompleteTransaction));
            } else {
                let GridServerMessage::SnapshotChunk(mut chunk) = tx.messages[1].clone() else {
                    panic!("expected chunk");
                };
                if case == 1 {
                    chunk.spans[0].col = 1;
                    chunk.spans[0].cells = vec![GridCell {
                        text: "X".into(),
                        ..GridCell::default()
                    }];
                    assert_eq!(
                        cache.push(GridServerMessage::SnapshotChunk(chunk)),
                        Err(GridError::InvalidWidePair)
                    );
                } else {
                    chunk.spans.push(chunk.spans[0].clone());
                    assert_eq!(
                        cache.push(GridServerMessage::SnapshotChunk(chunk)),
                        Err(GridError::OverlappingSpan)
                    );
                }
            }
            assert!(cache.is_stale());
            assert_eq!(&cache.current().unwrap().frame, &original);
        }
    }

    #[test]
    fn geometry_and_alternate_screen_require_new_grid_epoch_and_full_pane() {
        let limits = GridLimits::default();
        let original = frame(2, 8, b"old");
        let mut resized = frame(2, 6, b"new");
        resized.view_revision = 2;
        resized.panes[0].revision = 2;
        assert!(matches!(
            patch_transaction(&original, &resized, 10, 2, 1, &limits),
            Err(GridError::WrongEpoch)
        ));
        resized.panes[0].grid_epoch = 2;
        let tx = patch_transaction(&original, &resized, 10, 2, 1, &limits).unwrap();
        let mut cache = cache_with(&original, &limits);
        apply(&mut cache, &tx);
        assert_eq!(&cache.current().unwrap().frame, &resized);
        let mut alternate = resized.clone();
        alternate.panes[0].modes.alternate_screen = true;
        assert!(matches!(
            patch_transaction(&resized, &alternate, 10, 3, 2, &limits),
            Err(GridError::WrongEpoch)
        ));
    }

    #[test]
    fn staging_cap_is_checked_from_header_before_geometry_allocation() {
        let limits = GridLimits {
            frame_bytes: 2048,
            pending_bytes: 8192,
            staging_bytes: 4096,
            ..GridLimits::default()
        };
        let original = frame(1, 1, b"x");
        let mut cache = cache_with(&original, &limits);
        let large = frame(16, 32, b"synthetic");
        let tx = full_transaction(&large, 11, 1, &GridLimits::default()).unwrap();
        assert_eq!(
            cache.push(tx.messages[0].clone()),
            Err(GridError::LimitExceeded)
        );
        assert_eq!(&cache.current().unwrap().frame, &original);
    }

    #[test]
    fn one_unacknowledged_transaction_coalesces_dirty_and_has_deadline() {
        let limits = GridLimits::default();
        let original = frame(2, 8, b"synthetic");
        let tx = full_transaction(&original, 1, 1, &limits).unwrap();
        let now = Instant::now();
        let mut outbox = DisplayOutbox::new(limits).unwrap();
        assert!(outbox.offer(tx.clone(), now).unwrap());
        assert!(!outbox.offer(tx, now).unwrap());
        assert_eq!(outbox.acknowledge(2, 1), Err(GridError::WrongSequence));
        assert!(outbox.pending().is_some());
        assert!(!outbox.timed_out(now + Duration::from_secs(9)));
        assert!(outbox.timed_out(now + ACK_TIMEOUT));
        assert!(outbox.acknowledge(1, 1).unwrap());
        assert!(outbox.pending().is_none());
    }

    #[test]
    fn history_export_does_not_change_shared_offset_and_discloses_retention_limit() {
        let mut parser = vt100::Parser::new(2, 8, 20);
        parser.process(b"one\r\ntwo\r\nthree\r\nfour");
        parser.screen_mut().set_scrollback(1);
        let pane = pane_from_screen(3, 1, 4, 5, parser.screen()).unwrap();
        assert_eq!(parser.screen().scrollback(), 1);
        assert!(pane.history.available_rows > 0);
        let page =
            history_page_from_screen(1, &pane, parser.screen(), 2, 3, &GridLimits::default())
                .unwrap();
        assert_eq!(parser.screen().scrollback(), 1);
        assert_eq!(page.rows[0].cells[0].text, "o");
        assert_eq!(page.history_epoch, 5);
        let cluster = format!("e{}", "\u{301}".repeat(30));
        let mut long = vt100::Parser::new(1, 8, 0);
        long.process(cluster.as_bytes());
        let exported = pane_from_screen(3, 1, 1, 1, long.screen()).unwrap();
        assert_eq!(
            exported.row_data[0].cells[0].text,
            long.screen().cell(0, 0).unwrap().contents()
        );
        assert!(exported.row_data[0].cells[0].text.len() < cluster.len());
        assert!(exported.row_data[0].cells[0].text.len() <= 22);
    }

    #[test]
    fn selection_expands_wide_pairs_preserves_combining_and_uses_vt_wrap() {
        let original = frame(2, 4, "中e\u{301}AB".as_bytes());
        let pane = &original.panes[0];
        assert_eq!(selection_text(pane, (0, 1), (0, 1)).unwrap(), "中");
        assert_eq!(
            selection_text(pane, (0, 0), (1, 0)).unwrap(),
            "中e\u{301}AB"
        );
        let hard = frame(2, 4, b"a\r\nb");
        assert_eq!(
            selection_text(&hard.panes[0], (0, 0), (1, 0)).unwrap(),
            "a   \nb"
        );
    }

    #[test]
    fn exact_commit_paste_key_and_input_sequence_semantics() {
        let limits = GridLimits::default();
        let committed = "注音中e\u{301}\n";
        assert_eq!(
            committed_text_bytes(committed, &limits).unwrap(),
            committed.as_bytes()
        );
        assert_eq!(
            paste_bytes("a\r\nb\nc", true, &limits).unwrap(),
            b"\x1b[200~a\rb\rc\x1b[201~"
        );
        assert_eq!(
            key_bytes(TerminalKey::Up, KeyModifiers::default(), true).unwrap(),
            b"\x1bOA"
        );
        assert_eq!(
            key_bytes(
                TerminalKey::Left,
                KeyModifiers {
                    control: true,
                    ..KeyModifiers::default()
                },
                false
            )
            .unwrap(),
            b"\x1b[1;5D"
        );
        assert_eq!(
            key_bytes(TerminalKey::Character('中'), KeyModifiers::default(), false).unwrap(),
            "中".as_bytes()
        );
        assert_eq!(
            key_bytes(TerminalKey::Function(13), KeyModifiers::default(), false),
            Err(GridError::InvalidRequest)
        );
        let mut sequence = InputSequence::default();
        sequence.accept(1).unwrap();
        assert_eq!(sequence.accept(1), Err(GridError::WrongSequence));
        sequence.accept(3).unwrap();
        assert_eq!(sequence.accept(2), Err(GridError::WrongSequence));
        assert_eq!(
            committed_text_bytes(&"x".repeat(limits.max_text_bytes as usize + 1), &limits),
            Err(GridError::LimitExceeded)
        );
    }

    #[test]
    fn pointer_any_motion_without_button_and_encoding_boundaries() {
        let mut modes = GridModes {
            mouse_protocol: MouseProtocol::AnyMotion,
            mouse_encoding: MouseEncoding::Sgr,
            ..GridModes::default()
        };
        assert_eq!(
            pointer_bytes(
                2,
                4,
                PointerButton::None,
                PointerKind::Move,
                KeyModifiers::default(),
                &modes
            )
            .unwrap(),
            b"\x1b[<35;5;3M"
        );
        assert_eq!(
            pointer_bytes(
                2,
                4,
                PointerButton::Left,
                PointerKind::Release,
                KeyModifiers::default(),
                &modes
            )
            .unwrap(),
            b"\x1b[<0;5;3m"
        );
        assert_eq!(
            pointer_bytes(
                2,
                4,
                PointerButton::None,
                PointerKind::Press,
                KeyModifiers::default(),
                &modes
            ),
            Err(GridError::InvalidRequest)
        );
        modes.mouse_protocol = MouseProtocol::ButtonMotion;
        assert!(
            pointer_bytes(
                2,
                4,
                PointerButton::None,
                PointerKind::Move,
                KeyModifiers::default(),
                &modes
            )
            .unwrap()
            .is_empty()
        );
        modes.mouse_encoding = MouseEncoding::Default;
        assert_eq!(
            pointer_bytes(
                2,
                222,
                PointerButton::Left,
                PointerKind::Press,
                KeyModifiers::default(),
                &modes
            )
            .unwrap(),
            vec![27, b'[', b'M', 32, 255, 35]
        );
        assert_eq!(
            pointer_bytes(
                2,
                223,
                PointerButton::Left,
                PointerKind::Press,
                KeyModifiers::default(),
                &modes
            ),
            Err(GridError::InvalidGeometry)
        );
        modes.mouse_encoding = MouseEncoding::Utf8;
        let utf8 = pointer_bytes(
            2,
            223,
            PointerButton::Left,
            PointerKind::Press,
            KeyModifiers::default(),
            &modes,
        )
        .unwrap();
        assert_eq!(&utf8[..4], b"\x1b[M ");
        assert_eq!(std::str::from_utf8(&utf8[4..]).unwrap(), "\u{100}#");
    }

    #[test]
    fn pane_metadata_defaults_and_full_patch_commit_atomically() {
        let limits = GridLimits::default();
        let mut original = frame(2, 8, b"synthetic");
        let mut old_frame_json = serde_json::to_value(&original).unwrap();
        old_frame_json
            .as_object_mut()
            .unwrap()
            .remove("pane_metadata");
        let decoded: GridFrame = serde_json::from_value(old_frame_json).unwrap();
        assert!(decoded.pane_metadata.is_empty());
        let mut old_header_json = serde_json::to_value(original.header()).unwrap();
        old_header_json
            .as_object_mut()
            .unwrap()
            .remove("pane_metadata");
        let decoded: FrameHeader = serde_json::from_value(old_header_json).unwrap();
        assert!(decoded.pane_metadata.is_empty());

        original.pane_metadata = vec![PaneMeta {
            pane_id: 3,
            title: "合成代理".into(),
            agent: Some("codex".into()),
            state: PaneState::Working,
            autofocus: true,
        }];
        let mut cache = cache_with(&original, &limits);
        assert_eq!(&cache.current().unwrap().frame, &original);
        let mut next = original.clone();
        next.view_revision += 1;
        next.pane_metadata[0].state = PaneState::Done;
        next.pane_metadata[0].autofocus = false;
        let tx = patch_transaction(&original, &next, 10, 2, 1, &limits).unwrap();
        assert_eq!(
            tx.messages.len(),
            2,
            "metadata-only patch needs no cell chunk"
        );
        assert_eq!(cache.push(tx.messages[0].clone()).unwrap(), None);
        assert_eq!(&cache.current().unwrap().frame, &original);
        assert!(cache.push(tx.messages[1].clone()).unwrap().is_some());
        assert_eq!(&cache.current().unwrap().frame, &next);

        for (state, expected) in [
            (PaneState::Idle, "idle"),
            (PaneState::Working, "working"),
            (PaneState::Blocked, "blocked"),
            (PaneState::Done, "done"),
            (PaneState::Unknown, "unknown"),
        ] {
            assert_eq!(
                serde_json::to_value(state).unwrap(),
                serde_json::Value::String(expected.into())
            );
        }
    }

    #[test]
    fn invalid_pane_metadata_rejects_at_header_and_retains_previous_frame() {
        let limits = GridLimits::default();
        let original = frame(2, 8, b"synthetic");
        let metadata = PaneMeta {
            pane_id: 3,
            title: "合成代理".into(),
            agent: Some("claude".into()),
            state: PaneState::Unknown,
            autofocus: false,
        };
        for (case, expected) in [
            (0, GridError::LimitExceeded),
            (1, GridError::InvalidRequest),
            (2, GridError::InvalidRequest),
            (3, GridError::InvalidRequest),
            (4, GridError::StaleTarget),
            (5, GridError::InvalidRequest),
            (6, GridError::LimitExceeded),
            (7, GridError::LimitExceeded),
        ] {
            let mut invalid = original.clone();
            invalid.pane_metadata = vec![metadata.clone()];
            match case {
                0 => invalid.pane_metadata[0].title = "x".repeat(MAX_METADATA_BYTES + 1),
                1 => invalid.pane_metadata[0].title = "escape\x1btitle".into(),
                2 => invalid.pane_metadata[0].agent = Some("claude\n".into()),
                3 => invalid.pane_metadata[0].agent = Some(String::new()),
                4 => invalid.pane_metadata[0].pane_id = 999,
                5 => invalid.pane_metadata.push(metadata.clone()),
                6 => {
                    invalid.pane_metadata =
                        vec![metadata.clone(); usize::from(limits.max_panes) + 1]
                }
                _ => invalid.pane_metadata[0].agent = Some("x".repeat(MAX_METADATA_BYTES + 1)),
            }
            assert_eq!(invalid.validate(&limits), Err(expected), "case {case}");
            let tx = full_transaction(&original, 11, 1, &limits).unwrap();
            let GridServerMessage::SnapshotBegin(mut begin) = tx.messages[0].clone() else {
                panic!("expected begin");
            };
            begin.frame.pane_metadata = invalid.pane_metadata;
            let mut cache = cache_with(&original, &limits);
            assert_eq!(
                cache.push(GridServerMessage::SnapshotBegin(begin)),
                Err(expected),
                "case {case}"
            );
            assert!(cache.is_stale());
            assert_eq!(&cache.current().unwrap().frame, &original);
        }
        let mut untitled = original;
        untitled.pane_metadata = vec![PaneMeta {
            title: String::new(),
            agent: None,
            ..metadata
        }];
        assert_eq!(untitled.validate(&limits), Ok(()));
    }

    #[test]
    fn typed_action_resume_and_fixed_failure_codes_roundtrip_without_launch_fields() {
        for action in [
            GridAction::NewPane {
                pane_id: 3,
                profile: None,
            },
            GridAction::NewTab {
                workspace_id: 1,
                profile: None,
            },
            GridAction::Layout {
                pane_id: 3,
                name: "main-vertical".into(),
            },
            GridAction::SetAutoFocus {
                pane_id: 3,
                enabled: true,
            },
            GridAction::InvokeControl {
                revision: 1,
                id: "toolbar:4".into(),
                pane_id: 3,
                confirmed: false,
                input_seq: 2,
            },
            GridAction::SetCopyBuffer {
                text: "explicit selection".into(),
            },
            GridAction::ClosePane {
                pane_id: 3,
                confirmed: true,
            },
            GridAction::CloseTab {
                tab_id: 2,
                confirmed: true,
            },
            GridAction::ResizePane {
                tab_id: 2,
                pane_id: 3,
                other_pane_id: 4,
                dir: crate::layout::Dir::H,
                position: Some(37.5),
            },
            GridAction::ResizePane {
                tab_id: 2,
                pane_id: 3,
                other_pane_id: 4,
                dir: crate::layout::Dir::V,
                position: None,
            },
            GridAction::SwapPanes {
                pane_id: 3,
                other_pane_id: 4,
            },
        ] {
            let message = GridClientMessage::Action {
                request_id: 12,
                daemon_epoch: "synthetic-daemon".into(),
                action,
            };
            let mut wire = Vec::new();
            write_frame(&mut wire, &message, MAX_FRAME_BYTES).unwrap();
            let decoded: GridClientMessage = read_frame(&mut &wire[..], MAX_FRAME_BYTES).unwrap();
            assert_eq!(decoded, message);
            let json = serde_json::to_value(&message).unwrap();
            assert_eq!(json["type"], "action");
            assert!(json["action"].get("type").is_some());
            for field in ["command", "env", "executable", "argv"] {
                assert!(json.get(field).is_none());
                assert!(json["action"].get(field).is_none());
            }
        }
        let resume = GridClientMessage::Resume {
            request_id: 13,
            daemon_epoch: "synthetic-daemon".into(),
            session_key: "opaque-synthetic-key".into(),
            activation_nonce: 42,
            new_tab: true,
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &resume, MAX_FRAME_BYTES).unwrap();
        let decoded: GridClientMessage = read_frame(&mut &wire[..], MAX_FRAME_BYTES).unwrap();
        assert_eq!(decoded, resume);
        let json = serde_json::to_value(&resume).unwrap();
        assert_eq!(json["type"], "resume");
        assert_eq!(json.as_object().unwrap().len(), 6);
        assert_eq!(
            serde_json::to_value(GridError::ResumeUnavailable).unwrap(),
            "resume_unavailable"
        );
        assert_eq!(
            serde_json::to_value(GridError::SpawnFailed).unwrap(),
            "spawn_failed"
        );
    }

    #[test]
    fn configured_controls_are_bounded_unique_and_roundtrip_without_commands() {
        let mut model = GridControls {
            next_attention: None,
            revision: 1,
            toolbar_visible: true,
            toolbar_fkeys: false,
            prefix: "C-b".into(),
            buttons: vec![GridControl {
                id: "toolbar:0".into(),
                key: "F1".into(),
                label: "hide".into(),
                label_zh_tw: "隱藏".into(),
                action: GridControlAction::SetToolbar { visible: false },
                confirmation: false,
            }],
            bindings: Vec::new(),
        };
        assert_eq!(model.validate(), Ok(()));
        let message = GridServerMessage::Controls(model.clone());
        let mut wire = Vec::new();
        write_frame(&mut wire, &message, MAX_FRAME_BYTES).unwrap();
        assert_eq!(
            read_frame::<GridServerMessage>(&mut &wire[..], MAX_FRAME_BYTES).unwrap(),
            message
        );
        let json = serde_json::to_string(&message).unwrap();
        assert!(!json.contains("command"));
        model.bindings.push(GridBinding {
            key: "x".into(),
            control: GridControl {
                id: "toolbar:0".into(),
                key: "x".into(),
                ..model.buttons[0].clone()
            },
        });
        assert_eq!(model.validate(), Err(GridError::InvalidRequest));
        model.bindings[0].control.id = "binding:0".into();
        assert_eq!(model.validate(), Ok(()));
        model.buttons[0].label = "x".repeat(257);
        assert_eq!(model.validate(), Err(GridError::LimitExceeded));
        model.buttons[0].label = "spoof\u{202e}".into();
        assert_eq!(model.validate(), Err(GridError::InvalidRequest));
        model.buttons.clear();
        model.bindings = vec![model.bindings[0].clone(); 257];
        assert_eq!(model.validate(), Err(GridError::LimitExceeded));
    }

    #[test]
    fn fits_frame_measures_json_escaping_exactly() {
        let small = GridServerMessage::Clipboard(GridClipboard {
            pane_id: 1,
            text: "copied".into(),
        });
        assert!(fits_frame(&small, 1 << 20));
        // 200 000 U+0001 are 200 000 bytes of text but 1 200 000 bytes as JSON.
        let escaped = GridServerMessage::Clipboard(GridClipboard {
            pane_id: 1,
            text: "\u{1}".repeat(200_000),
        });
        assert!(!fits_frame(&escaped, 1 << 20));
        let mut out = Vec::new();
        assert!(write_frame(&mut out, &escaped, 1 << 20).is_err());
    }

    /// `fits_frame` agrees with `write_frame` byte for byte at the limit, including the
    /// `ServerMsg::Grid` envelope the daemon wraps every grid message in.
    #[test]
    fn fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message() {
        let clipboard = |count: usize| {
            GridServerMessage::Clipboard(GridClipboard {
                pane_id: 1,
                text: "\u{1}".repeat(count),
            })
        };
        let wrapped = |count| crate::proto::ServerMsg::Grid(Box::new(clipboard(count)));
        for count in [10, 174_752, 174_753, 174_754] {
            let size = serde_json::to_vec(&wrapped(count)).unwrap().len();
            for limit in [size as u32 - 1, size as u32] {
                let mut out = Vec::new();
                let written = write_frame(&mut out, &wrapped(count), limit).is_ok();
                assert_eq!(
                    fits_frame(&wrapped(count), limit),
                    written,
                    "{count}@{limit}"
                );
                let cap = limit.min(MAX_FRAME_BYTES) as usize;
                assert_eq!(written, cap >= size, "{count}@{limit}");
            }
        }
        // The review's counterexample: the bare message fits 1 MiB, the wrapped one not.
        assert!(fits_frame(&clipboard(174_754), MAX_FRAME_BYTES));
        assert!(!fits_frame(&wrapped(174_754), MAX_FRAME_BYTES));
        assert!(fits_frame(&wrapped(174_752), MAX_FRAME_BYTES));
    }
}
