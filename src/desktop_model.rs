//! Toolkit-neutral desktop model shared by the grid backend and the Slint shell.
//! The backend supplies validated, atomic frames; the GUI only renders and forwards input.
use sha2::Digest;
use std::collections::HashSet;
use std::io::Cursor;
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum HubRestartStatus {
    #[default]
    Idle,
    Restarting,
    Completed,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubInfo {
    pub id: HubId,
    pub label: String,
    pub lan: bool,
    pub connection: ConnectionState,
    pub profiles: Vec<String>,
    /// Registered account names, fetched with the profiles.
    pub accounts: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct GuiState {
    pub hub_restart: HubRestartStatus,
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
    /// Latest generated image previews from this hub; `None` until the hub has sent one.
    pub image_previews: Option<Arc<ImagePreviewSnapshot>>,
    /// Latest protocol agent sessions from this hub; `None` until the hub has sent one.
    pub agent_sessions: Option<Arc<crewdesk_proto::agent_session::Snapshot>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedImagePreview {
    pub pane_id: u64,
    pub id: u64,
    pub revision: u64,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub image: acme_core::Rgba8Image,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ImagePreviewSnapshot {
    pub daemon_epoch: String,
    pub revision: u64,
    pub previews: Vec<DecodedImagePreview>,
}

/// Whether `new` may replace `current`: within one daemon epoch only the same or a newer
/// revision does, so a late or repeated frame never rolls the sessions back. A different
/// epoch is a restarted hub, whose snapshot is authoritative.
pub fn agent_snapshot_supersedes(
    current: Option<&crewdesk_proto::agent_session::Snapshot>,
    new: &crewdesk_proto::agent_session::Snapshot,
) -> bool {
    current.is_none_or(|old| old.daemon_epoch != new.daemon_epoch || new.revision >= old.revision)
}

/// What became of an `AgentSessions` frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentSessionsFrame {
    /// The hub sent it without the client having negotiated the capability.
    NotNegotiated,
    /// It broke the bounds a receiver checks; the previous state stays.
    Invalid,
    /// An older revision of the same epoch; the previous state stays.
    Stale,
    Applied,
}

/// Take an `AgentSessions` frame into the state, if it is acceptable.
pub fn accept_agent_sessions(
    state: &mut GuiState,
    negotiated: bool,
    snapshot: crewdesk_proto::agent_session::Snapshot,
) -> AgentSessionsFrame {
    if !negotiated {
        return AgentSessionsFrame::NotNegotiated;
    }
    if !snapshot.validate() {
        return AgentSessionsFrame::Invalid;
    }
    if !agent_snapshot_supersedes(state.agent_sessions.as_deref(), &snapshot) {
        return AgentSessionsFrame::Stale;
    }
    state.agent_sessions = Some(Arc::new(snapshot));
    AgentSessionsFrame::Applied
}

pub fn sha256_to_u64(sha256: &str) -> Option<u64> {
    if sha256.len() != 64 {
        return None;
    }
    let p0 = u64::from_str_radix(&sha256[0..16], 16).ok()?;
    let p1 = u64::from_str_radix(&sha256[16..32], 16).ok()?;
    let p2 = u64::from_str_radix(&sha256[32..48], 16).ok()?;
    let p3 = u64::from_str_radix(&sha256[48..64], 16).ok()?;
    Some(p0 ^ p1 ^ p2 ^ p3)
}

pub fn decode_preview_to_rgba8(
    id: u64,
    revision: u64,
    expected_w: u32,
    expected_h: u32,
    sha256: &str,
    png_bytes: &[u8],
) -> Result<acme_core::Rgba8Image, String> {
    if png_bytes.len() < 8 || &png_bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("invalid png signature".into());
    }
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    if width != expected_w || height != expected_h {
        return Err("dimensions mismatch".into());
    }
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "cannot calculate buffer size".to_string())?;
    let mut raw_buf = vec![0u8; buf_size];
    let frame_info = reader.next_frame(&mut raw_buf).map_err(|e| e.to_string())?;
    let raw = &raw_buf[..frame_info.buffer_size()];
    let rgba: Arc<[u8]> = match frame_info.color_type {
        png::ColorType::Rgba => raw.into(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for chunk in raw.chunks_exact(3) {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out.into()
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for &g in raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out.into()
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for chunk in raw.chunks_exact(2) {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out.into()
        }
        _ => return Err("unsupported color type".into()),
    };
    let key_val = sha256_to_u64(sha256).unwrap_or(id);
    let key = acme_core::ImageKey::new(key_val);
    acme_core::Rgba8Image::new(key, revision, width, height, rgba).map_err(|e| e.to_string())
}

/// Accumulator for multi-frame image preview revision streams.
#[derive(Clone, Debug, Default)]
pub struct PendingPreviewAccumulator {
    pub epoch: String,
    pub revision: u64,
    pub count: u32,
    pub parts: Vec<Option<DecodedImagePreview>>,
    pub total_bytes: usize,
}

impl PendingPreviewAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.epoch.clear();
        self.revision = 0;
        self.count = 0;
        self.parts.clear();
        self.total_bytes = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn ingest_frame(
        &mut self,
        frame: &crewdesk_proto::image_preview::ImagePreviewFrame,
        max_total_bytes: usize,
    ) -> Option<ImagePreviewSnapshot> {
        if !frame.validate() {
            self.reset();
            return None;
        }

        if self.count > 0 {
            if self.epoch != frame.daemon_epoch || frame.revision > self.revision {
                self.reset();
            } else if frame.revision < self.revision {
                return None;
            } else if self.count != frame.count {
                self.reset();
                return None;
            }
        }

        if self.count == 0 {
            if frame.count == 0
                || (frame.count as usize) > crewdesk_proto::image_preview::MAX_PREVIEWS
            {
                return None;
            }
            self.epoch = frame.daemon_epoch.clone();
            self.revision = frame.revision;
            self.count = frame.count;
            self.parts = vec![None; frame.count as usize];
            self.total_bytes = 0;
        }

        let idx = frame.index as usize;
        if idx >= self.parts.len() {
            self.reset();
            return None;
        }

        if self.total_bytes.saturating_add(frame.preview.png.len()) > max_total_bytes {
            self.reset();
            return None;
        }

        let hash = format!("{:x}", sha2::Sha256::digest(&frame.preview.png));
        if hash != frame.preview.sha256 {
            self.reset();
            return None;
        }

        crate::image_preview::note_png_title(
            frame.preview.pane_id,
            frame.preview.id,
            &frame.preview.png,
        );
        let img = match decode_preview_to_rgba8(
            frame.preview.id,
            frame.preview.revision,
            frame.preview.width,
            frame.preview.height,
            &frame.preview.sha256,
            &frame.preview.png,
        ) {
            Ok(img) => img,
            Err(_) => {
                self.reset();
                return None;
            }
        };

        if self.parts[idx].is_none() {
            self.total_bytes = self.total_bytes.saturating_add(frame.preview.png.len());
        }
        self.parts[idx] = Some(DecodedImagePreview {
            pane_id: frame.preview.pane_id,
            id: frame.preview.id,
            revision: frame.preview.revision,
            width: frame.preview.width,
            height: frame.preview.height,
            sha256: frame.preview.sha256.clone(),
            image: img,
        });

        if self.parts.iter().all(|p| p.is_some()) {
            let decoded: Vec<DecodedImagePreview> = self.parts.drain(..).flatten().collect();
            let snapshot = ImagePreviewSnapshot {
                daemon_epoch: self.epoch.clone(),
                revision: self.revision,
                previews: decoded,
            };
            self.reset();
            Some(snapshot)
        } else {
            None
        }
    }
}

impl Default for GuiState {
    fn default() -> Self {
        Self {
            hub_restart: HubRestartStatus::Idle,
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
            image_previews: None,
            agent_sessions: None,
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
    RestartHub {
        expected_epoch: String,
    },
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
        account: Option<String>,
    },
    NewTabWith {
        profile: Option<String>,
        account: Option<String>,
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
