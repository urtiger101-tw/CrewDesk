//! Private native-grid client. All socket operations run on worker threads.
use crate::desktop_model::{
    AgentRow, AppClipboard, ConnectionState, DecodedImagePreview, DesktopBackend, GuiAction,
    GuiState, ImagePreviewSnapshot, RESIZE_QUEUE_FULL, RecentRow, RenameAttempt, RenameOutcome,
    RenameReply, SessionIndexState,
};
use crate::desktop_protocol::{self as grid, GridAction, GridClientMessage as Message};
use crate::proto::{ClientMsg, Command, ServerMsg};
use interprocess::local_socket::Stream;
use std::collections::BTreeMap;
use std::hash::BuildHasher;
use std::sync::{Arc, Mutex, mpsc};

mod reader;
mod send;
use self::send::{input_message, pane_message, view_message, workspace_message};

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

/// How a connection reaches its hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attach {
    /// First connection of a window: start the local hub if needed and make sure a
    /// workspace exists.
    Launch,
    /// Reconnection: attach only to a hub that is already running, change nothing.
    Existing,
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

fn startup(shared: &Arc<Mutex<Shared>>, cwd: Option<String>) -> Result<(), ()> {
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
                cwd,
                env: BTreeMap::new(),
                command: None,
                profile: None,
                account: None,
                focus: true,
            }),
        )?;
    }
    Ok(())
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
        Self::start(target, source, Attach::Launch)
    }

    /// Attach again to the local hub after the connection dropped. Unlike `new`, this never
    /// starts a hub and never creates a workspace: when no hub is running, the attempt ends
    /// `Unavailable` and the caller may try again later.
    pub fn reconnect_local() -> anyhow::Result<Self> {
        Self::start(HubTarget::Local, None, Attach::Existing)
    }

    fn start(
        target: HubTarget,
        source: Option<Arc<dyn SessionSource>>,
        attach: Attach,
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
        // Capture the GUI's launch directory before starting the connection worker.
        let startup_cwd = match &target {
            HubTarget::Local => std::env::current_dir()
                .ok()
                .map(|cwd| cwd.to_string_lossy().into_owned()),
            HubTarget::Lan { .. } => None,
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
            let launch = attach == Attach::Launch;
            if launch && startup(&worker_shared, startup_cwd).is_err() {
                disconnected(&worker_shared, true);
                return;
            }
            let stream =
                match crate::client::connect_to(endpoint.as_deref(), launch, crate::i18n::Lang::En)
                {
                    Ok(s) => Arc::new(s),
                    Err(_) => {
                        disconnected(&worker_shared, true);
                        return;
                    }
                };
            if !install_stream(&worker_shared, stream.clone()) {
                return;
            }
            let is_local = worker_shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .endpoint
                .is_none();
            let mut optional_capabilities = [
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
                "account",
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
                "patch",
                "compact",
            ]
            .map(str::to_owned)
            .to_vec();
            if is_local {
                optional_capabilities.push("image_previews".into());
            }
            optional_capabilities.push("agent_sessions".into());
            let hello = grid::GridHello {
                optional_capabilities,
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
            std::thread::spawn(move || reader::reader(reader_shared, reader_stream, writer, hello));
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
        let (action, profile, account) = match action {
            GuiAction::NewPaneWith { profile, account } => (GuiAction::NewPane, profile, account),
            GuiAction::NewTabWith { profile, account } => (GuiAction::NewTab, profile, account),
            GuiAction::SwitchHub { .. } | GuiAction::RefreshHubs | GuiAction::RestartHub { .. } => {
                return Err("Hub selection is managed by the hub set".into());
            }
            action => (action, None, None),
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
        // An older hub would ignore the account and start the default login instead.
        if account.is_some() && !s.capabilities.iter().any(|cap| cap == "account") {
            return Err("Accounts are not supported by this hub".into());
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
            GuiAction::NewPane | GuiAction::NewPaneAt { .. } => "new_pane",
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
            | GuiAction::RestartHub { .. }
            | GuiAction::RefreshHubs
            | GuiAction::NewPaneWith { .. }
            | GuiAction::NewTabWith { .. } => return Err("Invalid hub action routing".into()),
        };
        if !s.capabilities.iter().any(|item| item == capability) {
            return Err("Desktop action is not supported by the daemon".into());
        }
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
            GuiAction::RefreshSessions => return Ok(()),
            GuiAction::SwitchHub { .. }
            | GuiAction::RestartHub { .. }
            | GuiAction::RefreshHubs
            | GuiAction::NewPaneWith { .. }
            | GuiAction::NewTabWith { .. } => return Err("Invalid hub action routing".into()),
            action @ (GuiAction::TextCommit { .. }
            | GuiAction::Paste { .. }
            | GuiAction::Key { .. }
            | GuiAction::Pointer { .. }
            | GuiAction::Composition { .. }
            | GuiAction::History { .. }) => input_message(&mut s, &frame, id, action)?,
            action @ (GuiAction::FocusPane { .. }
            | GuiAction::SwitchTab { .. }
            | GuiAction::Resize { .. }) => view_message(&mut s, &frame, id, action)?,
            action @ (GuiAction::NewPane
            | GuiAction::NewPaneAt { .. }
            | GuiAction::NewTab
            | GuiAction::ClosePane { .. }
            | GuiAction::CloseTab { .. }
            | GuiAction::ResizePane { .. }
            | GuiAction::SwapPanes { .. }) => pane_message(&frame, id, profile, account, action)?,
            action @ (GuiAction::RenameTab { .. }
            | GuiAction::RenameWorkspace { .. }
            | GuiAction::Layout { .. }
            | GuiAction::ToggleAutofocus
            | GuiAction::InvokeControl { .. }
            | GuiAction::SetCopyBuffer { .. }
            | GuiAction::Resume { .. }
            | GuiAction::QuitAll) => workspace_message(&mut s, &frame, id, action)?,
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
mod tests;
