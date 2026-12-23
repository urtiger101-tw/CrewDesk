use super::*;
use serde::{Deserialize, Serialize};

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// Generated image previews; sent only to local clients that enabled the `image_previews` capability.
    ImagePreviews(crate::image_preview::Snapshot),
    /// Generated image preview chunk in multi-frame revision stream.
    ImagePreviewPart(crate::image_preview::ImagePreviewFrame),
    /// Protocol agent sessions of the daemon; sent only to clients that enabled the
    /// `agent_sessions` capability.
    AgentSessions(crate::agent_session::Snapshot),
    /// `SnapshotBegin` for clients that enabled the `compact` capability.
    PackedBegin(PackedBegin),
    /// `SnapshotChunk` for clients that enabled the `compact` capability.
    PackedChunk(PackedChunk),
}

/// An app in a pane copied text with OSC 52. The daemon never writes the system
/// clipboard itself: the frontend writes it only while its window has focus and the
/// pane is on screen, as Windows Terminal does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridClipboard {
    pub pane_id: u64,
    pub text: String,
}
