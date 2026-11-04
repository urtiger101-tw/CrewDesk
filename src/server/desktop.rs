//! Private native-grid subscriptions. ANSI clients never enter this module.
//!
//! State owns identities and capacity-one notifications; a connection worker owns
//! serialization and writes. Every replacement is a new Full stream at sequence 1.
use super::autofocus::{self, Candidate, ClientFocus, Edge, Policy, Viewer, decide, eligible};
use super::{Shared, State};
use crate::desktop_protocol::{self as grid, *};
use crate::proto::{ClientMsg, ServerMsg};
use interprocess::local_socket::Stream;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

const CAPABILITIES: &[&str] = &[
    "full",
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
    "layout",
    "autofocus",
    "resume",
    "quit_all",
    "controls",
];
const METADATA_ITEMS: usize = 256;
const METADATA_BYTES: usize = 256;
const RESUME_RECEIPTS: usize = 256;
const SESSION_KEY_BYTES: usize = 256;
/// ANSI connection IDs stay in the lower half; native viewers use the upper half.
pub(crate) const NATIVE_VIEWER_BIT: usize = 1usize << (usize::BITS - 1);

fn native_viewer_id(client: u64) -> usize {
    // Registration validates the connection ID once before constructing a subscription.
    NATIVE_VIEWER_BIT | client as usize
}

fn refresh_focus_queue(
    focus: &mut ClientFocus,
    fresh: &[Edge],
    panes: &[Candidate],
    viewer: &Viewer,
    policy: Policy,
) {
    focus.queue.retain(|edge| {
        panes
            .iter()
            .any(|pane| eligible(*edge, pane, viewer, policy))
    });
    for edge in fresh {
        if panes
            .iter()
            .any(|pane| eligible(*edge, pane, viewer, policy))
            && !focus.queue.contains(edge)
        {
            focus.queue.push(*edge);
        }
    }
}

struct ResumeReceipt {
    key: String,
    new_tab: bool,
    workspace: usize,
    reply: Option<GridReply>,
}

enum Wake {
    Dirty,
    Message(Box<GridClientMessage>),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PaneVersion {
    grid: u64,
    revision: u64,
    history: u64,
    size: (u16, u16),
    alternate: bool,
}

impl PaneVersion {
    fn new(size: (u16, u16), alternate: bool) -> Self {
        Self {
            grid: 1,
            revision: 1,
            history: 1,
            size,
            alternate,
        }
    }
}

struct Subscription {
    workspace: usize,
    viewport: Viewport,
    limits: GridLimits,
    capabilities: Vec<String>,
    dirty: Arc<AtomicBool>,
    wake: mpsc::SyncSender<Wake>,
    closed: Arc<AtomicBool>,
    acknowledged: BTreeMap<usize, PaneVersion>,
    scroll: HashMap<usize, u32>,
    composition: Option<GridTarget>,
    input: InputSequence,
    focus: ClientFocus,
}

#[derive(Default)]
pub(crate) struct Hub {
    clients: HashMap<u64, Subscription>,
    panes: HashMap<usize, PaneVersion>,
    next_client: u64,
    view_revision: u64,
    native: HashMap<usize, Viewport>,
    // Never evict a nonce during this daemon epoch: eviction could replay a spawn.
    resume_receipts: HashMap<u64, ResumeReceipt>,
}

impl Hub {
    /// Call at the render observation boundary after authoritative housekeeping.
    /// No capture, serialization, socket operation or blocking send occurs here.
    pub(crate) fn invalidate(&mut self) {
        self.view_revision = self.view_revision.saturating_add(1);
        self.clients.retain(|_, client| {
            if client.closed.load(Ordering::Acquire) {
                return false;
            }
            client.dirty.store(true, Ordering::Release);
            let _ = client.wake.try_send(Wake::Dirty);
            true
        });
    }

    /// Required at insertion, every parser operation and actual resize.
    pub(crate) fn pane_changed(
        &mut self,
        pane: usize,
        size: (u16, u16),
        alternate: bool,
        reset: bool,
    ) {
        let version = self
            .panes
            .entry(pane)
            .or_insert_with(|| PaneVersion::new(size, alternate));
        if reset || version.size != size || version.alternate != alternate {
            version.grid = version.grid.saturating_add(1);
        }
        version.revision = version.revision.saturating_add(1);
        version.history = version.history.saturating_add(1);
        version.size = size;
        version.alternate = alternate;
        self.invalidate();
    }

    pub(crate) fn native_viewport(&self, workspace: usize) -> Option<Viewport> {
        self.native.get(&workspace).copied()
    }

    pub(crate) fn pane_removed(&mut self, pane: usize) {
        self.panes.remove(&pane);
        for client in self.clients.values_mut() {
            client.acknowledged.remove(&pane);
            client.scroll.remove(&pane);
            client.focus.queue.retain(|edge| edge.pane != pane);
            if client.focus.prior == Some(pane) {
                client.focus.prior = None;
            }
            if client
                .focus
                .notified
                .is_some_and(|(target, _)| target == pane)
            {
                client.focus.notified = None;
            }
            if client
                .composition
                .as_ref()
                .is_some_and(|target| target.pane_id == pane as u64)
            {
                client.composition = None;
            }
        }
        self.invalidate();
    }

    pub(crate) fn clear_native_viewport(&mut self, workspace: usize) {
        self.native.remove(&workspace);
    }

    /// Workspace focus follows the existing policy: followers of the old shared
    /// workspace move together; independently attached workspaces remain attached.
    pub(crate) fn shared_workspace_changed(&mut self, previous: usize, selected: usize) {
        for client in self.clients.values_mut() {
            if client.workspace == previous && client.composition.is_none() {
                client.workspace = selected;
            }
        }
        self.invalidate();
    }

    pub(crate) fn autofocus_viewers(&self, sessions: &[super::Session]) -> Vec<Viewer> {
        let mut viewers: Vec<_> = self
            .clients
            .iter()
            .filter_map(|(&id, client)| {
                if client.closed.load(Ordering::Acquire) {
                    return None;
                }
                let session = sessions
                    .iter()
                    .find(|session| session.id == client.workspace)?;
                let window = session.windows.get(session.active)?;
                Some(Viewer {
                    id: native_viewer_id(id),
                    session: session.id,
                    window: window.id,
                    pane: window.active,
                    last_input: client.focus.last_input,
                    last_jump: client.focus.last_jump,
                    guarded: client.composition.is_some()
                        || client.scroll.iter().any(|(pane, offset)| {
                            *offset != 0
                                && if window.zoomed {
                                    *pane == window.active
                                } else {
                                    window.layout.contains(*pane)
                                }
                        }),
                })
            })
            .collect();
        viewers.sort_unstable_by_key(|viewer| viewer.id);
        viewers
    }

    /// Call with the pre-jump affected viewers, including native viewers, when a
    /// TUI or native action changes their shared tab/pane. No TUI ID is unwrapped.
    pub(crate) fn note_shared_jump(
        &mut self,
        affected: &[Viewer],
        pane: usize,
        automatic: bool,
        now: Instant,
    ) {
        for (&id, client) in &mut self.clients {
            let Some(viewer) = affected
                .iter()
                .find(|viewer| viewer.id == native_viewer_id(id))
            else {
                continue;
            };
            client.focus.prior = Some(viewer.pane);
            if automatic {
                client.focus.last_jump = Some(now);
            }
            client.focus.queue.retain(|edge| edge.pane != pane);
            client.focus.notified = None;
        }
    }
}

impl State {
    /// Runs before the ANSI-empty early return in the existing scheduler. Reuses
    /// its candidates, generation eligibility, ranking, typing/composition guards
    /// and idle/dwell policy. True means one jump occurred: re-observe next tick.
    pub(crate) fn desktop_autofocus_update(&mut self, fresh: &[Edge], now: Instant) -> bool {
        if self.cfg.auto_focus == autofocus::Mode::Off {
            for client in self.desktop.clients.values_mut() {
                client.focus.queue.clear();
                client.focus.notified = None;
            }
            return false;
        }
        if self.desktop.clients.is_empty() {
            return false;
        }
        let policy = Policy {
            mode: self.cfg.auto_focus,
            scope: self.cfg.auto_focus_scope,
            idle: Duration::from_millis(self.cfg.auto_focus_idle_ms),
            dwell: Duration::from_millis(self.cfg.auto_focus_dwell_ms),
        };
        let panes = self.autofocus_candidates();
        let mut ids: Vec<_> = self.desktop.clients.keys().copied().collect();
        ids.sort_unstable();
        // Root's helper combines ANSI and native viewers, making either client's
        // current typing/preedit/copy guard visible to the same decide() policy.
        let viewers = self.autofocus_viewers();
        for &id in &ids {
            let Some(viewer) = viewers
                .iter()
                .find(|viewer| viewer.id == native_viewer_id(id))
            else {
                continue;
            };
            let focus = &mut self.desktop.clients.get_mut(&id).unwrap().focus;
            refresh_focus_queue(focus, fresh, &panes, viewer, policy);
        }
        for id in ids {
            let viewers = self.autofocus_viewers();
            let Some(viewer) = viewers
                .iter()
                .find(|viewer| viewer.id == native_viewer_id(id))
            else {
                continue;
            };
            let focus = &self.desktop.clients[&id].focus;
            let (target, notice) = decide(&focus.queue, &panes, viewer, &viewers, policy, now);
            if let Some(pane) = target {
                let Some((si, wi)) = self.locate(pane) else {
                    continue;
                };
                let session = &self.sessions[si];
                let selected_workspace = session.id;
                let changes = session.active != wi
                    || session.windows[wi].active != pane
                    || session.windows[wi].zoomed;
                let affected: Vec<_> = viewers
                    .iter()
                    .copied()
                    .filter(|other| {
                        other.id == viewer.id || (changes && other.session == selected_workspace)
                    })
                    .collect();
                // Root returns before the old ANSI enqueue phase after this
                // jump. Preserve the same fresh edges for independent ANSI
                // viewers now, then consume the selected edge only where shared.
                for (&cid, client) in &mut self.clients {
                    if let Some(other) = viewers.iter().find(|other| other.id == cid) {
                        refresh_focus_queue(&mut client.focus, fresh, &panes, other, policy);
                    }
                }
                // Preserve the existing TUI prior/dwell behavior for an actual
                // shared view change initiated by this native viewer.
                for other in &affected {
                    if let Some(client) = self.clients.get_mut(&other.id) {
                        client.focus.prior = Some(other.pane);
                        client.focus.last_jump = Some(now);
                        client.focus.queue.retain(|edge| edge.pane != pane);
                        client.focus.notified = None;
                    }
                }
                self.desktop.note_shared_jump(&affected, pane, true, now);
                self.desktop.clients.get_mut(&id).unwrap().workspace = selected_workspace;
                self.sessions[si].windows[wi].zoomed = false;
                self.focus_pane(pane);
                self.mark_dirty();
                self.desktop.invalidate();
                return true;
            }
            if let Some(edge) = notice {
                self.desktop.clients.get_mut(&id).unwrap().focus.notified =
                    Some((edge.pane, edge.generation));
            }
        }
        false
    }

    /// A native explicit foreground resize uses the same authoritative relayout
    /// body. layout_rects/visible_rects must honor Hub::native_viewport without
    /// TUI chrome; an explicit TUI resize clears that marker before relayout.
    pub(crate) fn desktop_resize(
        &mut self,
        workspace: usize,
        viewport: Viewport,
    ) -> Result<(), GridError> {
        let limits = GridLimits::default();
        if viewport.cols == 0
            || viewport.rows == 0
            || viewport.cols > limits.max_cols
            || viewport.rows > limits.max_rows
        {
            return Err(GridError::InvalidGeometry);
        }
        let si = self
            .sessions
            .iter()
            .position(|session| session.id == workspace)
            .ok_or(GridError::StaleTarget)?;
        self.desktop.native.insert(workspace, viewport);
        self.sessions[si].cols = viewport.cols;
        self.sessions[si].rows = viewport.rows;
        self.relayout(si);
        Ok(())
    }
}

/// Owns the exact accepted connection until all in-flight Read/Write calls return.
/// No raw handle is converted into an owning File/OwnedHandle or closed manually.
struct Connection {
    stream: Arc<Stream>,
    closed: Arc<AtomicBool>,
    deadline: Mutex<Option<Instant>>,
    timer: Condvar,
    wake: mpsc::SyncSender<Wake>,
}

impl Connection {
    fn arm(&self, deadline: Option<Instant>) {
        *self.deadline.lock().unwrap_or_else(|e| e.into_inner()) = deadline;
        self.timer.notify_one();
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        // Closed is visible before cancellation. Reader/writer retain their Arc
        // and stack-owned I/O buffers until the library completes the operation.
        cancel_owned_stream(&self.stream);
        self.timer.notify_one();
        let _ = self.wake.try_send(Wake::Closed);
    }

    fn write(&self, message: GridServerMessage, limit: u32) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "grid detached"));
        }
        let mut writer = &*self.stream;
        grid::write_frame(&mut writer, &ServerMsg::Grid(Box::new(message)), limit)
    }
}

#[cfg(windows)]
fn cancel_owned_stream(stream: &Stream) {
    use std::os::windows::io::{AsHandle, AsRawHandle};
    use windows_sys::Win32::System::IO::CancelIoEx;
    use windows_sys::Win32::System::Pipes::DisconnectNamedPipe;
    let Stream::NamedPipe(pipe) = stream;
    let borrowed = pipe.as_handle();
    let handle = borrowed.as_raw_handle();
    // SAFETY: borrowed refers only to this accepted server pipe instance and its
    // owning Arc remains alive. Null OVERLAPPED cancels all its outstanding I/O.
    // interprocess uses ReadFileEx/WriteFileEx, so CancelSynchronousIo is wrong.
    unsafe {
        CancelIoEx(handle, std::ptr::null());
        DisconnectNamedPipe(handle);
    }
}

#[cfg(unix)]
fn cancel_owned_stream(stream: &Stream) {
    let Stream::UdSocket(socket) = stream;
    // shutdown affects this socket only and interrupts concurrent reads/writes;
    // inner() borrows the existing owner instead of manufacturing another one.
    let _ = socket.inner().shutdown(std::net::Shutdown::Both);
}

fn watch_deadline(connection: Arc<Connection>) {
    let mut deadline = connection
        .deadline
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    loop {
        if connection.closed.load(Ordering::Acquire) {
            return;
        }
        if let Some(at) = *deadline {
            let remaining = at.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                drop(deadline);
                connection.close();
                return;
            }
            deadline = connection
                .timer
                .wait_timeout(deadline, remaining)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        } else {
            deadline = connection
                .timer
                .wait(deadline)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

struct CapturedPane {
    id: usize,
    version: PaneVersion,
    scroll: u32,
    screen: vt100::Screen,
}

struct Capture {
    frame: GridFrame,
    panes: Vec<CapturedPane>,
    controls: Option<GridControls>,
}

/// Resolve only configured commands. Native presentation never receives their text.
fn control_action(line: &str) -> (GridControlAction, bool, Option<crate::commands::Cmd>) {
    use crate::commands::{self, Cmd};
    let mut parsed = commands::parse(line);
    let mut confirmation = false;
    for _ in 0..8 {
        if let Ok(Cmd::ConfirmBefore { command, .. }) = parsed {
            confirmation = true;
            parsed = commands::parse(&command);
        } else {
            break;
        }
    }
    let Ok(command) = parsed else {
        return (
            GridControlAction::Unavailable {
                reason: "Configured command is invalid".into(),
            },
            false,
            None,
        );
    };
    let action = match &command {
        Cmd::SplitWindow { .. }
        | Cmd::NewWindow { .. }
        | Cmd::Zoom
        | Cmd::NextPane
        | Cmd::LastPane
        | Cmd::SelectPane(_)
        | Cmd::NextWindow
        | Cmd::PrevWindow
        | Cmd::SelectWindow(_)
        | Cmd::SelectLayout(_)
        | Cmd::NextLayout
        | Cmd::ToggleAutoFocus
        | Cmd::ResizePane(..)
        | Cmd::SwapPane { .. }
        | Cmd::MoveWindow { .. }
        | Cmd::PasteBuffer
        | Cmd::KillPane => GridControlAction::Core,
        Cmd::CopyMode { page_up } => GridControlAction::Copy { page_up: *page_up },
        Cmd::ChooseTree => GridControlAction::Choose {
            windows_only: false,
        },
        Cmd::ChooseWindow => GridControlAction::Choose { windows_only: true },
        Cmd::ToggleSidebar => GridControlAction::ToggleSidebar,
        Cmd::Detach => GridControlAction::Detach,
        Cmd::Set(key, value) if key.replace('_', "-") == "toolbar" => match value.as_str() {
            "on" | "true" | "1" => GridControlAction::SetToolbar { visible: true },
            "off" | "false" | "0" => GridControlAction::SetToolbar { visible: false },
            _ => GridControlAction::Unavailable {
                reason: "Unsupported toolbar setting".into(),
            },
        },
        _ => GridControlAction::Unavailable {
            reason: "This configured command is unavailable in CrewDesk".into(),
        },
    };
    confirmation |= matches!(command, Cmd::KillPane);
    (action, confirmation, Some(command))
}

fn controls(
    state: &State,
) -> Result<(GridControls, BTreeMap<String, crate::commands::Cmd>), GridError> {
    if state.bindings.len() > METADATA_ITEMS {
        return Err(GridError::LimitExceeded);
    }
    let ascii = crate::theme::Theme::resolve(&state.cfg.theme, &Default::default()).ascii;
    let english = crate::render::toolbar_items(&state.cfg, crate::i18n::Lang::En, ascii);
    let chinese = crate::render::toolbar_items(&state.cfg, crate::i18n::Lang::ZhTw, ascii);
    let mut model = GridControls {
        revision: 1,
        toolbar_visible: state.cfg.toolbar,
        toolbar_fkeys: state.cfg.toolbar_fkeys,
        prefix: state.cfg.prefix_name(),
        buttons: Vec::with_capacity(english.len()),
        bindings: Vec::with_capacity(state.bindings.len()),
    };
    let mut commands = BTreeMap::new();
    let mut fingerprint = Sha256::new();
    for (index, (en, zh)) in english.into_iter().zip(chinese).enumerate() {
        let id = format!("toolbar:{index}");
        let (action, confirmation, command) = control_action(&en.command);
        fingerprint.update((en.command.len() as u64).to_le_bytes());
        fingerprint.update(en.command.as_bytes());
        if let Some(command) = command {
            commands.insert(id.clone(), command);
        }
        model.buttons.push(GridControl {
            id,
            key: en.key,
            label: bounded_metadata(&en.label),
            label_zh_tw: bounded_metadata(&zh.label),
            action,
            confirmation,
        });
    }
    for (index, (key, line)) in state.bindings.iter().enumerate() {
        let id = format!("binding:{index}");
        let (action, confirmation, command) = control_action(line);
        fingerprint.update((line.len() as u64).to_le_bytes());
        fingerprint.update(line.as_bytes());
        if let Some(command) = command {
            commands.insert(id.clone(), command);
        }
        model.bindings.push(GridBinding {
            key: key.clone(),
            control: GridControl {
                id,
                key: key.clone(),
                label: bounded_metadata(key),
                label_zh_tw: bounded_metadata(key),
                action,
                confirmation,
            },
        });
    }
    let mut serialized = Fingerprint(fingerprint);
    serde_json::to_writer(&mut serialized, &model).map_err(|_| GridError::InvalidRequest)?;
    let hash = serialized.0.finalize();
    model.revision = u64::from_le_bytes(hash[..8].try_into().unwrap()).max(1);
    model.validate()?;
    Ok((model, commands))
}

fn bounded_metadata(value: &str) -> String {
    value
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .scan(0usize, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= METADATA_BYTES).then_some(c)
        })
        .collect()
}

fn capture(shared: &Shared, id: u64) -> Result<Capture, GridError> {
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    let controls = if state
        .desktop
        .clients
        .get(&id)
        .is_some_and(|client| client.capabilities.iter().any(|value| value == "controls"))
    {
        Some(controls(&state)?.0)
    } else {
        None
    };
    let autofocus_enabled = state.cfg.auto_focus != autofocus::Mode::Off;
    let workspace = state
        .desktop
        .clients
        .get(&id)
        .ok_or(GridError::StaleTarget)?
        .workspace;
    let si = state
        .sessions
        .iter()
        .position(|s| s.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    let wi = state.sessions[si].active;
    let window = state.sessions[si]
        .windows
        .get(wi)
        .ok_or(GridError::StaleTarget)?;
    let visible: Vec<usize> = if window.zoomed {
        vec![window.active]
    } else {
        window.panes()
    };
    let limits = &state.desktop.clients[&id].limits;
    if visible.len() > usize::from(limits.max_panes)
        || state.sessions.len() > METADATA_ITEMS
        || state
            .sessions
            .iter()
            .map(|s| s.windows.len())
            .sum::<usize>()
            > METADATA_ITEMS
    {
        return Err(GridError::LimitExceeded);
    }
    let mut pane_metadata = Vec::with_capacity(visible.len());
    for &pane in &visible {
        let source = state.panes.get(&pane).ok_or(GridError::StaleTarget)?;
        let explicit = source.agent.as_ref();
        let kind = explicit
            .map(|a| a.agent.as_str())
            .or_else(|| source.detected_agent.as_ref().map(|a| a.agent.as_str()));
        let presentation = state.metadata.presentation(
            crate::metadata::Key::Pane(pane),
            Instant::now(),
            kind,
            explicit.map(|a| a.source.as_str()),
        );
        // Use structured presentation/name/label fallbacks, excluding OSC hints,
        // screen contents, report messages and template-expanded tool metadata.
        let title = presentation
            .title
            .as_deref()
            .or(presentation.display_agent.as_deref())
            .or_else(|| explicit.and_then(|a| a.name.as_deref()))
            .or(kind)
            .or(source.label.as_deref())
            .unwrap_or(&window.name);
        let agent = presentation
            .display_agent
            .as_deref()
            .or_else(|| explicit.and_then(|a| a.name.as_deref()))
            .or(kind)
            .map(bounded_metadata)
            .filter(|value| !value.is_empty());
        let semantic = crate::semantic::pane(source, &state.cfg);
        pane_metadata.push(PaneMeta {
            pane_id: pane as u64,
            title: bounded_metadata(title),
            agent,
            state: match semantic.status {
                crate::api::Status::Idle => PaneState::Idle,
                crate::api::Status::Working => PaneState::Working,
                crate::api::Status::Blocked => PaneState::Blocked,
                crate::api::Status::Done => PaneState::Done,
                crate::api::Status::Unknown => PaneState::Unknown,
            },
            autofocus: autofocus_enabled && !source.auto_focus_disabled,
        });
    }
    let State {
        desktop,
        sessions,
        panes,
        events,
        ..
    } = &mut *state;
    let client = desktop.clients.get_mut(&id).ok_or(GridError::StaleTarget)?;
    let session = &sessions[si];
    let window = &session.windows[wi];
    // Preflight retained-source allocation BEFORE Screen::clone. Do not mistake
    // the transport's post-export staging validation for this allocation bound.
    let mut raw_bytes = 0usize;
    let mut dto_bytes = 0usize;
    for pane in &visible {
        let source = panes.get(pane).ok_or(GridError::StaleTarget)?;
        let screen = source.parser.screen();
        let (rows, cols) = screen.size();
        if rows == 0 || cols == 0 || rows > client.limits.max_rows || cols > client.limits.max_cols
        {
            return Err(GridError::InvalidGeometry);
        }
        desktop
            .panes
            .entry(*pane)
            .or_insert_with(|| PaneVersion::new(screen.size(), screen.alternate_screen()));
        // The accessor measures allocated source rows in both grids, including
        // retained rows with older widths. It does not clone or change offsets.
        raw_bytes = raw_bytes
            .checked_add(screen.estimated_clone_bytes())
            .ok_or(GridError::LimitExceeded)?;
        // Cell payload retained by this vt100 version is at most 22 UTF-8 bytes.
        dto_bytes = dto_bytes
            .checked_add(
                usize::from(rows) * usize::from(cols) * (std::mem::size_of::<GridCell>() + 22),
            )
            .and_then(|bytes| bytes.checked_add(usize::from(rows) * 64 + 4096))
            .ok_or(GridError::LimitExceeded)?;
    }
    if raw_bytes > client.limits.staging_bytes as usize
        || dto_bytes > client.limits.staging_bytes as usize
    {
        return Err(GridError::LimitExceeded);
    }
    if client.composition.as_ref().is_some_and(|target| {
        usize::try_from(target.pane_id).ok().is_none_or(|pane| {
            !panes.contains_key(&pane)
                || desktop
                    .panes
                    .get(&pane)
                    .is_none_or(|version| version.grid != target.grid_epoch)
        })
    }) {
        client.composition = None;
    }
    let mut layouts = Vec::with_capacity(visible.len());
    let mut captured = Vec::with_capacity(visible.len());
    for pane in visible {
        let source = &panes[&pane];
        let rect = source.rect;
        let version = desktop.panes[&pane];
        layouts.push(PaneRect {
            pane_id: pane as u64,
            tab_id: window.id as u64,
            row: rect.y,
            col: rect.x,
            rows: version.size.0,
            cols: version.size.1,
        });
        captured.push(CapturedPane {
            id: pane,
            version,
            scroll: client.scroll.get(&pane).copied().unwrap_or(0),
            screen: source.parser.screen().clone(),
        });
    }
    Ok(Capture {
        frame: GridFrame {
            daemon_epoch: events.epoch().into(),
            view_revision: desktop.view_revision,
            viewport: Viewport {
                cols: session.cols,
                rows: session.rows,
            },
            workspaces: sessions
                .iter()
                .map(|s| WorkspaceMeta {
                    workspace_id: s.id as u64,
                    name: bounded_metadata(&s.name),
                })
                .collect(),
            tabs: sessions
                .iter()
                .flat_map(|s| {
                    s.windows.iter().map(move |w| TabMeta {
                        tab_id: w.id as u64,
                        workspace_id: s.id as u64,
                        title: bounded_metadata(&w.name),
                    })
                })
                .collect(),
            active_workspace: Some(session.id as u64),
            active_tab: Some(window.id as u64),
            active_pane: Some(window.active as u64),
            focus: FocusState {
                autofocus: autofocus_enabled,
                composition_pane: client.composition.as_ref().map(|target| target.pane_id),
            },
            layouts,
            panes: Vec::new(),
            pane_metadata,
        },
        panes: captured,
        controls,
    })
}

fn modes(screen: &vt100::Screen) -> GridModes {
    GridModes {
        alternate_screen: screen.alternate_screen(),
        application_cursor: screen.application_cursor(),
        application_keypad: screen.application_keypad(),
        bracketed_paste: screen.bracketed_paste(),
        mouse_protocol: match screen.mouse_protocol_mode() {
            vt100::MouseProtocolMode::None => MouseProtocol::None,
            vt100::MouseProtocolMode::Press => MouseProtocol::Press,
            vt100::MouseProtocolMode::PressRelease => MouseProtocol::PressRelease,
            vt100::MouseProtocolMode::ButtonMotion => MouseProtocol::ButtonMotion,
            vt100::MouseProtocolMode::AnyMotion => MouseProtocol::AnyMotion,
        },
        mouse_encoding: match screen.mouse_protocol_encoding() {
            vt100::MouseProtocolEncoding::Default => MouseEncoding::Default,
            vt100::MouseProtocolEncoding::Utf8 => MouseEncoding::Utf8,
            vt100::MouseProtocolEncoding::Sgr => MouseEncoding::Sgr,
        },
    }
}

fn screen_row(
    screen: &vt100::Screen,
    source: u16,
    row: u16,
    cols: u16,
) -> Result<GridRow, GridError> {
    let mut cells = Vec::with_capacity(usize::from(cols));
    for col in 0..cols {
        let cell = screen.cell(source, col).ok_or(GridError::InvalidGeometry)?;
        let color = |value| match value {
            vt100::Color::Default => GridColor::Default,
            vt100::Color::Idx(index) => GridColor::Indexed(index),
            vt100::Color::Rgb(r, g, b) => GridColor::Rgb(r, g, b),
        };
        cells.push(GridCell {
            text: cell.contents().into(),
            width: if cell.is_wide_continuation() {
                0
            } else if cell.is_wide() {
                2
            } else {
                1
            },
            fg: color(cell.fgcolor()),
            bg: color(cell.bgcolor()),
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
        wrapped: screen.row_wrapped(source),
        cells,
    })
}

fn export_pane(mut pane: CapturedPane) -> Result<PaneGrid, GridError> {
    let (rows, cols) = pane.screen.size();
    let available_rows = u32::try_from(pane.screen.retained_scrollback_rows())
        .map_err(|_| GridError::LimitExceeded)?;
    pane.screen.set_scrollback(0);
    let (row, col) = pane.screen.cursor_position();
    let terminal_modes = modes(&pane.screen);
    pane.screen
        .set_scrollback(pane.scroll.min(available_rows) as usize);
    Ok(PaneGrid {
        pane_id: pane.id as u64,
        grid_epoch: pane.version.grid,
        revision: pane.version.revision,
        rows,
        cols,
        cursor: GridCursor {
            row,
            col,
            visible: pane.scroll == 0 && !pane.screen.hide_cursor(),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: terminal_modes,
        history: HistoryInfo {
            epoch: pane.version.history,
            available_rows,
        },
        row_data: (0..rows)
            .map(|row| screen_row(&pane.screen, row, row, cols))
            .collect::<Result<_, _>>()?,
    })
}

struct Fingerprint(Sha256);
impl Write for Fingerprint {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Pending {
    stream: u64,
    deadline: Instant,
    targets: BTreeMap<usize, PaneVersion>,
    fingerprint: [u8; 32],
}

fn reply(
    state: &State,
    client: u64,
    request_id: u64,
    pane: Option<u64>,
    error: Option<GridError>,
) -> GridReply {
    GridReply {
        request_id,
        view_revision: state.desktop.view_revision,
        workspace_id: state
            .desktop
            .clients
            .get(&client)
            .map(|c| c.workspace as u64),
        pane_id: pane,
        status: if error.is_some() {
            DeliveryStatus::Rejected
        } else {
            DeliveryStatus::Delivered
        },
        error,
    }
}

fn validate_target(state: &State, client: u64, target: &GridTarget) -> Result<usize, GridError> {
    if target.daemon_epoch != state.events.epoch() {
        return Err(GridError::WrongEpoch);
    }
    let pane = usize::try_from(target.pane_id).map_err(|_| GridError::StaleTarget)?;
    if !state.panes.contains_key(&pane) || state.locate(pane).is_none() {
        return Err(GridError::StaleTarget);
    }
    let subscription = state
        .desktop
        .clients
        .get(&client)
        .ok_or(GridError::StaleTarget)?;
    let current = state
        .desktop
        .panes
        .get(&pane)
        .ok_or(GridError::StaleTarget)?;
    if current.grid != target.grid_epoch
        || subscription
            .acknowledged
            .get(&pane)
            .is_none_or(|v| v.grid != target.grid_epoch)
    {
        return Err(GridError::StaleTarget);
    }
    if subscription
        .composition
        .as_ref()
        .is_some_and(|pinned| pinned != target)
    {
        return Err(GridError::StaleTarget);
    }
    Ok(pane)
}

fn request_id(message: &GridClientMessage) -> u64 {
    match message {
        GridClientMessage::Ack { request_id, .. }
        | GridClientMessage::Resync { request_id, .. }
        | GridClientMessage::TextCommit { request_id, .. }
        | GridClientMessage::Paste { request_id, .. }
        | GridClientMessage::Key { request_id, .. }
        | GridClientMessage::Pointer { request_id, .. }
        | GridClientMessage::Composition { request_id, .. }
        | GridClientMessage::SelectPane { request_id, .. }
        | GridClientMessage::SelectTab { request_id, .. }
        | GridClientMessage::SelectWorkspace { request_id, .. }
        | GridClientMessage::ResizeViewport { request_id, .. }
        | GridClientMessage::SetScroll { request_id, .. }
        | GridClientMessage::HistoryPage { request_id, .. }
        | GridClientMessage::Action { request_id, .. }
        | GridClientMessage::Resume { request_id, .. }
        | GridClientMessage::Detach { request_id, .. }
        | GridClientMessage::QuitAll { request_id, .. } => *request_id,
    }
}

fn capability(message: &GridClientMessage) -> &'static str {
    match message {
        GridClientMessage::TextCommit { .. } => "text",
        GridClientMessage::Paste { .. } => "paste",
        GridClientMessage::Key { .. } => "key",
        GridClientMessage::Pointer { .. } => "pointer",
        GridClientMessage::Composition { .. } => "composition",
        GridClientMessage::SelectPane { .. }
        | GridClientMessage::SelectTab { .. }
        | GridClientMessage::SelectWorkspace { .. } => "focus",
        GridClientMessage::ResizeViewport { .. } => "resize",
        GridClientMessage::SetScroll { .. } => "scroll",
        GridClientMessage::HistoryPage { .. } => "history",
        GridClientMessage::Action { action, .. } => match action {
            GridAction::NewPane { .. } => "new_pane",
            GridAction::NewTab { .. } => "new_tab",
            GridAction::Layout { .. } => "layout",
            GridAction::SetAutoFocus { .. } => "autofocus",
            GridAction::InvokeControl { .. } | GridAction::SetCopyBuffer { .. } => "controls",
            GridAction::RenameTab { .. } | GridAction::RenameWorkspace { .. } => "rename",
        },
        GridClientMessage::Resume { .. } => "resume",
        GridClientMessage::QuitAll { .. } => "quit_all",
        _ => "full",
    }
}

fn action(
    shared: &Shared,
    id: u64,
    message: GridClientMessage,
) -> Result<GridServerMessage, GridError> {
    if let GridClientMessage::Resume {
        request_id,
        daemon_epoch,
        session_key,
        activation_nonce,
        new_tab,
    } = message
    {
        return resume(
            shared,
            id,
            request_id,
            daemon_epoch,
            session_key,
            activation_nonce,
            new_tab,
        );
    }
    let request = request_id(&message);
    let creates = matches!(
        message,
        GridClientMessage::Action {
            action: GridAction::NewPane { .. } | GridAction::NewTab { .. },
            ..
        }
    );
    let creates = creates
        || if let GridClientMessage::Action {
            action:
                GridAction::InvokeControl {
                    id: control_id,
                    revision,
                    ..
                },
            ..
        } = &message
        {
            let state = shared.lock().unwrap_or_else(|e| e.into_inner());
            let (model, commands) = controls(&state)?;
            model.revision == *revision
                && matches!(
                    commands.get(control_id),
                    Some(
                        crate::commands::Cmd::SplitWindow { .. }
                            | crate::commands::Cmd::NewWindow { .. }
                    )
                )
        } else {
            false
        };
    let _plugin_paths = creates.then(super::plugin_paths::prepare);
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    let client = state
        .desktop
        .clients
        .get(&id)
        .ok_or(GridError::StaleTarget)?;
    if !client
        .capabilities
        .iter()
        .any(|c| c == capability(&message))
    {
        return Err(GridError::UnsupportedCapability);
    }
    let limits = client.limits.clone();
    let mut configured = if let GridClientMessage::Action {
        daemon_epoch,
        action:
            GridAction::InvokeControl {
                revision,
                id: control_id,
                pane_id,
                confirmed,
                ..
            },
        ..
    } = &message
    {
        if daemon_epoch != state.events.epoch() {
            return Err(GridError::WrongEpoch);
        }
        if control_id.len() > METADATA_BYTES {
            return Err(GridError::LimitExceeded);
        }
        let (model, mut commands) = controls(&state)?;
        let control = model.control(control_id).ok_or(GridError::InvalidRequest)?;
        if model.revision != *revision
            || control.action != GridControlAction::Core
            || (control.confirmation && !confirmed)
        {
            return Err(GridError::InvalidRequest);
        }
        let pane = usize::try_from(*pane_id).map_err(|_| GridError::StaleTarget)?;
        let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
        if state.sessions[si].id != client.workspace || state.active_pane(si) != pane {
            return Err(GridError::StaleTarget);
        }
        let version = client
            .acknowledged
            .get(&pane)
            .ok_or(GridError::StaleTarget)?;
        validate_target(
            &state,
            id,
            &GridTarget {
                daemon_epoch: daemon_epoch.clone(),
                pane_id: *pane_id,
                grid_epoch: version.grid,
            },
        )?;
        Some((
            pane,
            commands
                .remove(control_id)
                .ok_or(GridError::InvalidRequest)?,
        ))
    } else {
        None
    };
    let mut target_pane = None;
    let input = match &message {
        GridClientMessage::TextCommit {
            target,
            input_seq,
            text,
            ..
        } => {
            let pane = validate_target(&state, id, target)?;
            Some((pane, *input_seq, grid::committed_text_bytes(text, &limits)?))
        }
        GridClientMessage::Paste {
            target,
            input_seq,
            text,
            ..
        } => {
            let pane = validate_target(&state, id, target)?;
            Some((
                pane,
                *input_seq,
                grid::paste_bytes(
                    text,
                    state.panes[&pane].parser.screen().bracketed_paste(),
                    &limits,
                )?,
            ))
        }
        GridClientMessage::Key {
            target,
            input_seq,
            key,
            modifiers,
            ..
        } => {
            let pane = validate_target(&state, id, target)?;
            Some((
                pane,
                *input_seq,
                grid::key_bytes(
                    *key,
                    *modifiers,
                    state.panes[&pane].parser.screen().application_cursor(),
                )?,
            ))
        }
        GridClientMessage::Pointer {
            target,
            input_seq,
            row,
            col,
            button,
            kind,
            modifiers,
            ..
        } => {
            let pane = validate_target(&state, id, target)?;
            let screen = state.panes[&pane].parser.screen();
            let (rows, cols) = screen.size();
            if *row >= rows || *col >= cols {
                return Err(GridError::InvalidGeometry);
            }
            Some((
                pane,
                *input_seq,
                grid::pointer_bytes(*row, *col, *button, *kind, *modifiers, &modes(screen))?,
            ))
        }
        GridClientMessage::Action {
            action: GridAction::InvokeControl { input_seq, .. },
            ..
        } if matches!(
            configured.as_ref(),
            Some((_, crate::commands::Cmd::PasteBuffer))
        ) =>
        {
            let pane = configured.as_ref().unwrap().0;
            let text = state.buffer.as_deref().ok_or(GridError::InvalidRequest)?;
            Some((
                pane,
                *input_seq,
                grid::paste_bytes(
                    text,
                    state.panes[&pane].parser.screen().bracketed_paste(),
                    &limits,
                )?,
            ))
        }
        _ => None,
    };
    if let Some((pane, sequence, bytes)) = input {
        let client = state
            .desktop
            .clients
            .get_mut(&id)
            .ok_or(GridError::StaleTarget)?;
        client.input.accept(sequence)?;
        client.focus.last_input = Some(Instant::now());
        client.scroll.remove(&pane);
        if matches!(message, GridClientMessage::TextCommit { .. }) {
            client.composition = None;
        }
        let has_input = !bytes.is_empty();
        let pane_state = state.panes.get_mut(&pane).ok_or(GridError::StaleTarget)?;
        let receipt = pane_state
            .writer
            .submit(bytes)
            .map_err(|_| GridError::InputUnavailable)?;
        if pane_state.copy.is_some() {
            pane_state.copy = None;
            pane_state.parser.screen_mut().set_scrollback(0);
        }
        if has_input {
            pane_state.restored_shell = false;
        }
        state.mark_dirty();
        state.desktop.invalidate();
        let mut response = reply(&state, id, request, Some(pane as u64), None);
        drop(state);
        if receipt.wait_timeout(Duration::from_secs(2)).is_err() {
            response.status = DeliveryStatus::DeliveryUncertain;
        }
        return Ok(GridServerMessage::Reply(response));
    }
    match message {
        GridClientMessage::Composition { target, active, .. } => {
            let pane = validate_target(&state, id, &target)?;
            target_pane = Some(pane as u64);
            let client = state.desktop.clients.get_mut(&id).unwrap();
            client.composition = active.then_some(target);
            client.focus.last_input = Some(Instant::now());
        }
        GridClientMessage::SelectPane { target, .. } => {
            let pane = validate_target(&state, id, &target)?;
            let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
            let workspace = state.sessions[si].id;
            state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
            if !state.focus_pane(pane) {
                return Err(GridError::StaleTarget);
            }
            target_pane = Some(pane as u64);
        }
        GridClientMessage::SelectTab {
            daemon_epoch,
            tab_id,
            ..
        } => {
            if daemon_epoch != state.events.epoch() {
                return Err(GridError::WrongEpoch);
            }
            if state.desktop.clients[&id].composition.is_some() {
                return Err(GridError::StaleTarget);
            }
            let tab = usize::try_from(tab_id).map_err(|_| GridError::StaleTarget)?;
            let (workspace, pane) = state
                .sessions
                .iter()
                .find_map(|s| {
                    s.windows
                        .iter()
                        .find(|w| w.id == tab)
                        .map(|w| (s.id, w.active))
                })
                .ok_or(GridError::StaleTarget)?;
            if !state.panes.contains_key(&pane) {
                return Err(GridError::StaleTarget);
            }
            state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
            if !state.focus_pane(pane) {
                return Err(GridError::StaleTarget);
            }
            target_pane = Some(pane as u64);
        }
        GridClientMessage::SelectWorkspace {
            daemon_epoch,
            workspace_id,
            ..
        } => {
            if daemon_epoch != state.events.epoch() {
                return Err(GridError::WrongEpoch);
            }
            if state.desktop.clients[&id].composition.is_some() {
                return Err(GridError::StaleTarget);
            }
            let workspace = usize::try_from(workspace_id).map_err(|_| GridError::StaleTarget)?;
            let si = state
                .sessions
                .iter()
                .position(|s| s.id == workspace)
                .ok_or(GridError::StaleTarget)?;
            let previous = state
                .target_session(None)
                .ok()
                .map(|si| state.sessions[si].id);
            let previous_name = previous.and_then(|previous| {
                state
                    .sessions
                    .iter()
                    .find(|s| s.id == previous)
                    .map(|s| s.name.clone())
            });
            let selected_name = state.sessions[si].name.clone();
            // Match workspace focus policy without switch_session's implicit resize.
            for client in state.clients.values_mut() {
                if Some(client.session.as_str()) == previous_name.as_deref() {
                    client.session = selected_name.clone();
                    client.frame.invalidate();
                }
            }
            state.sessions[si].last_used = Instant::now();
            state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
            if let Some(previous) = previous {
                state.desktop.shared_workspace_changed(previous, workspace);
            }
        }
        GridClientMessage::ResizeViewport {
            daemon_epoch,
            viewport,
            foreground,
            ..
        } => {
            if daemon_epoch != state.events.epoch() {
                return Err(GridError::WrongEpoch);
            }
            if viewport.cols == 0
                || viewport.rows == 0
                || viewport.cols > limits.max_cols
                || viewport.rows > limits.max_rows
            {
                return Err(GridError::InvalidGeometry);
            }
            if foreground {
                let workspace = state.desktop.clients[&id].workspace;
                state.desktop_resize(workspace, viewport)?;
            }
            state.desktop.clients.get_mut(&id).unwrap().viewport = viewport;
        }
        GridClientMessage::SetScroll {
            target,
            offset_from_live_rows,
            ..
        } => {
            let pane = validate_target(&state, id, &target)?;
            if state.panes[&pane].parser.screen().alternate_screen() && offset_from_live_rows != 0 {
                return Err(GridError::InvalidRequest);
            }
            state
                .desktop
                .clients
                .get_mut(&id)
                .unwrap()
                .scroll
                .insert(pane, offset_from_live_rows);
            target_pane = Some(pane as u64);
        }
        GridClientMessage::HistoryPage {
            target,
            history_epoch,
            offset_from_live_rows,
            count,
            ..
        } => {
            let pane = validate_target(&state, id, &target)?;
            let version = state.desktop.panes[&pane];
            if history_epoch != version.history {
                return Err(GridError::HistoryChanged);
            }
            if count == 0 || count > limits.max_history_rows {
                return Err(GridError::LimitExceeded);
            }
            let source = state.panes[&pane].parser.screen();
            if source.estimated_clone_bytes() > limits.staging_bytes as usize {
                return Err(GridError::LimitExceeded);
            }
            let mut screen = source.clone();
            state.desktop.clients.get_mut(&id).unwrap().focus.last_input = Some(Instant::now());
            drop(state);
            let available_rows = u32::try_from(screen.retained_scrollback_rows())
                .map_err(|_| GridError::LimitExceeded)?;
            let actual_offset = offset_from_live_rows.min(available_rows);
            let count = u32::from(count).min(actual_offset + u32::from(version.size.0));
            let mut rows = Vec::with_capacity(count as usize);
            for row in 0..count {
                let source = if row < actual_offset {
                    screen.set_scrollback((actual_offset - row) as usize);
                    0
                } else {
                    screen.set_scrollback(0);
                    (row - actual_offset) as u16
                };
                rows.push(screen_row(&screen, source, row as u16, version.size.1)?);
            }
            let response = GridServerMessage::HistoryPage(HistoryPage {
                request_id: request,
                pane_id: pane as u64,
                grid_epoch: version.grid,
                history_epoch: version.history,
                revision: version.revision,
                actual_offset,
                available_rows,
                cols: version.size.1,
                rows,
            });
            // Preflight the complete outer frame before touching the socket.
            // Oversized atomic pages get a structured retryable rejection.
            grid::write_frame(
                &mut io::sink(),
                &ServerMsg::Grid(Box::new(response.clone())),
                limits.frame_bytes,
            )
            .map_err(|_| GridError::LimitExceeded)?;
            return Ok(response);
        }
        GridClientMessage::Action {
            daemon_epoch,
            action,
            ..
        } => {
            if daemon_epoch != state.events.epoch() {
                return Err(GridError::WrongEpoch);
            }
            if state.desktop.clients[&id].composition.is_some()
                && !matches!(action, GridAction::SetAutoFocus { .. })
            {
                return Err(GridError::StaleTarget);
            }
            match action {
                GridAction::NewPane { pane_id } => {
                    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
                    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
                    if !state.panes.contains_key(&pane)
                        || state.sessions[si].id != state.desktop.clients[&id].workspace
                    {
                        return Err(GridError::StaleTarget);
                    }
                    if state.sessions[si].windows[wi].panes().len() >= usize::from(limits.max_panes)
                    {
                        return Err(GridError::LimitExceeded);
                    }
                    let created = state
                        .split_pane(
                            shared,
                            pane,
                            crate::layout::Dir::H,
                            super::SplitOptions {
                                focus: true,
                                ..Default::default()
                            },
                        )
                        .map_err(|_| GridError::SpawnFailed)?;
                    target_pane = Some(created as u64);
                }
                GridAction::NewTab { workspace_id } => {
                    let workspace =
                        usize::try_from(workspace_id).map_err(|_| GridError::StaleTarget)?;
                    let si = state
                        .sessions
                        .iter()
                        .position(|s| s.id == workspace)
                        .ok_or(GridError::StaleTarget)?;
                    if workspace != state.desktop.clients[&id].workspace {
                        return Err(GridError::StaleTarget);
                    }
                    if state
                        .sessions
                        .iter()
                        .map(|s| s.windows.len())
                        .sum::<usize>()
                        >= METADATA_ITEMS
                    {
                        return Err(GridError::LimitExceeded);
                    }
                    state
                        .new_tab(shared, si, None, None, super::Launch::default(), true)
                        .map_err(|_| GridError::SpawnFailed)?;
                    target_pane = Some(state.active_pane(si) as u64);
                }
                GridAction::Layout { pane_id, name } => {
                    if name.len() > 32 {
                        return Err(GridError::InvalidRequest);
                    }
                    let preset: crate::layout::Preset =
                        name.parse().map_err(|_| GridError::InvalidRequest)?;
                    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
                    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
                    if !state.panes.contains_key(&pane)
                        || state.sessions[si].id != state.desktop.clients[&id].workspace
                    {
                        return Err(GridError::StaleTarget);
                    }
                    state.select_layout(si, wi, preset);
                    target_pane = Some(pane as u64);
                }
                GridAction::SetAutoFocus { pane_id, enabled } => {
                    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
                    let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
                    if state.sessions[si].id != state.desktop.clients[&id].workspace {
                        return Err(GridError::StaleTarget);
                    }
                    state
                        .panes
                        .get_mut(&pane)
                        .ok_or(GridError::StaleTarget)?
                        .auto_focus_disabled = !enabled;
                    state.cfg.auto_focus = if enabled {
                        autofocus::Mode::On
                    } else {
                        autofocus::Mode::Off
                    };
                    target_pane = Some(pane as u64);
                }
                GridAction::SetCopyBuffer { text } => {
                    if text.len() > limits.max_text_bytes as usize {
                        return Err(GridError::LimitExceeded);
                    }
                    state.buffer = Some(text);
                }
                // CONTRACT PLACEHOLDER (feat/prefix-compat): server owner implements
                // validated renames; see docs/team/crewdesk/compat/brief.md.
                GridAction::RenameTab { .. } | GridAction::RenameWorkspace { .. } => {
                    return Err(GridError::InvalidRequest);
                }
                GridAction::InvokeControl { input_seq, .. } => {
                    use crate::commands::Cmd;
                    use crate::layout::{Dir, Move};
                    let (pane, command) = configured.take().ok_or(GridError::InvalidRequest)?;
                    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
                    state
                        .desktop
                        .clients
                        .get_mut(&id)
                        .unwrap()
                        .input
                        .accept(input_seq)?;
                    let mut selected = pane;
                    match command {
                        Cmd::SplitWindow {
                            horizontal,
                            command,
                        } => {
                            if state.sessions[si].windows[wi].panes().len()
                                >= usize::from(limits.max_panes)
                            {
                                return Err(GridError::LimitExceeded);
                            }
                            selected = state
                                .split(
                                    shared,
                                    si,
                                    if horizontal { Dir::H } else { Dir::V },
                                    command,
                                )
                                .map_err(|_| GridError::SpawnFailed)?;
                        }
                        Cmd::NewWindow { name, command } => {
                            if state
                                .sessions
                                .iter()
                                .map(|s| s.windows.len())
                                .sum::<usize>()
                                >= METADATA_ITEMS
                            {
                                return Err(GridError::LimitExceeded);
                            }
                            selected = state
                                .new_window(shared, si, name, command)
                                .map_err(|_| GridError::SpawnFailed)?;
                        }
                        Cmd::Zoom => {
                            let window = &mut state.sessions[si].windows[wi];
                            window.zoomed = !window.zoomed && window.panes().len() > 1;
                            state.relayout(si);
                        }
                        Cmd::NextPane => {
                            let window = &mut state.sessions[si].windows[wi];
                            let panes = window.panes();
                            let index = panes
                                .iter()
                                .position(|candidate| *candidate == pane)
                                .ok_or(GridError::StaleTarget)?;
                            selected = panes[(index + 1) % panes.len()];
                            // Existing next-pane keeps canonical zoom active on the next pane.
                            window.active = selected;
                            if window.zoomed {
                                state.relayout(si);
                            }
                        }
                        Cmd::LastPane => {
                            selected = state.desktop.clients[&id]
                                .focus
                                .prior
                                .ok_or(GridError::StaleTarget)?;
                            let (target_si, target_wi) =
                                state.locate(selected).ok_or(GridError::StaleTarget)?;
                            let workspace = state.sessions[target_si].id;
                            state.sessions[target_si].windows[target_wi].zoomed = false;
                            if !state.focus_pane(selected) {
                                return Err(GridError::StaleTarget);
                            }
                            state.desktop.clients.get_mut(&id).unwrap().workspace = workspace;
                        }
                        Cmd::SelectPane(direction) => {
                            let session = &state.sessions[si];
                            let window = &session.windows[wi];
                            let rects = state.visible_rects(session, window);
                            if let Some(next) = crate::layout::neighbor(&rects, pane, direction) {
                                selected = next;
                                state.sessions[si].windows[wi].active = next;
                                state.sessions[si].windows[wi].zoomed = false;
                                state.relayout(si);
                            }
                        }
                        Cmd::NextWindow | Cmd::PrevWindow | Cmd::SelectWindow(_) => {
                            let session = &mut state.sessions[si];
                            let count = session.windows.len();
                            session.active = match command {
                                Cmd::NextWindow => (session.active + 1) % count,
                                Cmd::PrevWindow => (session.active + count - 1) % count,
                                Cmd::SelectWindow(index) if index < count => index,
                                _ => return Err(GridError::StaleTarget),
                            };
                            selected = session.windows[session.active].active;
                            state.relayout(si);
                        }
                        Cmd::SelectLayout(_) | Cmd::NextLayout => {
                            let preset = match command {
                                Cmd::SelectLayout(preset) => preset,
                                _ => state.sessions[si].windows[wi]
                                    .layout_preset
                                    .map(crate::layout::Preset::next)
                                    .unwrap_or(crate::layout::Preset::EvenHorizontal),
                            };
                            state.select_layout(si, wi, preset);
                        }
                        Cmd::ToggleAutoFocus => {
                            state
                                .exec_global(Cmd::ToggleAutoFocus)
                                .map_err(|_| GridError::InvalidRequest)?;
                        }
                        Cmd::ResizePane(direction, cells) => {
                            let area = state.pane_area(&state.sessions[si]);
                            let (axis, sign, total) = match direction {
                                Move::Left => (Dir::H, -1.0, area.w),
                                Move::Right => (Dir::H, 1.0, area.w),
                                Move::Up => (Dir::V, -1.0, area.h),
                                Move::Down => (Dir::V, 1.0, area.h),
                            };
                            state.sessions[si].windows[wi].layout.resize(
                                pane,
                                axis,
                                sign * cells as f32 / total.max(1) as f32,
                            );
                            state.relayout(si);
                        }
                        Cmd::SwapPane {
                            source,
                            target,
                            backward,
                        } => {
                            let source = source.unwrap_or(pane);
                            let (source_si, source_wi) =
                                state.locate(source).ok_or(GridError::StaleTarget)?;
                            if (source_si, source_wi) != (si, wi) {
                                return Err(GridError::StaleTarget);
                            }
                            let panes = state.sessions[si].windows[wi].panes();
                            let index = panes
                                .iter()
                                .position(|candidate| *candidate == source)
                                .ok_or(GridError::StaleTarget)?;
                            let target = target.unwrap_or(
                                panes[(index + if backward { panes.len() - 1 } else { 1 })
                                    % panes.len()],
                            );
                            state
                                .swap_panes(source, target)
                                .map_err(|_| GridError::InvalidRequest)?;
                        }
                        Cmd::MoveWindow { backward } => {
                            let count = state.sessions[si].windows.len();
                            let slot = if backward {
                                wi.saturating_sub(1)
                            } else {
                                (wi + 2).min(count)
                            };
                            crate::workspace::order::tab(&mut state, si, wi, slot)
                                .map_err(|_| GridError::InvalidRequest)?;
                        }
                        Cmd::KillPane => {
                            if !state.kill_pane(pane) {
                                return Err(GridError::StaleTarget);
                            }
                        }
                        _ => return Err(GridError::InvalidRequest),
                    }
                    if selected != pane {
                        state.desktop.clients.get_mut(&id).unwrap().focus.prior = Some(pane);
                    }
                    target_pane = Some(selected as u64);
                }
            }
        }
        GridClientMessage::QuitAll {
            expected_epoch,
            explicit_confirmation,
            ..
        } => {
            if expected_epoch != state.events.epoch() {
                return Err(GridError::WrongEpoch);
            }
            if !explicit_confirmation {
                return Err(GridError::InvalidRequest);
            }
            // The worker sends this accepted receipt outside State, then invokes
            // the private daemon's existing kill_session/persist-clear path.
        }
        _ => return Err(GridError::UnexpectedMessage),
    }
    state.desktop.clients.get_mut(&id).unwrap().focus.last_input = Some(Instant::now());
    state.mark_dirty();
    state.desktop.invalidate();
    Ok(GridServerMessage::Reply(reply(
        &state,
        id,
        request,
        target_pane,
        None,
    )))
}

fn resume(
    shared: &Shared,
    id: u64,
    request_id: u64,
    daemon_epoch: String,
    session_key: String,
    activation_nonce: u64,
    new_tab: bool,
) -> Result<GridServerMessage, GridError> {
    if activation_nonce == 0
        || session_key.is_empty()
        || session_key.len() > SESSION_KEY_BYTES
        || session_key.chars().any(char::is_control)
    {
        return Err(GridError::InvalidRequest);
    }
    let (workspace, original_pane, limits) = {
        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if daemon_epoch != state.events.epoch() {
            return Err(GridError::WrongEpoch);
        }
        let client = state
            .desktop
            .clients
            .get(&id)
            .ok_or(GridError::StaleTarget)?;
        if !client.capabilities.iter().any(|value| value == "resume") {
            return Err(GridError::UnsupportedCapability);
        }
        if let Some(receipt) = state.desktop.resume_receipts.get(&activation_nonce) {
            if receipt.key != session_key || receipt.new_tab != new_tab {
                return Err(GridError::InvalidRequest);
            }
            let mut response = receipt.reply.clone().unwrap_or(GridReply {
                request_id,
                view_revision: state.desktop.view_revision,
                workspace_id: Some(receipt.workspace as u64),
                pane_id: None,
                status: DeliveryStatus::DeliveryUncertain,
                error: None,
            });
            response.request_id = request_id;
            return Ok(GridServerMessage::Reply(response));
        }
        if client.composition.is_some() {
            return Err(GridError::StaleTarget);
        }
        if state.desktop.resume_receipts.len() >= RESUME_RECEIPTS {
            return Err(GridError::LimitExceeded);
        }
        let workspace = client.workspace;
        let limits = client.limits.clone();
        let si = state
            .sessions
            .iter()
            .position(|s| s.id == workspace)
            .ok_or(GridError::StaleTarget)?;
        let pane = state.active_pane(si);
        if !state.panes.contains_key(&pane) {
            return Err(GridError::StaleTarget);
        }
        state.desktop.clients.get_mut(&id).unwrap().focus.last_input = Some(Instant::now());
        // Reserve before any filesystem work or spawn. Entries survive disconnect
        // and are never evicted during this event-journal daemon epoch.
        state.desktop.resume_receipts.insert(
            activation_nonce,
            ResumeReceipt {
                key: session_key.clone(),
                new_tab,
                workspace,
                reply: None,
            },
        );
        (workspace, pane, limits)
    };
    // Explicit, lazy, bounded service call outside the multiplexer lock. The
    // plan contains verified native paths and inert OS arguments, never a command.
    let prepared = crate::desktop_sessions::prepare_default(&session_key)
        .map_err(|_| GridError::ResumeUnavailable)
        .and_then(|plan| {
            let program = plan
                .program
                .into_os_string()
                .into_string()
                .map_err(|_| GridError::ResumeUnavailable)?;
            let cwd = plan
                .cwd
                .into_os_string()
                .into_string()
                .map_err(|_| GridError::ResumeUnavailable)?;
            if plan.args.len() > 64 {
                return Err(GridError::LimitExceeded);
            }
            let mut argv = Vec::with_capacity(plan.args.len() + 1);
            argv.push(program);
            for argument in plan.args {
                argv.push(
                    argument
                        .into_string()
                        .map_err(|_| GridError::ResumeUnavailable)?,
                );
            }
            let bytes = argv
                .iter()
                .try_fold(cwd.len(), |bytes, argument| {
                    bytes.checked_add(argument.len())
                })
                .ok_or(GridError::LimitExceeded)?;
            if bytes > limits.max_text_bytes as usize
                || cwd.contains('\0')
                || argv.iter().any(|argument| argument.contains('\0'))
            {
                return Err(GridError::ResumeUnavailable);
            }
            Ok((argv, cwd))
        });
    let _plugin_paths = prepared
        .as_ref()
        .ok()
        .map(|_| super::plugin_paths::prepare());
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    let outcome = (|| {
        if daemon_epoch != state.events.epoch() {
            return Err(GridError::WrongEpoch);
        }
        let client = state
            .desktop
            .clients
            .get(&id)
            .ok_or(GridError::StaleTarget)?;
        if client.closed.load(Ordering::Acquire)
            || client.workspace != workspace
            || client.composition.is_some()
        {
            return Err(GridError::StaleTarget);
        }
        let si = state
            .sessions
            .iter()
            .position(|s| s.id == workspace)
            .ok_or(GridError::StaleTarget)?;
        let (argv, cwd) = prepared?;
        let pane = if new_tab {
            if state
                .sessions
                .iter()
                .map(|s| s.windows.len())
                .sum::<usize>()
                >= METADATA_ITEMS
            {
                return Err(GridError::LimitExceeded);
            }
            state
                .new_tab(
                    shared,
                    si,
                    None,
                    Some(cwd),
                    super::Launch {
                        shell: Some(argv),
                        ..Default::default()
                    },
                    true,
                )
                .map_err(|_| GridError::SpawnFailed)?;
            state.active_pane(si)
        } else {
            let (target_si, wi) = state.locate(original_pane).ok_or(GridError::StaleTarget)?;
            if target_si != si || !state.panes.contains_key(&original_pane) {
                return Err(GridError::StaleTarget);
            }
            if state.sessions[si].windows[wi].panes().len() >= usize::from(limits.max_panes) {
                return Err(GridError::LimitExceeded);
            }
            state
                .split_pane(
                    shared,
                    original_pane,
                    crate::layout::Dir::H,
                    super::SplitOptions {
                        cwd: Some(cwd),
                        focus: true,
                        shell: Some(argv),
                        ..Default::default()
                    },
                )
                .map_err(|_| GridError::SpawnFailed)?
        };
        state.mark_dirty();
        state.desktop.invalidate();
        Ok(pane)
    })();
    let response = match outcome {
        Ok(pane) => reply(&state, id, request_id, Some(pane as u64), None),
        Err(error) => {
            let mut response = reply(&state, id, request_id, None, Some(error));
            // Conservatively retain possible OS-side delivery on an error after
            // entering the spawn boundary. The consumed nonce is never replayed.
            if error == GridError::SpawnFailed {
                response.status = DeliveryStatus::DeliveryUncertain;
            }
            response
        }
    };
    if let Some(receipt) = state.desktop.resume_receipts.get_mut(&activation_nonce) {
        receipt.reply = Some(response.clone());
    }
    Ok(GridServerMessage::Reply(response))
}

/// Only reached after an epoch-matched, explicitly confirmed typed QuitAll was
/// accepted on this private daemon and its response write completed or canceled.
fn quit_private_daemon(shared: &Shared) -> ! {
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    crate::persist::clear();
    while !state.sessions.is_empty() {
        state.kill_session(0);
    }
    std::process::exit(0)
}

/// Called after the bounded outer AttachGrid hello, before legacy TUI splitting.
/// No caller may put this stream in State.clients or send it ANSI output.
pub(crate) fn attach(hello: GridHello, stream: Arc<Stream>, shared: Shared) {
    let (wake, receiver) = mpsc::sync_channel(1);
    let closed = Arc::new(AtomicBool::new(false));
    let dirty = Arc::new(AtomicBool::new(true));
    let connection = Arc::new(Connection {
        stream,
        closed: closed.clone(),
        deadline: Mutex::new(Some(Instant::now() + ACK_TIMEOUT)),
        timer: Condvar::new(),
        wake: wake.clone(),
    });
    let watchdog = connection.clone();
    let watchdog_thread = std::thread::spawn(move || watch_deadline(watchdog));
    let registration = {
        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
        let next = state
            .desktop
            .next_client
            .checked_add(1)
            .filter(|id| *id < NATIVE_VIEWER_BIT as u64);
        match next {
            None => Err(GridError::LimitExceeded),
            Some(id) => {
                state.desktop.next_client = id;
                grid::negotiate(&hello, state.events.epoch(), id, CAPABILITIES).and_then(
                    |welcome| {
                        let workspace = match hello.workspace_id {
                            Some(workspace) => usize::try_from(workspace)
                                .ok()
                                .filter(|id| state.sessions.iter().any(|s| s.id == *id)),
                            None => state
                                .target_session(None)
                                .ok()
                                .map(|si| state.sessions[si].id),
                        }
                        .ok_or(GridError::StaleTarget)?;
                        if !welcome.enabled_capabilities.iter().any(|c| c == "full") {
                            return Err(GridError::UnsupportedCapability);
                        }
                        state.desktop.clients.insert(
                            id,
                            Subscription {
                                workspace,
                                viewport: hello.viewport,
                                limits: welcome.limits.clone(),
                                capabilities: welcome.enabled_capabilities.clone(),
                                dirty: dirty.clone(),
                                wake: wake.clone(),
                                closed: closed.clone(),
                                acknowledged: BTreeMap::new(),
                                scroll: HashMap::new(),
                                composition: None,
                                input: InputSequence::default(),
                                focus: ClientFocus::default(),
                            },
                        );
                        Ok(welcome)
                    },
                )
            }
        }
    };
    let welcome = match registration {
        Ok(welcome) => welcome,
        Err(error) => {
            let _ = connection.write(
                GridServerMessage::Reply(GridReply {
                    request_id: hello.request_id,
                    view_revision: 0,
                    workspace_id: None,
                    pane_id: None,
                    status: DeliveryStatus::Rejected,
                    error: Some(error),
                }),
                MAX_FRAME_BYTES,
            );
            connection.close();
            let _ = watchdog_thread.join();
            return;
        }
    };
    let id = welcome.client_id;
    let limits = welcome.limits.clone();
    if connection
        .write(GridServerMessage::Welcome(welcome), limits.frame_bytes)
        .is_err()
    {
        connection.close();
        shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .desktop
            .clients
            .remove(&id);
        let _ = watchdog_thread.join();
        return;
    }
    connection.arm(None);
    let reader_connection = connection.clone();
    let reader_thread = std::thread::spawn(move || {
        let mut reader = &*reader_connection.stream;
        while !reader_connection.closed.load(Ordering::Acquire) {
            match grid::read_frame::<ClientMsg>(&mut reader, limits.frame_bytes) {
                Ok(ClientMsg::Grid(message)) => {
                    if wake.send(Wake::Message(Box::new(message))).is_err() {
                        break;
                    }
                }
                _ => break,
            }
        }
        reader_connection.close();
    });
    let mut pending: Option<Pending> = None;
    let mut stream_id = 0u64;
    let mut acknowledged_fingerprint = None;
    let mut published_controls = None;
    'connection: loop {
        if closed.load(Ordering::Acquire) {
            break;
        }
        if pending.is_none() && dirty.swap(false, Ordering::AcqRel) {
            let prepared = capture(&shared, id).and_then(|capture| {
                let controls = capture.controls;
                if let Some(model) = &controls {
                    grid::write_frame(
                        &mut io::sink(),
                        &ServerMsg::Grid(Box::new(GridServerMessage::Controls(model.clone()))),
                        limits.frame_bytes,
                    )
                    .map_err(|_| GridError::LimitExceeded)?;
                }
                let targets = capture
                    .panes
                    .iter()
                    .map(|pane| (pane.id, pane.version))
                    .collect();
                let mut frame = capture.frame;
                frame.panes = capture
                    .panes
                    .into_iter()
                    .map(export_pane)
                    .collect::<Result<_, _>>()?;
                frame.validate(&limits)?;
                let revision = frame.view_revision;
                frame.view_revision = 0;
                let mut fingerprint = Fingerprint(Sha256::new());
                serde_json::to_writer(&mut fingerprint, &frame)
                    .map_err(|_| GridError::InvalidRequest)?;
                let fingerprint: [u8; 32] = fingerprint.0.finalize().into();
                frame.view_revision = revision;
                Ok((frame, targets, fingerprint, controls))
            });
            let (frame, targets, fingerprint, controls) = match prepared {
                Ok(prepared) => prepared,
                Err(error) => {
                    connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                    let _ = connection
                        .write(GridServerMessage::ResyncRequired(error), limits.frame_bytes);
                    break;
                }
            };
            if let Some(model) = controls
                && published_controls != Some(model.revision)
            {
                let revision = model.revision;
                connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                if connection
                    .write(GridServerMessage::Controls(model), limits.frame_bytes)
                    .is_err()
                {
                    break;
                }
                published_controls = Some(revision);
                connection.arm(None);
            }
            if acknowledged_fingerprint != Some(fingerprint) {
                let Some(next) = stream_id.checked_add(1) else {
                    break;
                };
                stream_id = next;
                let transaction = match grid::full_transaction(&frame, stream_id, 1, &limits) {
                    Ok(transaction) if transaction.wire_bytes <= limits.pending_bytes as usize => {
                        transaction
                    }
                    _ => {
                        connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                        let _ = connection.write(
                            GridServerMessage::ResyncRequired(GridError::LimitExceeded),
                            limits.frame_bytes,
                        );
                        break;
                    }
                };
                let deadline = Instant::now() + ACK_TIMEOUT;
                connection.arm(Some(deadline));
                // Transaction ownership and serialized buffers live on this worker
                // until each synchronous library operation completes/cancels.
                for message in transaction.messages {
                    if connection.write(message, limits.frame_bytes).is_err() {
                        break 'connection;
                    }
                }
                pending = Some(Pending {
                    stream: stream_id,
                    deadline,
                    targets,
                    fingerprint,
                });
            }
        }
        let wait = pending
            .as_ref()
            .map_or(Duration::from_secs(3600), |pending| {
                pending.deadline.saturating_duration_since(Instant::now())
            });
        let event = match receiver.recv_timeout(wait) {
            Ok(event) => event,
            Err(mpsc::RecvTimeoutError::Timeout) if pending.is_none() => continue,
            Err(_) => break,
        };
        match event {
            Wake::Closed => break,
            Wake::Dirty => {}
            Wake::Message(message) => {
                let request = request_id(&message);
                let quit = matches!(*message, GridClientMessage::QuitAll { .. });
                let preparing_resume = matches!(*message, GridClientMessage::Resume { .. });
                if preparing_resume && pending.is_none() {
                    connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                }
                let result = match *message {
                    GridClientMessage::Detach { .. } => break,
                    GridClientMessage::Ack {
                        stream_id,
                        applied_seq,
                        ..
                    } => {
                        if pending
                            .as_ref()
                            .is_some_and(|pending| pending.stream == stream_id && applied_seq == 1)
                        {
                            let accepted = pending.take().unwrap();
                            acknowledged_fingerprint = Some(accepted.fingerprint);
                            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(client) = state.desktop.clients.get_mut(&id) {
                                client.acknowledged = accepted.targets;
                            }
                            connection.arm(None);
                            continue;
                        }
                        Err(GridError::WrongSequence)
                    }
                    GridClientMessage::Resync { .. } => {
                        pending = None;
                        acknowledged_fingerprint = None;
                        let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(client) = state.desktop.clients.get_mut(&id) {
                            client.acknowledged.clear();
                        }
                        dirty.store(true, Ordering::Release);
                        connection.arm(None);
                        continue;
                    }
                    message => action(&shared, id, message),
                };
                let accepted_quit = quit && result.is_ok();
                let response = result.unwrap_or_else(|error| {
                    let state = shared.lock().unwrap_or_else(|e| e.into_inner());
                    GridServerMessage::Reply(reply(&state, id, request, None, Some(error)))
                });
                if pending.is_none() {
                    connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                }
                let written = connection.write(response, limits.frame_bytes);
                if accepted_quit {
                    quit_private_daemon(&shared);
                }
                if written.is_err() {
                    break;
                }
                if pending.is_none() {
                    connection.arm(None);
                }
            }
        }
    }
    connection.close();
    shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .desktop
        .clients
        .remove(&id);
    // Drop the bounded receiver before joining: a reader may be waiting to enqueue
    // one request. In-flight pipe I/O itself is canceled on the owned connection.
    drop(receiver);
    let _ = reader_thread.join();
    let _ = watchdog_thread.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn blocked_private_pipe_input_does_not_hold_the_global_state_lock() {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::System::Pipes::CreatePipe;
        struct SignallingWriter {
            file: std::fs::File,
            started: Option<mpsc::Sender<()>>,
        }
        impl Write for SignallingWriter {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if let Some(started) = self.started.take() {
                    let _ = started.send(());
                }
                self.file.write(bytes)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.file.flush()
            }
        }
        let mut read = std::ptr::null_mut();
        let mut write = std::ptr::null_mut();
        // SAFETY: both output pointers are writable, optional security is null, and
        // these new anonymous handles are private to this test (not a Crew socket).
        assert_ne!(
            unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 4096) },
            0
        );
        // SAFETY: successful CreatePipe transferred each distinct handle to this scope.
        let _reader = unsafe { std::fs::File::from_raw_handle(read) };
        // SAFETY: write is the other owned CreatePipe handle and has not been wrapped.
        let file = unsafe { std::fs::File::from_raw_handle(write) };
        let (started_tx, started_rx) = mpsc::channel();
        let writer = super::super::input_writer::QueuedWriter::new(Box::new(SignallingWriter {
            file,
            started: Some(started_tx),
        }))
        .unwrap();
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        state.panes.get_mut(&9).unwrap().writer = writer;
        let epoch = state.events.epoch().to_owned();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["paste"]);
        client.acknowledged.insert(9, version);
        let (wake, _wake_receiver) = mpsc::sync_channel(1);
        client.wake = wake;
        state.desktop.clients.insert(1, client);
        let shared = Arc::new(Mutex::new(state));
        let paste_shared = shared.clone();
        let paste = std::thread::spawn(move || {
            action(
                &paste_shared,
                1,
                GridClientMessage::Paste {
                    request_id: 1,
                    target: GridTarget {
                        daemon_epoch: epoch,
                        pane_id: 9,
                        grid_epoch: version.grid,
                    },
                    input_seq: 1,
                    text: "x".repeat(256 * 1024),
                },
            )
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let doctor_shared = shared.clone();
        let (doctor_tx, doctor_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = crate::api::handle(&doctor_shared, crate::api::Request::ServerDoctor);
            let _ = doctor_tx.send(result);
        });
        assert!(
            doctor_rx
                .recv_timeout(Duration::from_millis(750))
                .unwrap()
                .is_ok()
        );
        assert!(matches!(
            paste.join().unwrap().unwrap(),
            GridServerMessage::Reply(GridReply {
                status: DeliveryStatus::DeliveryUncertain,
                ..
            })
        ));
    }

    fn subscription(capabilities: &[&str]) -> Subscription {
        let (wake, _) = mpsc::sync_channel(1);
        Subscription {
            workspace: 1,
            viewport: Viewport { cols: 80, rows: 24 },
            limits: GridLimits::default(),
            capabilities: capabilities.iter().map(|value| (*value).into()).collect(),
            dirty: Arc::new(AtomicBool::new(false)),
            closed: Arc::new(AtomicBool::new(false)),
            wake,
            acknowledged: BTreeMap::new(),
            scroll: HashMap::new(),
            composition: None,
            input: InputSequence::default(),
            focus: ClientFocus::default(),
        }
    }

    #[test]
    fn configured_controls_reuse_defaults_and_report_every_unsupported_default_binding() {
        use crate::commands::Cmd;
        let mut state = super::super::test_state();
        let (model, commands) = controls(&state).unwrap();
        assert_eq!(model.buttons.len(), 12);
        assert!(matches!(
            commands["toolbar:2"],
            Cmd::SplitWindow {
                horizontal: true,
                ..
            }
        ));
        assert!(matches!(
            commands["toolbar:3"],
            Cmd::SplitWindow {
                horizontal: false,
                ..
            }
        ));
        assert_eq!(
            model.buttons[6].action,
            GridControlAction::Copy { page_up: false }
        );
        assert_eq!(
            model.buttons[8].action,
            GridControlAction::Choose {
                windows_only: false
            }
        );
        assert!(model.buttons[9].confirmation);
        let unsupported: std::collections::BTreeSet<_> = model
            .bindings
            .iter()
            .filter(|binding| {
                matches!(
                    binding.control.action,
                    GridControlAction::Unavailable { .. }
                )
            })
            .map(|binding| binding.key.as_str())
            .collect();
        assert_eq!(
            unsupported,
            [
                "Tab", "BTab", "a", "(", ")", "&", ":", ",", "$", "r", "R", "?"
            ]
            .into_iter()
            .collect()
        );
        state.desktop.view_revision = 999;
        assert_eq!(controls(&state).unwrap().0.revision, model.revision);
        state.bindings.insert("F4".into(), "next-window".into());
        state.bindings.remove("c");
        let changed = controls(&state).unwrap().0;
        assert_ne!(changed.revision, model.revision);
        assert!(changed.bindings.iter().any(|binding| binding.key == "F4"));
        assert!(!changed.bindings.iter().any(|binding| binding.key == "c"));
        state.cfg.theme.preset = "aurora".into();
        state.bindings = state.cfg.bindings().0;
        let aurora = controls(&state).unwrap().0;
        for key in ["n", "b"] {
            assert!(aurora.bindings.iter().any(|binding| binding.key == key
                && matches!(
                    binding.control.action,
                    GridControlAction::Unavailable { .. }
                )));
        }
        for key in ["N", "B"] {
            assert!(aurora.bindings.iter().any(|binding| binding.key == key
                && !matches!(
                    binding.control.action,
                    GridControlAction::Unavailable { .. }
                )));
        }
    }

    #[test]
    fn custom_controls_keep_labels_and_hide_server_owned_launch_text() {
        let mut state = super::super::test_state();
        state.cfg.toolbar_buttons = vec![crate::config::ToolbarButton {
            label: "Build / 建置".into(),
            command: "new-window --command 'echo PRIVATE_CONFIGURED_TEXT'".into(),
        }];
        let (model, _) = controls(&state).unwrap();
        assert_eq!(model.buttons[0].label, "Build / 建置");
        assert_eq!(model.buttons[0].label_zh_tw, model.buttons[0].label);
        assert_eq!(model.buttons[0].action, GridControlAction::Core);
        assert!(
            !serde_json::to_string(&model)
                .unwrap()
                .contains("PRIVATE_CONFIGURED_TEXT")
        );
        state.cfg.toolbar_buttons[0].command =
            "new-window --command 'echo DIFFERENT_PRIVATE_TEXT'".into();
        assert_ne!(controls(&state).unwrap().0.revision, model.revision);
        for index in 0..257 {
            state
                .bindings
                .insert(format!("fixture-{index}"), "next-pane".into());
        }
        assert_eq!(controls(&state).unwrap_err(), GridError::LimitExceeded);
    }

    #[test]
    fn core_controls_require_capability_current_configuration_target_and_confirmation() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        let epoch = state.events.epoch().to_owned();
        let revision = controls(&state).unwrap().0.revision;
        let shared = Arc::new(Mutex::new(state));
        let invoke =
            |id: &str, revision, pane_id, confirmed, input_seq| GridClientMessage::Action {
                request_id: input_seq,
                daemon_epoch: epoch.clone(),
                action: GridAction::InvokeControl {
                    revision,
                    id: id.into(),
                    pane_id,
                    confirmed,
                    input_seq,
                },
            };
        assert_eq!(
            action(&shared, 1, invoke("toolbar:4", revision + 1, 9, false, 1)),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(
            action(&shared, 1, invoke("toolbar:6", revision, 9, false, 1)),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(
            action(&shared, 1, invoke("toolbar:9", revision, 9, false, 1)),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(
            action(&shared, 1, invoke("toolbar:4", revision, 3, false, 1)),
            Err(GridError::StaleTarget)
        );
        assert!(shared.lock().unwrap().sessions[0].windows[0].zoomed);
        action(&shared, 1, invoke("toolbar:4", revision, 9, false, 1)).unwrap();
        assert!(!shared.lock().unwrap().sessions[0].windows[0].zoomed);
        {
            let mut state = shared.lock().unwrap();
            let version = state.desktop.panes[&9];
            state
                .desktop
                .clients
                .get_mut(&1)
                .unwrap()
                .acknowledged
                .insert(9, version);
        }
        assert_eq!(
            action(&shared, 1, invoke("toolbar:4", revision, 9, false, 1)),
            Err(GridError::WrongSequence)
        );
        action(&shared, 1, invoke("toolbar:4", revision, 9, false, 2)).unwrap();
        assert!(shared.lock().unwrap().sessions[0].windows[0].zoomed);
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .capabilities
            .clear();
        assert_eq!(
            action(&shared, 1, invoke("toolbar:4", revision, 9, false, 3)),
            Err(GridError::UnsupportedCapability)
        );
    }

    #[test]
    fn explicit_copy_buffer_is_bounded_and_does_not_enter_shared_copy_or_change_history() {
        let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
        state.desktop.clients.insert(1, subscription(&["controls"]));
        let epoch = state.events.epoch().to_owned();
        let before: Vec<_> = state
            .panes
            .iter()
            .map(|(id, pane)| {
                (
                    *id,
                    pane.parser.screen().contents(),
                    pane.parser.screen().scrollback(),
                    pane.copy.is_some(),
                )
            })
            .collect();
        let shared = Arc::new(Mutex::new(state));
        let set = |text| GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch.clone(),
            action: GridAction::SetCopyBuffer { text },
        };
        action(&shared, 1, set("explicit local selection".into())).unwrap();
        assert_eq!(
            action(
                &shared,
                1,
                set("x".repeat(GridLimits::default().max_text_bytes as usize + 1))
            ),
            Err(GridError::LimitExceeded)
        );
        let state = shared.lock().unwrap();
        assert_eq!(state.buffer.as_deref(), Some("explicit local selection"));
        for (id, contents, scroll, copy) in before {
            assert_eq!(state.panes[&id].parser.screen().contents(), contents);
            assert_eq!(state.panes[&id].parser.screen().scrollback(), scroll);
            assert_eq!(state.panes[&id].copy.is_some(), copy);
        }
        assert_eq!(input.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn daemon_paste_buffer_uses_checked_input_sequence_and_writer_receipt() {
        let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
        state
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(b"\x1b[?2004h");
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, state.desktop.panes[&9]);
        state.desktop.clients.insert(1, client);
        state.buffer = Some("daemon buffer".into());
        let epoch = state.events.epoch().to_owned();
        let revision = controls(&state).unwrap().0.revision;
        let shared = Arc::new(Mutex::new(state));
        let paste = |input_seq| GridClientMessage::Action {
            request_id: input_seq,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: "toolbar:7".into(),
                pane_id: 9,
                confirmed: false,
                input_seq,
            },
        };
        let GridServerMessage::Reply(response) = action(&shared, 1, paste(1)).unwrap() else {
            panic!("expected receipt");
        };
        assert_eq!(response.status, DeliveryStatus::Delivered);
        let expected = grid::paste_bytes("daemon buffer", true, &GridLimits::default())
            .unwrap()
            .len();
        assert_eq!(input.load(Ordering::SeqCst), expected);
        assert_eq!(action(&shared, 1, paste(1)), Err(GridError::WrongSequence));
        shared.lock().unwrap().buffer =
            Some("x".repeat(GridLimits::default().max_text_bytes as usize + 1));
        assert_eq!(action(&shared, 1, paste(2)), Err(GridError::LimitExceeded));
        assert_eq!(input.load(Ordering::SeqCst), expected);
    }

    #[test]
    fn native_composition_and_tui_typing_share_the_existing_focus_guard() {
        let now = Instant::now();
        let session = super::super::test_session("native", 80, 24, 1);
        let mut hub = Hub::default();
        let mut client = subscription(&["autofocus"]);
        client.composition = Some(GridTarget {
            daemon_epoch: "epoch".into(),
            pane_id: 1,
            grid_epoch: 1,
        });
        hub.clients.insert(1, client);
        let edge = Edge {
            pane: 2,
            generation: 4,
            status: crate::api::Status::Blocked,
        };
        let candidate = autofocus::Candidate {
            edge,
            session: 1,
            window: 1,
            enabled: true,
            agent: true,
            changes_shared_view: true,
        };
        let policy = Policy {
            mode: autofocus::Mode::On,
            scope: autofocus::Scope::Session,
            idle: Duration::from_secs(1),
            dwell: Duration::from_secs(1),
        };
        let viewers = hub.autofocus_viewers(std::slice::from_ref(&session));
        let viewer = viewers[0];
        assert_eq!(viewer.id, NATIVE_VIEWER_BIT | 1);
        assert_eq!(
            decide(&[edge], &[candidate], &viewer, &viewers, policy, now),
            (None, Some(edge))
        );
        hub.clients.get_mut(&1).unwrap().composition = None;
        let viewer = hub.autofocus_viewers(std::slice::from_ref(&session))[0];
        let tui = Viewer {
            id: 2,
            session: 1,
            window: 1,
            pane: 1,
            last_input: Some(now),
            last_jump: None,
            guarded: false,
        };
        assert_eq!(
            decide(&[edge], &[candidate], &viewer, &[viewer, tui], policy, now),
            (None, Some(edge))
        );
        let later = now + Duration::from_secs(2);
        assert_eq!(
            decide(
                &[edge],
                &[candidate],
                &viewer,
                &[viewer, tui],
                policy,
                later
            ),
            (Some(2), None)
        );
    }

    #[test]
    fn native_jump_records_dwell_and_consumes_only_the_selected_edge() {
        let now = Instant::now();
        let session = super::super::test_session("native", 80, 24, 1);
        let selected = Edge {
            pane: 2,
            generation: 1,
            status: crate::api::Status::Blocked,
        };
        let remaining = Edge {
            pane: 3,
            generation: 2,
            status: crate::api::Status::Done,
        };
        let mut hub = Hub::default();
        let mut client = subscription(&["autofocus"]);
        client.focus.queue = vec![selected, remaining];
        hub.clients.insert(1, client);
        let viewers = hub.autofocus_viewers(std::slice::from_ref(&session));
        hub.note_shared_jump(&viewers, 2, true, now);
        let focus = &hub.clients[&1].focus;
        assert_eq!(focus.prior, Some(1));
        assert_eq!(focus.last_jump, Some(now));
        assert_eq!(focus.queue, vec![remaining]);
        let viewer = hub.autofocus_viewers(std::slice::from_ref(&session))[0];
        let policy = Policy {
            mode: autofocus::Mode::On,
            scope: autofocus::Scope::Session,
            idle: Duration::from_secs(1),
            dwell: Duration::from_secs(1),
        };
        let mut candidate = autofocus::Candidate {
            edge: remaining,
            session: 1,
            window: 1,
            enabled: true,
            agent: false,
            changes_shared_view: true,
        };
        assert!(
            !eligible(remaining, &candidate, &viewer, policy),
            "Done is restricted to agent candidates"
        );
        candidate.agent = true;
        assert_eq!(
            decide(&focus.queue, &[candidate], &viewer, &[viewer], policy, now),
            (None, Some(remaining))
        );
        assert_eq!(
            decide(
                &focus.queue,
                &[candidate],
                &viewer,
                &[viewer],
                policy,
                now + Duration::from_secs(2)
            ),
            (Some(3), None)
        );
    }

    #[test]
    fn native_history_guard_tracks_visible_panes_and_ignores_closed_subscriptions() {
        let session = super::super::test_session("native", 80, 24, 1);
        let mut hub = Hub::default();
        let mut client = subscription(&["autofocus"]);
        client.scroll.insert(99, 2);
        hub.clients.insert(1, client);
        assert!(!hub.autofocus_viewers(std::slice::from_ref(&session))[0].guarded);
        hub.clients.get_mut(&1).unwrap().scroll.insert(1, 2);
        assert!(hub.autofocus_viewers(std::slice::from_ref(&session))[0].guarded);
        hub.clients[&1].closed.store(true, Ordering::Release);
        assert!(hub.autofocus_viewers(&[session]).is_empty());
    }

    #[test]
    fn disabling_global_focus_clears_native_pending_edges_without_ansi_clients() {
        let mut state = super::super::test_state();
        state.cfg.auto_focus = autofocus::Mode::Off;
        let mut client = subscription(&["autofocus"]);
        client.focus.queue.push(Edge {
            pane: 2,
            generation: 1,
            status: crate::api::Status::Blocked,
        });
        client.focus.notified = Some((2, 1));
        state.desktop.clients.insert(1, client);
        assert!(!state.desktop_autofocus_update(&[], Instant::now()));
        assert!(state.desktop.clients[&1].focus.queue.is_empty());
        assert_eq!(state.desktop.clients[&1].focus.notified, None);
        assert!(state.clients.is_empty());
    }

    #[test]
    fn queue_refresh_replaces_stale_generations_and_preserves_independent_viewer_edges() {
        let stale = Edge {
            pane: 2,
            generation: 1,
            status: crate::api::Status::Blocked,
        };
        let fresh = Edge {
            generation: 2,
            ..stale
        };
        let candidate = Candidate {
            edge: fresh,
            session: 1,
            window: 1,
            enabled: true,
            agent: true,
            changes_shared_view: true,
        };
        let independent = Viewer {
            id: 3,
            session: 2,
            window: 2,
            pane: 3,
            last_input: None,
            last_jump: None,
            guarded: false,
        };
        let policy = Policy {
            mode: autofocus::Mode::On,
            scope: autofocus::Scope::All,
            idle: Duration::from_secs(1),
            dwell: Duration::from_secs(1),
        };
        let mut focus = ClientFocus {
            queue: vec![stale],
            ..Default::default()
        };
        refresh_focus_queue(&mut focus, &[fresh], &[candidate], &independent, policy);
        refresh_focus_queue(&mut focus, &[fresh], &[candidate], &independent, policy);
        assert_eq!(focus.queue, vec![fresh]);
        // It is independently attached, so a jump within workspace 1 does not
        // consume this viewer's pending generation before its own decision.
        assert_eq!(
            decide(
                &focus.queue,
                &[candidate],
                &independent,
                &[independent],
                policy,
                Instant::now()
            ),
            (Some(2), None)
        );
    }

    #[test]
    fn resume_nonce_returns_original_receipt_without_resolving_or_spawning_again() {
        let mut state = super::super::test_state();
        let epoch = state.events.epoch().to_owned();
        state.desktop.clients.insert(1, subscription(&["resume"]));
        state.desktop.resume_receipts.insert(
            10,
            ResumeReceipt {
                key: "opaque-key".into(),
                new_tab: false,
                workspace: 1,
                reply: Some(GridReply {
                    request_id: 4,
                    view_revision: 9,
                    workspace_id: Some(1),
                    pane_id: Some(8),
                    status: DeliveryStatus::Delivered,
                    error: None,
                }),
            },
        );
        let shared = Arc::new(Mutex::new(state));
        let response = resume(
            &shared,
            1,
            20,
            epoch.clone(),
            "opaque-key".into(),
            10,
            false,
        )
        .unwrap();
        let GridServerMessage::Reply(response) = response else {
            panic!("expected receipt");
        };
        assert_eq!(response.request_id, 20);
        assert_eq!(response.pane_id, Some(8));
        assert_eq!(response.status, DeliveryStatus::Delivered);
        assert_eq!(
            resume(&shared, 1, 21, epoch, "different-key".into(), 10, false),
            Err(GridError::InvalidRequest)
        );
        let state = shared.lock().unwrap();
        assert_eq!(state.desktop.resume_receipts.len(), 1);
        assert!(state.panes.is_empty());
    }

    #[test]
    fn pending_nonce_is_uncertain_and_zero_nonce_never_enters_resolution() {
        let mut state = super::super::test_state();
        let epoch = state.events.epoch().to_owned();
        state.desktop.clients.insert(1, subscription(&["resume"]));
        state.desktop.resume_receipts.insert(
            10,
            ResumeReceipt {
                key: "opaque-key".into(),
                new_tab: true,
                workspace: 1,
                reply: None,
            },
        );
        let shared = Arc::new(Mutex::new(state));
        let response =
            resume(&shared, 1, 20, epoch.clone(), "opaque-key".into(), 10, true).unwrap();
        let GridServerMessage::Reply(response) = response else {
            panic!("expected receipt");
        };
        assert_eq!(response.status, DeliveryStatus::DeliveryUncertain);
        assert_eq!(response.pane_id, None);
        assert_eq!(
            resume(&shared, 1, 21, epoch, "opaque-key".into(), 0, false),
            Err(GridError::InvalidRequest)
        );
        assert!(shared.lock().unwrap().panes.is_empty());
    }

    #[test]
    fn quit_authorization_rejects_wrong_epoch_or_missing_confirmation_before_mutation() {
        let mut state = super::super::test_state();
        let epoch = state.events.epoch().to_owned();
        state
            .sessions
            .push(super::super::test_session("private", 80, 24, 7));
        state
            .desktop
            .clients
            .insert(1, subscription(&["quit_all", "layout"]));
        let shared = Arc::new(Mutex::new(state));
        assert_eq!(
            action(
                &shared,
                1,
                GridClientMessage::QuitAll {
                    request_id: 1,
                    expected_epoch: "old".into(),
                    explicit_confirmation: true,
                }
            ),
            Err(GridError::WrongEpoch)
        );
        assert_eq!(
            action(
                &shared,
                1,
                GridClientMessage::QuitAll {
                    request_id: 2,
                    expected_epoch: epoch.clone(),
                    explicit_confirmation: false,
                }
            ),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(
            action(
                &shared,
                1,
                GridClientMessage::Action {
                    request_id: 3,
                    daemon_epoch: epoch,
                    action: GridAction::Layout {
                        pane_id: 7,
                        name: "tiled; arbitrary".into()
                    },
                }
            ),
            Err(GridError::InvalidRequest)
        );
        let state = shared.lock().unwrap();
        assert_eq!(state.sessions.len(), 1);
        assert_eq!(state.desktop.view_revision, 0);
    }

    #[test]
    fn epochs_change_only_for_replacement_and_history_changes_on_output() {
        let mut hub = Hub::default();
        hub.pane_changed(7, (24, 80), false, false);
        let first = hub.panes[&7];
        hub.pane_changed(7, (24, 80), false, false);
        let output = hub.panes[&7];
        assert_eq!(first.grid, output.grid);
        assert!(output.revision > first.revision && output.history > first.history);
        hub.pane_changed(7, (24, 80), true, false);
        assert!(hub.panes[&7].grid > output.grid);
        let alternate = hub.panes[&7].grid;
        hub.pane_changed(7, (24, 80), true, true);
        assert!(hub.panes[&7].grid > alternate);
    }

    #[test]
    fn empty_default_capacity_does_not_preallocate_the_entire_history() {
        let parser = vt100::Parser::new(24, 80, 10000);
        assert_eq!(parser.screen().retained_scrollback_rows(), 0);
        assert!(parser.screen().estimated_clone_bytes() < 1024 * 1024);
    }

    #[test]
    fn owned_screen_export_does_not_change_tui_offset_and_preserves_wide_cells() {
        let mut parser = vt100::Parser::new(3, 10, 20);
        parser.process("one\r\ntwo\r\n三a\u{301}\r\nfour".as_bytes());
        parser.screen_mut().set_scrollback(1);
        let before = parser.screen().scrollback();
        let pane = export_pane(CapturedPane {
            id: 1,
            version: PaneVersion::new((3, 10), false),
            scroll: 0,
            screen: parser.screen().clone(),
        })
        .unwrap();
        assert_eq!(parser.screen().scrollback(), before);
        assert_eq!(pane.row_data[1].cells[0].text, "三");
        assert_eq!(pane.row_data[1].cells[0].width, 2);
        assert_eq!(pane.row_data[1].cells[1].width, 0);
        assert_eq!(pane.row_data[1].cells[2].text, "a\u{301}");
    }

    #[test]
    fn notifications_coalesce_without_blocking_and_closed_subscriptions_are_removed() {
        let (wake, receiver) = mpsc::sync_channel(1);
        let dirty = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let mut hub = Hub::default();
        hub.clients.insert(
            1,
            Subscription {
                workspace: 1,
                viewport: Viewport { cols: 80, rows: 24 },
                limits: GridLimits::default(),
                capabilities: vec!["full".into()],
                dirty: dirty.clone(),
                closed: closed.clone(),
                wake,
                acknowledged: BTreeMap::new(),
                scroll: HashMap::new(),
                composition: None,
                input: InputSequence::default(),
                focus: ClientFocus::default(),
            },
        );
        for _ in 0..1000 {
            hub.invalidate();
        }
        assert!(dirty.load(Ordering::Acquire));
        assert!(matches!(receiver.try_recv(), Ok(Wake::Dirty)));
        assert!(receiver.try_recv().is_err());
        closed.store(true, Ordering::Release);
        hub.invalidate();
        assert!(hub.clients.is_empty());
    }
}
