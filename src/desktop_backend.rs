//! Private native-grid client. All socket operations run on worker threads.
use crate::desktop_model::{
    AgentRow, AppClipboard, ConnectionState, DesktopBackend, GuiAction, GuiState,
    RESIZE_QUEUE_FULL, RecentRow, RenameAttempt, RenameOutcome, RenameReply, SessionIndexState,
};
use crate::desktop_protocol::{self as grid, GridAction, GridClientMessage as Message};
use crate::proto::{ClientMsg, Command, ServerMsg};
use interprocess::local_socket::Stream;
use std::collections::BTreeMap;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex, mpsc};

const QUEUE: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HubTarget {
    Local,
    Lan { machine_id: String },
}

/// Values must already be sanitized by the session index.
#[derive(Clone)]
pub struct SessionEntry {
    pub row: RecentRow,
}

/// Called on the connection worker, never on the GUI thread.
pub trait SessionSource: Send + Sync {
    fn snapshot(&self) -> Vec<SessionEntry>;
}

struct Shared {
    endpoint: Option<String>,
    state: GuiState,
    changed: bool,
    closed: bool,
    stream: Option<Arc<Stream>>,
    repaint: Option<Arc<dyn Fn() + Send + Sync>>,
    request_id: u64,
    input_seq: u64,
    limits: grid::GridLimits,
    capabilities: Vec<String>,
    sessions: Vec<SessionEntry>,
    nonce_seed: std::collections::hash_map::RandomState,
    session_refresh: Option<Arc<dyn Fn() + Send + Sync>>,
    wake_writer: mpsc::SyncSender<Message>,
    session_generation: u64,
    resume_requests: BTreeMap<u64, String>,
    /// The latest rename request and its ID. Only its reply is recorded; a reply
    /// to a request that a newer rename superseded is dropped.
    rename_request: Option<(u64, RenameAttempt)>,
}

impl Shared {
    fn finish_resume(&mut self, reply: &grid::GridReply) -> bool {
        if reply.status == grid::DeliveryStatus::DeliveryUncertain {
            return false;
        }
        let Some(key) = self.resume_requests.remove(&reply.request_id) else {
            return false;
        };
        self.state.pending_resumes.remove(&key)
    }

    /// Publish the answer for the latest rename request, matched by request ID.
    fn finish_rename(&mut self, reply: &grid::GridReply) -> bool {
        let Some((_, attempt)) = self
            .rename_request
            .take_if(|(request_id, _)| *request_id == reply.request_id)
        else {
            return false;
        };
        let reply = match (reply.status, reply.error) {
            (grid::DeliveryStatus::Delivered, None) => RenameReply::Applied,
            (grid::DeliveryStatus::Rejected, Some(error)) => RenameReply::Rejected(error),
            // A rejection without a code still means the name did not change.
            (grid::DeliveryStatus::Rejected, None) => {
                RenameReply::Rejected(grid::GridError::InvalidRequest)
            }
            _ => RenameReply::Uncertain,
        };
        self.state.rename_outcome = Some(RenameOutcome { attempt, reply });
        true
    }
}

pub struct Backend {
    shared: Arc<Mutex<Shared>>,
    outgoing: mpsc::SyncSender<Message>,
}

/// A background session index may publish a new, already sanitized snapshot.
#[derive(Clone)]
pub struct SessionsHandle {
    shared: Arc<Mutex<Shared>>,
}

impl SessionsHandle {
    pub fn publish(&self, entries: Vec<SessionEntry>) {
        self.publish_index(entries, SessionIndexState::Ready);
    }

    pub fn publish_index(&self, entries: Vec<SessionEntry>, index: SessionIndexState) {
        self.publish_snapshot(entries, index, Vec::new(), 0);
    }

    pub fn publish_snapshot(
        &self,
        entries: Vec<SessionEntry>,
        index: SessionIndexState,
        sources: Vec<crate::desktop_sessions::SourceStatus>,
        generation: u64,
    ) {
        let entries: Vec<_> = entries
            .into_iter()
            .take(256)
            .filter(|entry| !entry.row.id.is_empty() && entry.row.id.len() <= 256)
            .collect();
        {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if s.closed {
                return;
            }
            if generation != 0 && generation < s.session_generation {
                return;
            }
            s.session_generation = s.session_generation.max(generation);
            let rows: Vec<_> = entries.iter().map(|entry| entry.row.clone()).collect();
            if s.state.recent == rows
                && s.state.session_index == index
                && s.state.session_sources == sources
            {
                return;
            }
            s.state.recent = rows;
            s.state.session_index = index;
            s.state.session_sources = sources;
            s.sessions = entries;
        }
        wake(&self.shared);
    }
}

fn wake(shared: &Arc<Mutex<Shared>>) {
    let callback = {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        s.changed = true;
        s.repaint.clone()
    };
    if let Some(callback) = callback {
        callback();
    }
}

fn disconnected(shared: &Arc<Mutex<Shared>>, unavailable: bool) {
    let (stream, writer) = {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.closed {
            return;
        }
        s.closed = true;
        s.state.connection = if unavailable {
            ConnectionState::Unavailable
        } else {
            ConnectionState::Disconnected
        };
        s.state.notice = Some("Private desktop connection unavailable".into());
        (s.stream.take(), s.wake_writer.clone())
    };
    // The writer may be waiting for an action while the reader observes EOF.
    // Wake it so it sees closed and releases this connection's retained handle.
    let _ = writer.try_send(Message::Detach { request_id: 0 });
    if let Some(stream) = stream {
        cancel_pending(stream);
    }
    wake(shared);
}

#[cfg(windows)]
fn cancel(stream: &Stream) {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    let Stream::NamedPipe(pipe) = stream;
    // SAFETY: The borrowed per-connection handle remains owned by the retained Arc for this call.
    unsafe {
        windows_sys::Win32::System::IO::CancelIoEx(
            pipe.as_handle().as_raw_handle(),
            std::ptr::null(),
        );
    }
}

#[cfg(not(windows))]
fn cancel(_stream: &Stream) {}

fn cancel_pending(stream: Arc<Stream>) {
    // A worker may have passed its closed check just before cancellation.
    // Hold only this connection owner and cancel until its workers release it.
    std::thread::spawn(move || {
        while Arc::strong_count(&stream) > 1 {
            cancel(&stream);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    });
}

fn install_stream(shared: &Arc<Mutex<Shared>>, stream: Arc<Stream>) -> bool {
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    if s.closed {
        return false;
    }
    s.stream = Some(stream);
    true
}

fn request_id(s: &mut Shared) -> Result<u64, String> {
    s.request_id = s
        .request_id
        .checked_add(1)
        .ok_or("Request sequence exhausted")?;
    Ok(s.request_id)
}

fn input_seq(s: &mut Shared) -> Result<u64, String> {
    s.input_seq = s
        .input_seq
        .checked_add(1)
        .ok_or("Input sequence exhausted")?;
    Ok(s.input_seq)
}

fn api_call(
    shared: &Arc<Mutex<Shared>>,
    request: crate::api::Request,
) -> Result<crate::api::Reply, ()> {
    let endpoint = shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .endpoint
        .clone();
    let stream = Arc::new(
        crate::client::connect_to(endpoint.as_deref(), true, crate::i18n::Lang::En)
            .map_err(|_| ())?,
    );
    if !install_stream(shared, stream.clone()) {
        return Err(());
    }
    let mut io = &*stream;
    grid::write_frame(
        &mut io,
        &ClientMsg::Hello(Command::Api(request)),
        grid::MAX_FRAME_BYTES,
    )
    .map_err(|_| ())?;
    match grid::read_frame::<ServerMsg>(&mut io, grid::MAX_FRAME_BYTES).map_err(|_| ())? {
        ServerMsg::Api(Ok(reply)) => Ok(reply),
        _ => Err(()),
    }
}

/// Resolve the canonical occupant for one non-text paste. Call only on a worker thread.
pub(crate) fn clipboard_agent(target: &grid::GridTarget) -> Result<Option<String>, String> {
    let reply = crate::client::request(crate::api::Request::FederationSnapshot)
        .map_err(|_| "Agent paste lookup unavailable".to_owned())?;
    let crate::api::Reply::Json(value) = reply else {
        return Err("Invalid agent paste lookup reply".into());
    };
    clipboard_agent_snapshot(target, value)
}

fn clipboard_agent_snapshot(
    target: &grid::GridTarget,
    value: serde_json::Value,
) -> Result<Option<String>, String> {
    #[derive(serde::Deserialize)]
    struct AgentKind {
        agent: String,
    }
    #[derive(serde::Deserialize)]
    struct PaneAgent {
        pane_id: String,
        agent: Option<AgentKind>,
        detected_agent: Option<AgentKind>,
    }
    #[derive(serde::Deserialize)]
    struct Snapshot {
        epoch: String,
        agents: Vec<PaneAgent>,
    }

    let snapshot: Snapshot =
        serde_json::from_value(value).map_err(|_| "Invalid agent paste lookup reply".to_owned())?;
    if snapshot.epoch != target.daemon_epoch {
        return Err("Agent paste lookup daemon changed".into());
    }
    let pane_id = format!("p{}", target.pane_id);
    Ok(snapshot
        .agents
        .into_iter()
        .find(|pane| pane.pane_id == pane_id)
        .and_then(|pane| pane.agent.or(pane.detected_agent))
        .map(|kind| kind.agent))
}

fn startup(shared: &Arc<Mutex<Shared>>) -> Result<(), ()> {
    let reply = api_call(shared, crate::api::Request::SessionList)?;
    let crate::api::Reply::Json(value) = reply else {
        return Err(());
    };
    let sessions = value.get("sessions").and_then(|v| v.as_array()).ok_or(())?;
    if sessions.is_empty() {
        api_call(
            shared,
            crate::api::Request::Workspace(crate::workspace::Request::WorkspaceCreate {
                name: None,
                cwd: None,
                env: BTreeMap::new(),
                command: None,
                profile: None,
                focus: true,
            }),
        )?;
    }
    Ok(())
}

fn reader(
    shared: Arc<Mutex<Shared>>,
    stream: Arc<Stream>,
    outgoing: mpsc::SyncSender<Message>,
    hello: grid::GridHello,
) {
    let mut io = &*stream;
    let welcome = match grid::read_frame::<ServerMsg>(&mut io, grid::MAX_FRAME_BYTES) {
        Ok(ServerMsg::Grid(message)) => match *message {
            grid::GridServerMessage::Welcome(welcome) => welcome,
            _ => {
                disconnected(&shared, true);
                cancel(&stream);
                let _ = outgoing.try_send(Message::Detach { request_id: 0 });
                return;
            }
        },
        _ => {
            disconnected(&shared, true);
            cancel(&stream);
            let _ = outgoing.try_send(Message::Detach { request_id: 0 });
            return;
        }
    };
    let valid = welcome.request_id == hello.request_id
        && welcome.protocol == grid::GRID_PROTOCOL
        && welcome.version.major == grid::GRID_VERSION.major
        && welcome.version.minor == grid::GRID_VERSION.minor
        && welcome.client_id != 0
        && !welcome.daemon_epoch.is_empty()
        && welcome.daemon_epoch.len() <= 256
        && welcome.limits.validate().is_ok()
        && hello
            .required_capabilities
            .iter()
            .all(|c| welcome.enabled_capabilities.contains(c))
        && welcome.enabled_capabilities.len() <= 32
        && welcome.enabled_capabilities.iter().all(|c| {
            hello.required_capabilities.contains(c) || hello.optional_capabilities.contains(c)
        });
    if !valid {
        disconnected(&shared, true);
        cancel(&stream);
        let _ = outgoing.try_send(Message::Detach { request_id: 0 });
        return;
    }
    let Ok(mut assembler) =
        grid::TransactionAssembler::new(welcome.daemon_epoch, welcome.limits.clone())
    else {
        disconnected(&shared, true);
        cancel(&stream);
        let _ = outgoing.try_send(Message::Detach { request_id: 0 });
        return;
    };
    {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        s.limits = welcome.limits.clone();
        s.capabilities = welcome.enabled_capabilities.clone();
        s.state.pane_resize = s.capabilities.iter().any(|cap| cap == "pane_resize");
    }
    while let Ok(ServerMsg::Grid(message)) =
        grid::read_frame::<ServerMsg>(&mut io, welcome.limits.frame_bytes)
    {
        match *message {
            grid::GridServerMessage::SnapshotBegin(_)
            | grid::GridServerMessage::SnapshotChunk(_)
            | grid::GridServerMessage::SnapshotEnd(_) => match assembler.push(*message) {
                Ok(Some(applied)) => {
                    let frame = Arc::new(assembler.current().unwrap().frame.clone());
                    let queued = {
                        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                        if s.closed {
                            break;
                        }
                        let Ok(id) = request_id(&mut s) else {
                            break;
                        };
                        if outgoing
                            .try_send(Message::Ack {
                                request_id: id,
                                stream_id: applied.stream_id,
                                applied_seq: applied.seq,
                            })
                            .is_err()
                        {
                            false
                        } else {
                            s.state.agents = frame
                                .layouts
                                .iter()
                                .map(|p| {
                                    let meta =
                                        frame.pane_metadata.iter().find(|m| m.pane_id == p.pane_id);
                                    let state = meta.map(|m| m.state).unwrap_or_default();
                                    AgentRow {
                                        pane_id: p.pane_id,
                                        tab_id: p.tab_id,
                                        title: meta
                                            .map(|m| m.title.clone())
                                            .unwrap_or_else(|| format!("Pane {}", p.pane_id)),
                                        state,
                                    }
                                })
                                .collect();
                            s.state.autofocus =
                                if frame.focus.autofocus { "on" } else { "off" }.into();
                            s.state.frame = Some(frame);
                            s.state.connection = ConnectionState::Connected;
                            s.state.notice = None;
                            true
                        }
                    };
                    if !queued {
                        break;
                    }
                    wake(&shared);
                }
                Ok(None) => {}
                Err(reason) => {
                    let queued = {
                        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                        s.state.connection = ConnectionState::Connecting;
                        match request_id(&mut s) {
                            Ok(id) => outgoing
                                .try_send(assembler.resync_request(id, reason))
                                .is_ok(),
                            Err(_) => false,
                        }
                    };
                    wake(&shared);
                    if !queued {
                        break;
                    }
                }
            },
            grid::GridServerMessage::Reply(reply) => {
                let (resume_completed, rename_completed) = {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    (s.finish_resume(&reply), s.finish_rename(&reply))
                };
                if resume_completed || rename_completed {
                    wake(&shared);
                }
                if reply.status != grid::DeliveryStatus::Delivered {
                    if matches!(
                        reply.error,
                        Some(grid::GridError::WrongEpoch | grid::GridError::StaleTarget)
                    ) {
                        let _ = assembler.finish_eof();
                        let queued = {
                            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                            s.state.connection = ConnectionState::Connecting;
                            match request_id(&mut s) {
                                Ok(id) => outgoing
                                    .try_send(assembler.resync_request(id, reply.error.unwrap()))
                                    .is_ok(),
                                Err(_) => false,
                            }
                        };
                        if !queued {
                            break;
                        }
                    }
                    // The rename prompt shows its own answer inline; a second,
                    // generic status-bar notice would only repeat it.
                    if !rename_completed {
                        shared
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .state
                            .notice = Some(
                            if reply.status == grid::DeliveryStatus::DeliveryUncertain {
                                "Delivery uncertain; do not retry automatically"
                            } else {
                                "Desktop action rejected"
                            }
                            .into(),
                        );
                    }
                    wake(&shared);
                }
            }
            grid::GridServerMessage::Controls(model) => {
                if !welcome
                    .enabled_capabilities
                    .iter()
                    .any(|value| value == "controls")
                    || model.validate().is_err()
                {
                    break;
                }
                let changed = {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    if s.state.controls.as_deref() == Some(&model) {
                        false
                    } else {
                        s.state.controls = Some(Arc::new(model));
                        true
                    }
                };
                if changed {
                    wake(&shared);
                }
            }
            grid::GridServerMessage::Clipboard(copy) => {
                if !welcome
                    .enabled_capabilities
                    .iter()
                    .any(|value| value == "clipboard")
                {
                    break;
                }
                {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    let seq = s.state.app_clipboard.as_ref().map_or(0, |c| c.seq) + 1;
                    s.state.app_clipboard = Some(Arc::new(AppClipboard {
                        seq,
                        pane_id: copy.pane_id,
                        text: copy.text,
                    }));
                }
                wake(&shared);
            }
            grid::GridServerMessage::Subagents(snapshot) => {
                if !welcome
                    .enabled_capabilities
                    .iter()
                    .any(|value| value == "subagents")
                    || !snapshot.validate()
                {
                    break;
                }
                shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .state
                    .subagents = Some(Arc::new(snapshot));
                wake(&shared);
            }
            grid::GridServerMessage::HistoryPage(_) => {}
            grid::GridServerMessage::ResyncRequired(reason) => {
                let _ = assembler.finish_eof();
                let queued = {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.state.connection = ConnectionState::Connecting;
                    match request_id(&mut s) {
                        Ok(id) => outgoing
                            .try_send(assembler.resync_request(id, reason))
                            .is_ok(),
                        Err(_) => false,
                    }
                };
                wake(&shared);
                if !queued {
                    break;
                }
            }
            grid::GridServerMessage::Welcome(_) => break,
        }
    }
    let _ = assembler.finish_eof();
    disconnected(&shared, false);
    cancel(&stream);
    // Wake the writer if it is blocked in recv; a full queue already wakes it.
    let _ = outgoing.try_send(Message::Detach { request_id: 0 });
}

impl Backend {
    pub fn set_session_refresh_callback(&mut self, callback: Arc<dyn Fn() + Send + Sync>) {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .session_refresh = Some(callback);
    }
    pub fn new() -> anyhow::Result<Self> {
        Self::with_sessions(None)
    }

    pub fn sessions_handle(&self) -> SessionsHandle {
        SessionsHandle {
            shared: self.shared.clone(),
        }
    }

    pub fn with_sessions(source: Option<Arc<dyn SessionSource>>) -> anyhow::Result<Self> {
        Self::with_target(HubTarget::Local, source)
    }

    pub fn with_target(
        target: HubTarget,
        source: Option<Arc<dyn SessionSource>>,
    ) -> anyhow::Result<Self> {
        crate::brand::paths().map_err(|_| anyhow::anyhow!("Invalid CrewDesk private paths"))?;
        crate::ipc::validate_base_name(&crate::ipc::base_name())
            .map_err(|_| anyhow::anyhow!("Invalid CrewDesk private socket"))?;
        let endpoint = match &target {
            HubTarget::Local => {
                crate::brand::cli_executable()
                    .map_err(|_| anyhow::anyhow!("Packaged CrewDesk CLI unavailable"))?;
                None
            }
            HubTarget::Lan { machine_id } => Some(crate::net::client::relay::endpoint(machine_id)?),
        };
        let (outgoing, receiver) = mpsc::sync_channel(QUEUE);
        let shared = Arc::new(Mutex::new(Shared {
            endpoint: endpoint.clone(),
            state: GuiState::default(),
            changed: true,
            closed: false,
            stream: None,
            repaint: None,
            request_id: 1,
            input_seq: 0,
            limits: grid::GridLimits::default(),
            capabilities: Vec::new(),
            sessions: Vec::new(),
            nonce_seed: std::collections::hash_map::RandomState::new(),
            session_refresh: None,
            wake_writer: outgoing.clone(),
            session_generation: 0,
            resume_requests: BTreeMap::new(),
            rename_request: None,
        }));
        let worker_shared = shared.clone();
        let writer = outgoing.clone();
        if let Some(source) = source.filter(|_| target == HubTarget::Local) {
            let handle = SessionsHandle {
                shared: shared.clone(),
            };
            std::thread::spawn(move || handle.publish(source.snapshot()));
        }
        std::thread::spawn(move || {
            wake(&worker_shared);
            if startup(&worker_shared).is_err() {
                disconnected(&worker_shared, true);
                return;
            }
            let stream =
                match crate::client::connect_to(endpoint.as_deref(), true, crate::i18n::Lang::En) {
                    Ok(s) => Arc::new(s),
                    Err(_) => {
                        disconnected(&worker_shared, true);
                        return;
                    }
                };
            if !install_stream(&worker_shared, stream.clone()) {
                return;
            }
            let hello = grid::GridHello {
                optional_capabilities: [
                    "text",
                    "key",
                    "paste",
                    "pointer",
                    "focus",
                    "resize",
                    "history",
                    "scroll",
                    "composition",
                    "new_pane",
                    "new_tab",
                    "profile",
                    "rename",
                    "layout",
                    "autofocus",
                    "resume",
                    "quit_all",
                    "controls",
                    "close_pane",
                    "close_tab",
                    "move_pane",
                    "pane_resize",
                    "clipboard",
                    "subagents",
                ]
                .map(str::to_owned)
                .to_vec(),
                ..Default::default()
            };
            let mut io = &*stream;
            if grid::write_frame(
                &mut io,
                &ClientMsg::Hello(Command::AttachGrid(hello.clone())),
                grid::MAX_FRAME_BYTES,
            )
            .is_err()
            {
                disconnected(&worker_shared, true);
                cancel(&stream);
                return;
            }
            let reader_shared = worker_shared.clone();
            let reader_stream = stream.clone();
            std::thread::spawn(move || reader(reader_shared, reader_stream, writer, hello));
            while let Ok(message) = receiver.recv() {
                if worker_shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .closed
                {
                    break;
                }
                let limit = worker_shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .limits
                    .frame_bytes;
                if grid::write_frame(&mut io, &ClientMsg::Grid(message), limit).is_err() {
                    disconnected(&worker_shared, false);
                    cancel(&stream);
                    break;
                }
            }
        });
        Ok(Self { shared, outgoing })
    }
}

impl DesktopBackend for Backend {
    fn poll(&mut self) -> Option<GuiState> {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if !s.changed {
            return None;
        }
        s.changed = false;
        Some(s.state.clone())
    }

    fn set_repaint_callback(&mut self, callback: Arc<dyn Fn() + Send + Sync>) {
        let changed = {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            s.repaint = Some(callback.clone());
            s.changed
        };
        if changed {
            callback();
        }
    }

    fn send(&mut self, action: GuiAction) -> Result<(), String> {
        let pane_resize = matches!(action, GuiAction::ResizePane { .. });
        let (action, profile) = match action {
            GuiAction::NewPaneWith { profile } => (GuiAction::NewPane, profile),
            GuiAction::NewTabWith { profile } => (GuiAction::NewTab, profile),
            GuiAction::SwitchHub { .. } | GuiAction::RefreshHubs => {
                return Err("Hub selection is managed by the hub set".into());
            }
            action => (action, None),
        };
        if matches!(action, GuiAction::RefreshSessions) {
            let callback = self
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .session_refresh
                .clone();
            if let Some(callback) = callback {
                callback();
                return Ok(());
            }
            return Err("Conversation index is unavailable".into());
        }
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(action, GuiAction::ResizePane { .. })
            && !s.capabilities.iter().any(|cap| cap == "pane_resize")
        {
            return Ok(());
        }
        if s.closed || s.state.connection != ConnectionState::Connected {
            return Err("Desktop connection unavailable".into());
        }
        if profile.is_some() && !s.capabilities.iter().any(|cap| cap == "profile") {
            return Err("Agent profiles are not supported by this hub".into());
        }
        let frame = s.state.frame.clone().ok_or("No current desktop frame")?;
        let resume_key = if let GuiAction::Resume { id, .. } = &action {
            if s.state.pending_resumes.contains(id) || s.resume_requests.len() >= QUEUE {
                return Err("Conversation activation is already pending".into());
            }
            Some(id.clone())
        } else {
            None
        };
        let capability = match &action {
            GuiAction::TextCommit { .. } => "text",
            GuiAction::RefreshSessions => "sessions",
            GuiAction::Paste { .. } => "paste",
            GuiAction::Key { .. } => "key",
            GuiAction::Pointer { .. } => "pointer",
            GuiAction::Composition { .. } => "composition",
            GuiAction::FocusPane { .. } | GuiAction::SwitchTab { .. } => "focus",
            GuiAction::Resize { .. } => "resize",
            GuiAction::History { .. } => "scroll",
            GuiAction::NewPane => "new_pane",
            GuiAction::NewTab => "new_tab",
            GuiAction::ClosePane { .. } => "close_pane",
            GuiAction::CloseTab { .. } => "close_tab",
            GuiAction::SwapPanes { .. } => "move_pane",
            GuiAction::ResizePane { .. } => "pane_resize",
            GuiAction::RenameTab { .. } | GuiAction::RenameWorkspace { .. } => "rename",
            GuiAction::Layout { .. } => "layout",
            GuiAction::ToggleAutofocus => "autofocus",
            GuiAction::Resume { .. } => "resume",
            GuiAction::QuitAll => "quit_all",
            GuiAction::InvokeControl { .. } | GuiAction::SetCopyBuffer { .. } => "controls",
            GuiAction::SwitchHub { .. }
            | GuiAction::RefreshHubs
            | GuiAction::NewPaneWith { .. }
            | GuiAction::NewTabWith { .. } => return Err("Invalid hub action routing".into()),
        };
        if !s.capabilities.iter().any(|item| item == capability) {
            return Err("Desktop action is not supported by the daemon".into());
        }
        let target_ok = |target: &grid::GridTarget| {
            target.daemon_epoch == frame.daemon_epoch
                && frame
                    .panes
                    .iter()
                    .any(|p| p.pane_id == target.pane_id && p.grid_epoch == target.grid_epoch)
        };
        let rename = match &action {
            GuiAction::RenameTab { tab_id, name } => Some(RenameAttempt {
                target: grid::RenameTarget::Window,
                id: *tab_id,
                name: name.clone(),
            }),
            GuiAction::RenameWorkspace { workspace_id, name } => Some(RenameAttempt {
                target: grid::RenameTarget::Session,
                id: *workspace_id,
                name: name.clone(),
            }),
            _ => None,
        };
        let id = request_id(&mut s)?;
        let message = match action {
            GuiAction::TextCommit { target, text } => {
                if !target_ok(&target) || text.len() > s.limits.max_text_bytes as usize {
                    return Err("Stale target or text too large".into());
                }
                Message::TextCommit {
                    request_id: id,
                    target,
                    input_seq: input_seq(&mut s)?,
                    text,
                }
            }
            GuiAction::Paste { target, text } => {
                if !target_ok(&target) || text.len() > s.limits.max_text_bytes as usize {
                    return Err("Stale target or text too large".into());
                }
                Message::Paste {
                    request_id: id,
                    target,
                    input_seq: input_seq(&mut s)?,
                    text,
                }
            }
            GuiAction::Key {
                target,
                key,
                modifiers,
                repeat,
            } => {
                if !target_ok(&target) {
                    return Err("Stale target".into());
                }
                Message::Key {
                    request_id: id,
                    target,
                    input_seq: input_seq(&mut s)?,
                    key,
                    modifiers,
                    repeat,
                }
            }
            GuiAction::Pointer {
                target,
                row,
                col,
                button,
                kind,
                modifiers,
            } => {
                if !target_ok(&target) {
                    return Err("Stale target".into());
                }
                Message::Pointer {
                    request_id: id,
                    target,
                    input_seq: input_seq(&mut s)?,
                    row,
                    col,
                    button,
                    kind,
                    modifiers,
                }
            }
            GuiAction::Composition { target, active } => {
                if !target_ok(&target) {
                    return Err("Stale target".into());
                }
                Message::Composition {
                    request_id: id,
                    target,
                    active,
                }
            }
            GuiAction::FocusPane { pane_id } => {
                let pane = frame
                    .panes
                    .iter()
                    .find(|p| p.pane_id == pane_id)
                    .ok_or("Stale pane")?;
                Message::SelectPane {
                    request_id: id,
                    target: grid::GridTarget {
                        daemon_epoch: frame.daemon_epoch.clone(),
                        pane_id,
                        grid_epoch: pane.grid_epoch,
                    },
                }
            }
            GuiAction::SwitchTab { tab_id } => {
                if !frame.tabs.iter().any(|t| t.tab_id == tab_id) {
                    return Err("Stale tab".into());
                }
                Message::SelectTab {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    tab_id,
                }
            }
            GuiAction::Resize { cols, rows } => {
                if cols == 0 || rows == 0 || cols > s.limits.max_cols || rows > s.limits.max_rows {
                    return Err("Invalid viewport".into());
                }
                Message::ResizeViewport {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    viewport: grid::Viewport { cols, rows },
                    foreground: true,
                }
            }
            GuiAction::History { target, offset } => {
                if !target_ok(&target) {
                    return Err("Stale target".into());
                }
                Message::SetScroll {
                    request_id: id,
                    target,
                    offset_from_live_rows: offset,
                }
            }
            GuiAction::NewPane => Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::NewPane {
                    pane_id: frame.active_pane.ok_or("No active pane")?,
                    profile,
                },
            },
            GuiAction::NewTab => Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::NewTab {
                    workspace_id: frame.active_workspace.ok_or("No active workspace")?,
                    profile,
                },
            },
            GuiAction::ClosePane { pane_id, confirmed } => {
                if !confirmed {
                    return Err("Closing a pane needs confirmation".into());
                }
                if !frame.layouts.iter().any(|p| p.pane_id == pane_id) {
                    return Err("Stale pane".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::ClosePane { pane_id, confirmed },
                }
            }
            GuiAction::CloseTab { tab_id, confirmed } => {
                // Same policy as ClosePane: closing kills the tab's processes, so the shell asks first.
                if !confirmed {
                    return Err("Closing a tab needs confirmation".into());
                }
                if !frame.tabs.iter().any(|t| t.tab_id == tab_id) {
                    return Err("Stale tab".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::CloseTab { tab_id, confirmed },
                }
            }
            GuiAction::ResizePane {
                tab_id,
                pane_id,
                other_pane_id,
                dir,
                position,
            } => {
                if position.is_some_and(|p| !p.is_finite() || p < 0.0)
                    || frame.active_tab != Some(tab_id)
                    || pane_id == other_pane_id
                    || ![pane_id, other_pane_id].iter().all(|id| {
                        frame
                            .layouts
                            .iter()
                            .any(|p| p.pane_id == *id && p.tab_id == tab_id)
                    })
                {
                    return Err("Stale or invalid pane boundary".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::ResizePane {
                        tab_id,
                        pane_id,
                        other_pane_id,
                        dir,
                        position,
                    },
                }
            }
            GuiAction::SwapPanes {
                pane_id,
                other_pane_id,
            } => {
                let tab = |pane: u64| {
                    frame
                        .layouts
                        .iter()
                        .find(|p| p.pane_id == pane)
                        .map(|p| p.tab_id)
                };
                if pane_id == other_pane_id
                    || tab(pane_id).is_none()
                    || tab(pane_id) != tab(other_pane_id)
                {
                    return Err("Panes are not in the same tab".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::SwapPanes {
                        pane_id,
                        other_pane_id,
                    },
                }
            }
            GuiAction::RenameTab { tab_id, name } => {
                if !frame.tabs.iter().any(|t| t.tab_id == tab_id) {
                    return Err("Stale tab".into());
                }
                if grid::validate_display_name(&name).is_err() {
                    return Err("Invalid tab name".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::RenameTab { tab_id, name },
                }
            }
            GuiAction::RenameWorkspace { workspace_id, name } => {
                if !frame
                    .workspaces
                    .iter()
                    .any(|w| w.workspace_id == workspace_id)
                {
                    return Err("Stale workspace".into());
                }
                if grid::validate_display_name(&name).is_err() {
                    return Err("Invalid workspace name".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::RenameWorkspace { workspace_id, name },
                }
            }
            GuiAction::Layout { name } => {
                if name.len() > 256 {
                    return Err("Invalid layout".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::Layout {
                        pane_id: frame.active_pane.ok_or("No active pane")?,
                        name,
                    },
                }
            }
            GuiAction::ToggleAutofocus => Message::Action {
                request_id: id,
                daemon_epoch: frame.daemon_epoch.clone(),
                action: GridAction::SetAutoFocus {
                    pane_id: frame.active_pane.ok_or("No active pane")?,
                    enabled: !frame.focus.autofocus,
                },
            },
            GuiAction::InvokeControl {
                revision,
                id: control_id,
                pane_id,
                confirmed,
            } => {
                let model = s
                    .state
                    .controls
                    .as_ref()
                    .ok_or("Desktop controls unavailable")?;
                let control = model
                    .control(&control_id)
                    .ok_or("Unknown desktop control")?;
                if model.revision != revision
                    || control.action != grid::GridControlAction::Core
                    || (control.confirmation && !confirmed)
                {
                    return Err("Desktop control changed or needs confirmation".into());
                }
                if frame.active_pane != Some(pane_id)
                    || !frame.panes.iter().any(|pane| pane.pane_id == pane_id)
                {
                    return Err("Stale desktop control target".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::InvokeControl {
                        revision,
                        id: control_id,
                        pane_id,
                        confirmed,
                        input_seq: input_seq(&mut s)?,
                    },
                }
            }
            GuiAction::SetCopyBuffer { text } => {
                if text.len() > s.limits.max_text_bytes as usize {
                    return Err("Copy text is too large".into());
                }
                Message::Action {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    action: GridAction::SetCopyBuffer { text },
                }
            }
            GuiAction::Resume { id: key, new_tab } => {
                if !s.sessions.iter().any(|entry| entry.row.id == key) {
                    return Err("Session unavailable".into());
                }

                let activation_nonce = s.nonce_seed.hash_one((id, &frame.daemon_epoch));
                Message::Resume {
                    request_id: id,
                    daemon_epoch: frame.daemon_epoch.clone(),
                    session_key: key,
                    activation_nonce,
                    new_tab,
                }
            }
            GuiAction::QuitAll => Message::QuitAll {
                request_id: id,
                expected_epoch: frame.daemon_epoch.clone(),
                explicit_confirmation: true,
            },
            GuiAction::RefreshSessions => return Ok(()),
            GuiAction::SwitchHub { .. }
            | GuiAction::RefreshHubs
            | GuiAction::NewPaneWith { .. }
            | GuiAction::NewTabWith { .. } => return Err("Invalid hub action routing".into()),
        };
        self.outgoing
            .try_send(message)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) if pane_resize => RESIZE_QUEUE_FULL.to_owned(),
                _ => "Desktop action queue unavailable".to_owned(),
            })?;
        if let Some(attempt) = rename {
            // Replies are correlated by request ID. Clearing the published answer
            // here keeps an earlier attempt's answer from settling this one.
            s.rename_request = Some((id, attempt));
            s.state.rename_outcome = None;
        }
        if let Some(key) = resume_key {
            s.state.pending_resumes.insert(key.clone());
            s.resume_requests.insert(id, key);
            drop(s);
            wake(&self.shared);
        }
        Ok(())
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        let stream = {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(id) = request_id(&mut s) {
                let _ = self.outgoing.try_send(Message::Detach { request_id: id });
            }
            s.closed = true;
            s.stream.take()
        };
        if let Some(stream) = stream {
            cancel_pending(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn clipboard_target() -> grid::GridTarget {
        grid::GridTarget {
            daemon_epoch: "paste-epoch".into(),
            pane_id: 9,
            grid_epoch: 1,
        }
    }

    #[test]
    fn clipboard_agent_uses_canonical_claude_kind_despite_alice_display_name() {
        let value = serde_json::json!({
            "epoch": "paste-epoch",
            "agents": [{
                "pane_id": "p9",
                "agent": {"agent": "claude", "name": "Alice"},
                "display": {"agent": "Alice"},
                "label": "Alice",
            }],
        });
        assert_eq!(
            clipboard_agent_snapshot(&clipboard_target(), value).unwrap(),
            Some("claude".into())
        );
    }

    #[test]
    fn clipboard_agent_does_not_treat_shell_codex_label_as_a_kind() {
        for agents in [
            serde_json::json!([]),
            serde_json::json!([{
                "pane_id": "p9",
                "agent": null,
                "detected_agent": null,
                "display": {"agent": "codex"},
                "label": "codex",
            }]),
        ] {
            let value = serde_json::json!({"epoch": "paste-epoch", "agents": agents});
            assert_eq!(
                clipboard_agent_snapshot(&clipboard_target(), value).unwrap(),
                None
            );
        }
    }

    #[test]
    fn clipboard_agent_prefers_explicit_kind_then_detected_kind_for_the_target() {
        for (reported, expected) in [
            (serde_json::json!({"agent": "claude"}), "claude"),
            (serde_json::Value::Null, "codex"),
        ] {
            let value = serde_json::json!({
                "epoch": "paste-epoch",
                "agents": [
                    {"pane_id": "p8", "agent": {"agent": "opencode"}},
                    {
                        "pane_id": "p9",
                        "agent": reported,
                        "detected_agent": {"agent": "codex"},
                    },
                ],
            });
            assert_eq!(
                clipboard_agent_snapshot(&clipboard_target(), value).unwrap(),
                Some(expected.into())
            );
        }
    }

    #[test]
    fn clipboard_agent_rejects_wrong_epoch_or_invalid_snapshot() {
        for value in [
            serde_json::json!({"epoch": "another-daemon", "agents": []}),
            serde_json::json!({"epoch": "paste-epoch", "agents": "wrong shape"}),
            serde_json::json!({"agents": []}),
        ] {
            assert!(clipboard_agent_snapshot(&clipboard_target(), value).is_err());
        }
    }

    fn handle(counter: Arc<AtomicUsize>) -> (SessionsHandle, mpsc::Receiver<Message>) {
        let (sender, receiver) = mpsc::sync_channel(QUEUE);
        let shared = Arc::new(Mutex::new(Shared {
            endpoint: None,
            state: GuiState::default(),
            changed: false,
            closed: false,
            stream: None,
            repaint: Some(Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })),
            request_id: 1,
            input_seq: 0,
            limits: grid::GridLimits::default(),
            capabilities: Vec::new(),
            sessions: Vec::new(),
            nonce_seed: std::collections::hash_map::RandomState::new(),
            session_refresh: None,
            wake_writer: sender,
            session_generation: 0,
            resume_requests: BTreeMap::new(),
            rename_request: None,
        }));
        (SessionsHandle { shared }, receiver)
    }

    fn entry(title: &str) -> SessionEntry {
        SessionEntry {
            row: RecentRow {
                id: "synthetic-key".into(),
                title: title.into(),
                agent: "Codex".into(),
                project: "fixture".into(),
                activity: String::new(),
                activity_source: crate::desktop_sessions::ActivitySource::Unknown,
                message_count: None,
                resume_unavailable: None,
                generic_title: false,
                activity_at: None,
                stale: false,
            },
        }
    }

    #[test]
    fn unchanged_and_stale_index_results_do_not_repaint_or_replace_newer_rows() {
        let counter = Arc::new(AtomicUsize::new(0));
        let (handle, _) = handle(counter.clone());
        handle.publish_snapshot(
            vec![entry("latest")],
            SessionIndexState::Ready,
            Vec::new(),
            20,
        );
        handle.publish_snapshot(
            vec![entry("latest")],
            SessionIndexState::Ready,
            Vec::new(),
            21,
        );
        handle.publish_snapshot(
            vec![entry("stale")],
            SessionIndexState::Ready,
            Vec::new(),
            19,
        );
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        assert_eq!(
            handle.shared.lock().unwrap().state.recent[0].title,
            "latest"
        );
    }

    #[test]
    fn disconnect_wakes_an_idle_writer_without_waiting_for_another_user_action() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        disconnected(&handle.shared, false);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Detach { .. }
        ));
        assert!(handle.shared.lock().unwrap().closed);
    }

    #[test]
    fn configured_control_queue_rejects_missing_capability_local_stale_and_unconfirmed_actions() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        let parser = vt100::Parser::new(1, 1, 0);
        {
            let mut s = handle.shared.lock().unwrap();
            s.state.connection = ConnectionState::Connected;
            s.state.frame = Some(Arc::new(grid::GridFrame {
                daemon_epoch: "fixture".into(),
                view_revision: 1,
                viewport: grid::Viewport { cols: 1, rows: 1 },
                workspaces: Vec::new(),
                tabs: Vec::new(),
                pane_metadata: Vec::new(),
                active_workspace: Some(1),
                active_tab: Some(1),
                active_pane: Some(9),
                focus: grid::FocusState::default(),
                layouts: Vec::new(),
                panes: vec![grid::pane_from_screen(9, 1, 1, 1, parser.screen()).unwrap()],
            }));
            s.state.controls = Some(Arc::new(grid::GridControls {
                next_attention: None,
                revision: 42,
                toolbar_visible: true,
                toolbar_fkeys: true,
                prefix: "C-b".into(),
                buttons: vec![grid::GridControl {
                    id: "fixture-control".into(),
                    key: "F1".into(),
                    label: "close".into(),
                    label_zh_tw: "關閉".into(),
                    action: grid::GridControlAction::Core,
                    confirmation: true,
                }],
                bindings: Vec::new(),
            }));
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        let invoke = |revision, pane_id, confirmed| GuiAction::InvokeControl {
            revision,
            id: "fixture-control".into(),
            pane_id,
            confirmed,
        };
        assert!(backend.send(invoke(42, 9, true)).is_err());
        handle
            .shared
            .lock()
            .unwrap()
            .capabilities
            .push("controls".into());
        assert!(backend.send(invoke(41, 9, true)).is_err());
        assert!(backend.send(invoke(42, 3, true)).is_err());
        assert!(backend.send(invoke(42, 9, false)).is_err());
        assert!(receiver.try_recv().is_err());
        backend.send(invoke(42, 9, true)).unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Action {
                action: GridAction::InvokeControl {
                    input_seq: 1,
                    confirmed: true,
                    ..
                },
                ..
            }
        ));
        {
            let mut s = handle.shared.lock().unwrap();
            Arc::make_mut(s.state.controls.as_mut().unwrap()).buttons[0].action =
                grid::GridControlAction::Copy { page_up: false };
        }
        assert!(backend.send(invoke(42, 9, true)).is_err());
        {
            let mut s = handle.shared.lock().unwrap();
            let control = &mut Arc::make_mut(s.state.controls.as_mut().unwrap()).buttons[0];
            control.action = grid::GridControlAction::Core;
            control.confirmation = false;
            Arc::make_mut(s.state.controls.as_mut().unwrap()).next_attention =
                Some("fixture-control".into());
        }
        backend.send(invoke(42, 9, false)).unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Action {
                action: GridAction::InvokeControl {
                    input_seq: 2,
                    confirmed: false,
                    ..
                },
                ..
            }
        ));
        assert!(
            backend
                .send(GuiAction::SetCopyBuffer {
                    text: "x".repeat(grid::GridLimits::default().max_text_bytes as usize + 1)
                })
                .is_err()
        );
        backend
            .send(GuiAction::SetCopyBuffer {
                text: "explicit selection".into(),
            })
            .unwrap();
        assert!(
            matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::SetCopyBuffer { text }, .. } if text == "explicit selection")
        );
        assert!(receiver.try_recv().is_err());
    }

    /// One workspace with one tab (4) and its pane, so rename actions resolve.
    fn rename_frame() -> grid::GridFrame {
        let parser = vt100::Parser::new(1, 1, 0);
        grid::GridFrame {
            daemon_epoch: "rename-fixture".into(),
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
            pane_metadata: Vec::new(),
            active_workspace: Some(11),
            active_tab: Some(4),
            active_pane: Some(9),
            focus: grid::FocusState::default(),
            layouts: Vec::new(),
            panes: vec![grid::pane_from_screen(9, 1, 1, 1, parser.screen()).unwrap()],
        }
    }

    #[test]
    fn pane_resize_maps_absolute_boundary_and_is_silent_without_capability() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        let mut frame = rename_frame();
        frame.viewport = grid::Viewport { cols: 81, rows: 41 };
        frame.layouts = vec![
            grid::PaneRect {
                pane_id: 9,
                tab_id: 4,
                col: 0,
                row: 0,
                cols: 40,
                rows: 41,
            },
            grid::PaneRect {
                pane_id: 3,
                tab_id: 4,
                col: 41,
                row: 0,
                cols: 40,
                rows: 41,
            },
        ];
        {
            let mut s = handle.shared.lock().unwrap();
            s.state.connection = ConnectionState::Connected;
            s.state.frame = Some(Arc::new(frame));
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        let resize = |tab_id, pane_id, other_pane_id, position| GuiAction::ResizePane {
            tab_id,
            pane_id,
            other_pane_id,
            dir: crate::layout::Dir::H,
            position,
        };
        backend.send(resize(4, 9, 3, Some(48.5))).unwrap();
        assert!(receiver.try_recv().is_err());
        handle
            .shared
            .lock()
            .unwrap()
            .capabilities
            .push("pane_resize".into());
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            assert!(backend.send(resize(4, 9, 3, Some(value))).is_err());
        }
        for (tab, a, b) in [(99, 9, 3), (4, 99, 3), (4, 9, 99), (4, 9, 9)] {
            assert!(backend.send(resize(tab, a, b, None)).is_err());
        }
        assert!(receiver.try_recv().is_err());
        for position in [Some(48.5), None] {
            backend.send(resize(4, 9, 3, position)).unwrap();
            assert!(matches!(receiver.try_recv().unwrap(), Message::Action {
                daemon_epoch,
                action: GridAction::ResizePane { tab_id: 4, pane_id: 9, other_pane_id: 3, dir: crate::layout::Dir::H, position: actual },
                ..
            } if daemon_epoch == "rename-fixture" && actual == position));
        }
        assert!(receiver.try_recv().is_err());
        // Exercise the real bounded backend queue, not only a host fake.
        for _ in 0..QUEUE {
            backend.send(resize(4, 9, 3, Some(48.5))).unwrap();
        }
        assert_eq!(
            backend.send(resize(4, 9, 3, Some(49.5))).unwrap_err(),
            RESIZE_QUEUE_FULL
        );
        drop(receiver);
        assert_eq!(
            backend.send(resize(4, 9, 3, Some(49.5))).unwrap_err(),
            "Desktop action queue unavailable"
        );
    }

    #[test]
    fn rename_actions_map_to_stable_ids_validate_names_and_require_the_capability() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        {
            let mut s = handle.shared.lock().unwrap();
            s.state.connection = ConnectionState::Connected;
            s.state.frame = Some(Arc::new(rename_frame()));
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        let tab = |tab_id, name: &str| GuiAction::RenameTab {
            tab_id,
            name: name.into(),
        };
        let workspace = |workspace_id, name: &str| GuiAction::RenameWorkspace {
            workspace_id,
            name: name.into(),
        };
        // The daemon only negotiates capabilities the client advertised, so an
        // unadvertised capability must fail locally instead of silently dropping.
        assert!(backend.send(tab(4, "Build")).is_err());
        handle
            .shared
            .lock()
            .unwrap()
            .capabilities
            .push("rename".into());
        assert!(backend.send(tab(99, "Build")).is_err());
        assert!(backend.send(workspace(99, "Build")).is_err());
        assert!(backend.send(tab(4, "  padded ")).is_err());
        assert!(backend.send(tab(4, "")).is_err());
        assert!(
            backend
                .send(tab(4, &"x".repeat(grid::MAX_DISPLAY_NAME_BYTES + 1)))
                .is_err()
        );
        assert!(backend.send(workspace(11, "control\0char")).is_err());
        assert!(receiver.try_recv().is_err());
        backend.send(tab(4, "Build")).unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Action {
                action: GridAction::RenameTab { tab_id: 4, name },
                ..
            } if name == "Build"
        ));
        backend.send(workspace(11, "主工作區")).unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Action {
                action: GridAction::RenameWorkspace { workspace_id: 11, name },
                ..
            } if name == "主工作區"
        ));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn close_tab_requires_confirmation_a_live_tab_and_the_capability() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        {
            let mut s = handle.shared.lock().unwrap();
            s.state.connection = ConnectionState::Connected;
            s.state.frame = Some(Arc::new(rename_frame()));
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        let close = |tab_id, confirmed| GuiAction::CloseTab { tab_id, confirmed };
        // Unadvertised capability fails locally, mirroring the rename test.
        assert!(backend.send(close(4, true)).is_err());
        handle
            .shared
            .lock()
            .unwrap()
            .capabilities
            .push("close_tab".into());
        assert!(backend.send(close(4, false)).is_err());
        assert!(backend.send(close(99, true)).is_err());
        assert!(receiver.try_recv().is_err());
        backend.send(close(4, true)).unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Action {
                action: GridAction::CloseTab {
                    tab_id: 4,
                    confirmed: true,
                },
                ..
            }
        ));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn profile_actions_require_capability_and_preserve_legacy_none() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        {
            let mut s = handle.shared.lock().unwrap();
            s.state.connection = ConnectionState::Connected;
            s.state.frame = Some(Arc::new(rename_frame()));
            s.capabilities = vec!["new_pane".into(), "new_tab".into()];
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        assert!(
            backend
                .send(GuiAction::NewPaneWith {
                    profile: Some("account-a".into())
                })
                .is_err()
        );
        assert!(receiver.try_recv().is_err());
        backend.send(GuiAction::NewPane).unwrap();
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Action {
                action: GridAction::NewPane { profile: None, .. },
                ..
            }
        ));
        handle
            .shared
            .lock()
            .unwrap()
            .capabilities
            .push("profile".into());
        backend
            .send(GuiAction::NewPaneWith {
                profile: Some("account-a".into()),
            })
            .unwrap();
        assert!(
            matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::NewPane { profile: Some(profile), .. }, .. } if profile == "account-a")
        );
        backend
            .send(GuiAction::NewTabWith {
                profile: Some("account-b".into()),
            })
            .unwrap();
        assert!(
            matches!(receiver.try_recv().unwrap(), Message::Action { action: GridAction::NewTab { profile: Some(profile), .. }, .. } if profile == "account-b")
        );
    }

    #[test]
    fn repeated_activation_queues_only_one_resume_until_the_reply() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        {
            let mut state = handle.shared.lock().unwrap();
            state.state.connection = ConnectionState::Connected;
            state.capabilities = vec!["resume".into()];
            state.sessions = vec![entry("Synthetic conversation")];
            state.state.frame = Some(Arc::new(grid::GridFrame {
                daemon_epoch: "synthetic-daemon".into(),
                view_revision: 1,
                viewport: grid::Viewport { cols: 80, rows: 24 },
                workspaces: Vec::new(),
                tabs: Vec::new(),
                pane_metadata: Vec::new(),
                active_workspace: None,
                active_tab: None,
                active_pane: None,
                focus: grid::FocusState::default(),
                layouts: Vec::new(),
                panes: Vec::new(),
            }));
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        let action = || GuiAction::Resume {
            id: "synthetic-key".into(),
            new_tab: false,
        };
        assert!(backend.send(action()).is_ok());
        assert!(backend.send(action()).is_err());
        let Message::Resume { request_id, .. } = receiver.try_recv().unwrap() else {
            panic!("expected a single resume request");
        };
        assert!(receiver.try_recv().is_err());
        assert!(
            backend
                .poll()
                .unwrap()
                .pending_resumes
                .contains("synthetic-key")
        );
        let mut reply = grid::GridReply {
            request_id: request_id + 1,
            view_revision: 1,
            workspace_id: None,
            pane_id: None,
            status: grid::DeliveryStatus::Delivered,
            error: None,
        };
        {
            let mut state = handle.shared.lock().unwrap();
            assert!(!state.finish_resume(&reply));
            reply.request_id = request_id;
            reply.status = grid::DeliveryStatus::DeliveryUncertain;
            assert!(!state.finish_resume(&reply));
            assert!(state.state.pending_resumes.contains("synthetic-key"));
        }
        assert!(backend.send(action()).is_err());
        reply.status = grid::DeliveryStatus::Delivered;
        assert!(handle.shared.lock().unwrap().finish_resume(&reply));
        assert!(backend.send(action()).is_ok());
        assert!(matches!(
            receiver.try_recv().unwrap(),
            Message::Resume { .. }
        ));
    }

    #[test]
    fn rename_answers_are_matched_by_request_id_and_only_the_latest_attempt_settles() {
        let (handle, receiver) = handle(Arc::new(AtomicUsize::new(0)));
        {
            let mut s = handle.shared.lock().unwrap();
            s.state.connection = ConnectionState::Connected;
            s.capabilities.push("rename".into());
            s.state.frame = Some(Arc::new(rename_frame()));
        }
        let mut backend = Backend {
            outgoing: handle.shared.lock().unwrap().wake_writer.clone(),
            shared: handle.shared.clone(),
        };
        let attempt = |name: &str| RenameAttempt {
            target: grid::RenameTarget::Window,
            id: 4,
            name: name.into(),
        };
        let reply = |request_id, status, error| grid::GridReply {
            request_id,
            view_revision: 1,
            workspace_id: Some(11),
            pane_id: None,
            status,
            error,
        };
        let request_of = |receiver: &mpsc::Receiver<Message>| match receiver.try_recv().unwrap() {
            Message::Action {
                request_id,
                action: GridAction::RenameTab { .. },
                ..
            } => request_id,
            _ => panic!("expected a rename action"),
        };
        let rejected = grid::DeliveryStatus::Rejected;
        let invalid = Some(grid::GridError::InvalidRequest);

        backend
            .send(GuiAction::RenameTab {
                tab_id: 4,
                name: "Taken".into(),
            })
            .unwrap();
        let first = request_of(&receiver);
        backend
            .send(GuiAction::RenameTab {
                tab_id: 4,
                name: "Build".into(),
            })
            .unwrap();
        let second = request_of(&receiver);

        // The first attempt was superseded, so its answer cannot settle the second.
        assert!(
            !handle
                .shared
                .lock()
                .unwrap()
                .finish_rename(&reply(first, rejected, invalid))
        );
        assert!(handle.shared.lock().unwrap().state.rename_outcome.is_none());

        // The latest attempt's answer is published once, against that attempt.
        assert!(
            handle
                .shared
                .lock()
                .unwrap()
                .finish_rename(&reply(second, rejected, invalid))
        );
        assert!(!handle.shared.lock().unwrap().finish_rename(&reply(
            second,
            grid::DeliveryStatus::Delivered,
            None
        )));
        wake(&handle.shared);
        let state = backend.poll().unwrap();
        assert_eq!(
            state.rename_outcome,
            Some(RenameOutcome {
                attempt: attempt("Build"),
                reply: RenameReply::Rejected(grid::GridError::InvalidRequest),
            })
        );

        // Sending again clears the published answer before the new one arrives.
        backend
            .send(GuiAction::RenameTab {
                tab_id: 4,
                name: "Build".into(),
            })
            .unwrap();
        assert!(handle.shared.lock().unwrap().state.rename_outcome.is_none());
        let third = request_of(&receiver);
        assert!(handle.shared.lock().unwrap().finish_rename(&reply(
            third,
            grid::DeliveryStatus::Delivered,
            None
        )));
        assert_eq!(
            handle.shared.lock().unwrap().state.rename_outcome,
            Some(RenameOutcome {
                attempt: attempt("Build"),
                reply: RenameReply::Applied,
            })
        );

        // An ambiguous delivery is reported as uncertain, never as applied.
        backend
            .send(GuiAction::RenameTab {
                tab_id: 4,
                name: "Maybe".into(),
            })
            .unwrap();
        let fourth = request_of(&receiver);
        assert!(handle.shared.lock().unwrap().finish_rename(&reply(
            fourth,
            grid::DeliveryStatus::DeliveryUncertain,
            None
        )));
        assert_eq!(
            handle
                .shared
                .lock()
                .unwrap()
                .state
                .rename_outcome
                .as_ref()
                .map(|outcome| outcome.reply.clone()),
            Some(RenameReply::Uncertain)
        );

        // A rejection without an error code is still a rejection, not uncertain.
        backend
            .send(GuiAction::RenameTab {
                tab_id: 4,
                name: "Nope".into(),
            })
            .unwrap();
        let fifth = request_of(&receiver);
        assert!(handle.shared.lock().unwrap().finish_rename(&reply(
            fifth,
            grid::DeliveryStatus::Rejected,
            None
        )));
        assert_eq!(
            handle
                .shared
                .lock()
                .unwrap()
                .state
                .rename_outcome
                .as_ref()
                .map(|outcome| outcome.reply.clone()),
            Some(RenameReply::Rejected(grid::GridError::InvalidRequest))
        );
    }
}
