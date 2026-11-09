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
    "profile",
    "layout",
    "autofocus",
    "resume",
    "quit_all",
    "controls",
    "rename",
    "close_pane",
    "close_tab",
    "move_pane",
    "pane_resize",
    "clipboard",
    "subagents",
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
    /// An app's OSC 52 copy, written by the client's own worker outside the state lock.
    Clipboard(Box<GridClipboard>),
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

    /// Hand an app's OSC 52 copy to every desktop client showing `workspace` that enabled
    /// the `clipboard` capability. No I/O here: each client's worker writes it outside the
    /// state lock, and the client itself decides (window focus, pane on screen). A copy
    /// that does not fit the client's frame limit, measured exactly as it will be written,
    /// or a full wake queue drops it; the client stays connected. Returns how many got it.
    pub(crate) fn app_clipboard(&self, workspace: usize, pane: usize, text: &str) -> usize {
        let copy = GridClipboard {
            pane_id: pane as u64,
            text: text.to_owned(),
        };
        // Measure the complete value `Connection::write` sends, the `ServerMsg::Grid`
        // envelope included, with the same cap `write_frame` applies.
        let wire = ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(copy.clone())));
        self.clients
            .values()
            .filter(|client| {
                client.workspace == workspace
                    && client.capabilities.iter().any(|c| c == "clipboard")
                    && grid::fits_frame(&wire, client.limits.frame_bytes)
            })
            .filter(|client| {
                client
                    .wake
                    .try_send(Wake::Clipboard(Box::new(copy.clone())))
                    .is_ok()
            })
            .count()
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

/// Next/previous pane that needs attention, in exactly the TUI's order: it reuses
/// `commands::attention_items` and `commands::pick_attention`, so the ring scan from
/// the active pane and the `Blocked`-before-`Done` ranking match `next-attention`.
fn next_attention_target(origin: usize, backward: bool, state: &State) -> Option<usize> {
    let items = crate::commands::attention_items(state);
    crate::commands::pick_attention(&items, Some(origin), backward).map(|(pane, _)| pane)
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
        | Cmd::NextAttention { .. }
        | Cmd::SelectLayout(_)
        | Cmd::NextLayout
        | Cmd::ToggleAutoFocus
        | Cmd::ResizePane(..)
        | Cmd::SwapPane { .. }
        | Cmd::MoveWindow { .. }
        | Cmd::PasteBuffer
        | Cmd::KillPane
        | Cmd::KillWindow { target: None }
        | Cmd::SourceFile(_)
        | Cmd::SwitchClient { .. } => GridControlAction::Core,
        // The native client owns the prompt: it prefills the tab/workspace name and
        // sends a validated `RenameTab`/`RenameWorkspace` back. An inline name in the
        // configured binding is therefore not applied here.
        Cmd::RenameWindow(_) => GridControlAction::Rename {
            target: RenameTarget::Window,
        },
        Cmd::RenameSession(_) => GridControlAction::Rename {
            target: RenameTarget::Session,
        },
        // GUI-local overlay over `GridControls::bindings`; no daemon round trip.
        Cmd::ListKeys => GridControlAction::ListKeys,
        // Only the invoking tab is addressable by stable ID; publishing a named
        // `-t SESSION:IDX` target as Core would fail only after the user confirmed.
        Cmd::KillWindow { target: Some(_) } => GridControlAction::Unavailable {
            reason: "kill-window with an explicit target is unavailable in CrewDesk".into(),
        },
        Cmd::CommandPrompt => GridControlAction::Unavailable {
            reason: "CrewDesk does not accept arbitrary commands".into(),
        },
        Cmd::ResumePane => GridControlAction::Unavailable {
            reason: "Use the Recent sidebar to resume a session".into(),
        },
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
    // Killing a whole tab always asks first, and so does kill-pane; the binding's
    // own `confirm-before` wrapper is folded into `confirmation` above.
    confirmation |= matches!(command, Cmd::KillPane | Cmd::KillWindow { .. });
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
        next_attention: None,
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
            if matches!(
                command,
                crate::commands::Cmd::NextAttention { backward: false }
            ) {
                model.next_attention.get_or_insert_with(|| id.clone());
            }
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
            if matches!(
                command,
                crate::commands::Cmd::NextAttention { backward: false }
            ) {
                model.next_attention.get_or_insert_with(|| id.clone());
            }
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
    let tab_states: BTreeMap<usize, Option<PaneState>> = state
        .sessions
        .iter()
        .flat_map(|session| session.windows.iter())
        .map(|window| {
            let state = window
                .panes()
                .iter()
                .filter_map(|id| state.panes.get(id))
                .map(|pane| crate::semantic::pane(pane, &state.cfg).status)
                .filter_map(|status| match status {
                    crate::api::Status::Blocked => Some((3, PaneState::Blocked)),
                    crate::api::Status::Working => Some((2, PaneState::Working)),
                    crate::api::Status::Done => Some((1, PaneState::Done)),
                    crate::api::Status::Idle | crate::api::Status::Unknown => None,
                })
                .max_by_key(|(rank, _)| *rank)
                .map(|(_, state)| state);
            (window.id, state)
        })
        .collect();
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
                || desktop.panes.get(&pane).is_none_or(|version| {
                    target.grid_epoch == 0 || target.grid_epoch > version.grid
                })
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
                    let tab_states = &tab_states;
                    s.windows.iter().map(move |w| TabMeta {
                        tab_id: w.id as u64,
                        workspace_id: s.id as u64,
                        title: bounded_metadata(&w.name),
                        state: tab_states.get(&w.id).copied().flatten(),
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

/// Point this native viewer at `workspace` with the `select_workspace` message policy:
/// shared-view re-pointing, `last_used`, the viewer's own workspace and the native
/// invalidation. `switch-client` deliberately does not use it (invoking viewer only).
fn select_workspace(state: &mut State, id: u64, workspace: usize) -> Result<usize, GridError> {
    let si = state
        .sessions
        .iter()
        .position(|session| session.id == workspace)
        .ok_or(GridError::StaleTarget)?;
    let previous = state
        .target_session(None)
        .ok()
        .map(|si| state.sessions[si].id);
    let previous_name = previous.and_then(|previous| {
        state
            .sessions
            .iter()
            .find(|session| session.id == previous)
            .map(|session| session.name.clone())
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
    state
        .desktop
        .clients
        .get_mut(&id)
        .ok_or(GridError::StaleTarget)?
        .workspace = workspace;
    if let Some(previous) = previous {
        state.desktop.shared_workspace_changed(previous, workspace);
    }
    Ok(si)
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

/// Validate a pane-addressed text/key/paste/composition target. Unlike coordinate-based
/// `Pointer` or `HistoryPage` requests, character input remains valid for an existing
/// acknowledged pane even when `grid_epoch` advanced (e.g. during a viewport resize or
/// alternate-screen toggle) before the client has acknowledged the next snapshot.
fn validate_input_target(
    state: &State,
    client: u64,
    target: &GridTarget,
) -> Result<usize, GridError> {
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
    if target.grid_epoch == 0
        || target.grid_epoch > current.grid
        || subscription
            .acknowledged
            .get(&pane)
            .is_none_or(|v| v.grid == 0 || v.grid > current.grid)
    {
        return Err(GridError::StaleTarget);
    }
    if subscription.composition.as_ref().is_some_and(|pinned| {
        pinned.daemon_epoch != target.daemon_epoch || pinned.pane_id != target.pane_id
    }) {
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
            GridAction::ClosePane { .. } => "close_pane",
            GridAction::CloseTab { .. } => "close_tab",
            GridAction::SwapPanes { .. } => "move_pane",
            GridAction::ResizePane { .. } => "pane_resize",
        },
        GridClientMessage::Resume { .. } => "resume",
        GridClientMessage::QuitAll { .. } => "quit_all",
        _ => "full",
    }
}

/// Resize only the requesting viewer's current tab, never a background or foreign
/// layout. No focus mutation: resizing a divider must not steal terminal focus.
fn resize_panes(
    state: &mut State,
    client_id: u64,
    tab_id: u64,
    pane_id: u64,
    other_pane_id: u64,
    dir: crate::layout::Dir,
    position: Option<f32>,
) -> Result<(), GridError> {
    if position.is_some_and(|p| !p.is_finite()) {
        return Err(GridError::InvalidRequest);
    }
    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
    let other = usize::try_from(other_pane_id).map_err(|_| GridError::StaleTarget)?;
    let workspace = state
        .desktop
        .clients
        .get(&client_id)
        .ok_or(GridError::StaleTarget)?
        .workspace;
    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
    let session = &state.sessions[si];
    let window = &session.windows[wi];
    if session.id != workspace
        || session.active != wi
        || window.id as u64 != tab_id
        || state.locate(other) != Some((si, wi))
        || !state.panes.contains_key(&pane)
        || !state.panes.contains_key(&other)
    {
        return Err(GridError::StaleTarget);
    }
    if window.zoomed {
        return Err(GridError::InvalidRequest);
    }
    let area = state.desktop.native_viewport(workspace).map_or_else(
        || state.pane_area(session),
        |v| crate::layout::Rect {
            x: 0,
            y: 0,
            w: v.cols,
            h: v.rows,
        },
    );
    let (origin, extent) = if dir == crate::layout::Dir::H {
        (area.x, area.w)
    } else {
        (area.y, area.h)
    };
    if position.is_some_and(|p| p < f32::from(origin) || p > f32::from(origin) + f32::from(extent))
    {
        return Err(GridError::InvalidRequest);
    }
    let window = &mut state.sessions[si].windows[wi];
    if !window.layout.set_boundary(pane, other, dir, position, area) {
        return Err(GridError::InvalidRequest);
    }
    window.layout_preset = None;
    // The established path resizes only changed PTYs and marks state dirty for
    // frame publication and the existing snapshot/autosave persistence path.
    state.relayout(si);
    Ok(())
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
            let pane = validate_input_target(&state, id, target)?;
            Some((pane, *input_seq, grid::committed_text_bytes(text, &limits)?))
        }
        GridClientMessage::Paste {
            target,
            input_seq,
            text,
            ..
        } => {
            let pane = validate_input_target(&state, id, target)?;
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
            let pane = validate_input_target(&state, id, target)?;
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
            let pane = validate_input_target(&state, id, &target)?;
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
            select_workspace(&mut state, id, workspace)?;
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
                GridAction::NewPane { pane_id, profile } => {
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
                    let resolved = profile
                        .as_deref()
                        .map(|name| {
                            crate::profile::resolve(&state, name, Default::default(), None, None)
                        })
                        .transpose()
                        .map_err(|_| GridError::InvalidRequest)?;
                    let command = resolved.as_ref().map(|p| p.command.clone());
                    let shell = crate::workspace::startup_shell(&state, command.as_deref())
                        .map_err(|_| GridError::SpawnFailed)?;
                    let native_startup = shell.is_some();
                    let created = state
                        .split_pane(
                            shared,
                            pane,
                            crate::layout::Dir::H,
                            super::SplitOptions {
                                focus: true,
                                cwd: resolved.as_ref().and_then(|p| p.cwd.clone()),
                                profile,
                                profile_env: resolved.map(|p| p.env),
                                shell,
                                ..Default::default()
                            },
                        )
                        .map_err(|_| GridError::SpawnFailed)?;
                    target_pane = Some(created as u64);
                    super::State::submit_startup(shared, created, command, native_startup);
                }
                GridAction::NewTab {
                    workspace_id,
                    profile,
                } => {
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
                    let resolved = profile
                        .as_deref()
                        .map(|name| {
                            crate::profile::resolve(&state, name, Default::default(), None, None)
                        })
                        .transpose()
                        .map_err(|_| GridError::InvalidRequest)?;
                    let command = resolved.as_ref().map(|p| p.command.clone());
                    let shell = crate::workspace::startup_shell(&state, command.as_deref())
                        .map_err(|_| GridError::SpawnFailed)?;
                    let native_startup = shell.is_some();
                    let cwd = resolved.as_ref().and_then(|p| p.cwd.clone());
                    state
                        .new_tab(
                            shared,
                            si,
                            None,
                            cwd,
                            super::Launch {
                                profile,
                                profile_env: resolved.map(|p| p.env),
                                shell,
                                ..Default::default()
                            },
                            true,
                        )
                        .map_err(|_| GridError::SpawnFailed)?;
                    target_pane = Some(state.active_pane(si) as u64);
                    super::State::submit_startup(
                        shared,
                        state.active_pane(si),
                        command,
                        native_startup,
                    );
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
                GridAction::RenameTab { tab_id, name } => {
                    grid::validate_display_name(&name)?;
                    if crate::workspace::reserved_name(&name, 't') {
                        return Err(GridError::InvalidRequest);
                    }
                    let tab = usize::try_from(tab_id).map_err(|_| GridError::StaleTarget)?;
                    let workspace = state.desktop.clients[&id].workspace;
                    let si = state
                        .sessions
                        .iter()
                        .position(|session| session.id == workspace)
                        .ok_or(GridError::StaleTarget)?;
                    let wi = state.sessions[si]
                        .windows
                        .iter()
                        .position(|window| window.id == tab)
                        .ok_or(GridError::StaleTarget)?;
                    // Same fields and event as the JSON `tab rename` API so names,
                    // auto-naming flags, persistence and event consumers agree.
                    if state.sessions[si]
                        .windows
                        .iter()
                        .enumerate()
                        .any(|(index, window)| index != wi && window.name == name)
                    {
                        return Err(GridError::InvalidRequest);
                    }
                    let window = &mut state.sessions[si].windows[wi];
                    window.name = name.clone();
                    window.manual_name = true;
                    let active = window.active;
                    state.events.record(
                        "tab.renamed",
                        None,
                        serde_json::json!({
                            "tab_id": crate::workspace::tab_id_str(tab),
                            "name": name,
                        }),
                    );
                    // A tab name feeds the pane title in the layout, so republish the
                    // frame metadata (and the controls fingerprint) like any rename.
                    state.relayout_pane(active);
                    target_pane = Some(active as u64);
                }
                GridAction::RenameWorkspace { workspace_id, name } => {
                    grid::validate_display_name(&name)?;
                    if crate::workspace::reserved_name(&name, 'w') {
                        return Err(GridError::InvalidRequest);
                    }
                    let workspace =
                        usize::try_from(workspace_id).map_err(|_| GridError::StaleTarget)?;
                    let si = state
                        .sessions
                        .iter()
                        .position(|session| session.id == workspace)
                        .ok_or(GridError::StaleTarget)?;
                    if workspace != state.desktop.clients[&id].workspace {
                        return Err(GridError::StaleTarget);
                    }
                    if state
                        .sessions
                        .iter()
                        .enumerate()
                        .any(|(index, session)| index != si && session.name == name)
                    {
                        return Err(GridError::InvalidRequest);
                    }
                    let old = std::mem::replace(&mut state.sessions[si].name, name.clone());
                    // Every attached client re-points by name, exactly as the API does.
                    for client in state.clients.values_mut().filter(|c| c.session == old) {
                        client.session = name.clone();
                        client.frame.invalidate();
                    }
                    let active = state.active_pane(si);
                    state.events.record(
                        "workspace.renamed",
                        None,
                        serde_json::json!({
                            "workspace_id": crate::workspace::workspace_id_str(workspace),
                            "name": name,
                        }),
                    );
                    state.relayout_pane(active);
                    target_pane = Some(active as u64);
                }
                GridAction::ClosePane { pane_id, confirmed } => {
                    // Same policy as the configured kill-pane binding: always confirmed.
                    if !confirmed {
                        return Err(GridError::InvalidRequest);
                    }
                    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
                    let (si, _) = state.locate(pane).ok_or(GridError::StaleTarget)?;
                    let workspace = state.desktop.clients[&id].workspace;
                    // A live pane is killed; an orphan leaf (its process already gone) is unlinked,
                    // like kill-window does, so the GUI can always clear it.
                    if state.sessions[si].id != workspace
                        || !(state.kill_pane(pane) || state.remove_orphan_leaf(pane))
                    {
                        return Err(GridError::StaleTarget);
                    }
                    target_pane = retarget_after_close(&mut state, id, workspace);
                }
                GridAction::CloseTab { tab_id, confirmed } => {
                    // Same policy as ClosePane: closing kills the tab's processes, so always confirmed.
                    if !confirmed {
                        return Err(GridError::InvalidRequest);
                    }
                    let tab = usize::try_from(tab_id).map_err(|_| GridError::StaleTarget)?;
                    let workspace = state.desktop.clients[&id].workspace;
                    let si = state
                        .sessions
                        .iter()
                        .position(|s| s.id == workspace)
                        .ok_or(GridError::StaleTarget)?;
                    let wi = state.sessions[si]
                        .windows
                        .iter()
                        .position(|w| w.id == tab)
                        .ok_or(GridError::StaleTarget)?;
                    // Same teardown as the CLI `tab close`: kill every pane of the tab. An orphan
                    // leaf (its process already gone) is unlinked, so the GUI can always clear it.
                    // The tab disappears when its last leaf exits.
                    for pane in state.sessions[si].windows[wi].panes() {
                        if !(state.kill_pane(pane) || state.remove_orphan_leaf(pane)) {
                            return Err(GridError::StaleTarget);
                        }
                    }
                    target_pane = retarget_after_close(&mut state, id, workspace);
                }
                GridAction::ResizePane {
                    tab_id,
                    pane_id,
                    other_pane_id,
                    dir,
                    position,
                } => {
                    resize_panes(
                        &mut state,
                        id,
                        tab_id,
                        pane_id,
                        other_pane_id,
                        dir,
                        position,
                    )?;
                    target_pane = Some(pane_id);
                }
                GridAction::SwapPanes {
                    pane_id,
                    other_pane_id,
                } => {
                    let pane = usize::try_from(pane_id).map_err(|_| GridError::StaleTarget)?;
                    let other =
                        usize::try_from(other_pane_id).map_err(|_| GridError::StaleTarget)?;
                    let (si, wi) = state.locate(pane).ok_or(GridError::StaleTarget)?;
                    if state.sessions[si].id != state.desktop.clients[&id].workspace
                        || !state.panes.contains_key(&pane)
                        || !state.panes.contains_key(&other)
                        || state.locate(other) != Some((si, wi))
                    {
                        return Err(GridError::StaleTarget);
                    }
                    state
                        .swap_panes(pane, other)
                        .map_err(|_| GridError::InvalidRequest)?;
                    target_pane = Some(pane as u64);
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
                    // A confirmed kill-window may close the last pane of the whole
                    // daemon; the reply then carries no target pane.
                    let mut no_target = false;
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
                        Cmd::KillWindow { target } => {
                            // `,&` is always confirmed (see control_action). Only the
                            // target pane's own tab is reachable: an explicit
                            // `-t SESSION:IDX` in a configured binding is not a
                            // stable-ID request, so it is refused instead of resolved
                            // by name.
                            if target.is_some() {
                                return Err(GridError::InvalidRequest);
                            }
                            let workspace = state.desktop.clients[&id].workspace;
                            // A pane that already exited is not a reason to stop half
                            // way: remove every leaf of the tab. A live pane is closed; an
                            // orphan leaf (its pane is already gone from `panes`) is only
                            // unlinked, since there is no process to kill. Both count as
                            // removed, so the tab always leaves the layout completely.
                            // The invoking pane is live (validate_target), so `killed` is
                            // never 0 here; the StaleTarget guard stays as a backstop.
                            let mut killed = 0usize;
                            for victim in state.sessions[si].windows[wi].panes() {
                                if state.kill_pane(victim) || state.remove_orphan_leaf(victim) {
                                    killed += 1;
                                }
                            }
                            if killed == 0 {
                                return Err(GridError::StaleTarget);
                            }
                            // The tab is gone. Re-anchor on the same workspace, or move
                            // this viewer to the most recently used one when the
                            // workspace closed with its last tab.
                            match state
                                .sessions
                                .iter()
                                .position(|session| session.id == workspace)
                            {
                                Some(remaining) => selected = state.active_pane(remaining),
                                None => {
                                    let next = state
                                        .sessions
                                        .iter()
                                        .enumerate()
                                        .max_by_key(|(_, session)| (session.last_used, session.id))
                                        .map(|(index, _)| index);
                                    match next {
                                        Some(index) => {
                                            let workspace = state.sessions[index].id;
                                            selected = state.active_pane(index);
                                            state.desktop.clients.get_mut(&id).unwrap().workspace =
                                                workspace;
                                        }
                                        // Nothing is left to show; the reply carries no
                                        // pane and the next capture resyncs the viewer.
                                        None => no_target = true,
                                    }
                                }
                            }
                        }
                        Cmd::NextAttention { backward } => {
                            // With nothing else waiting, the invoking pane stays selected and
                            // focus, zoom and layout are untouched, as the TUI's
                            // `next-attention` leaves focus alone. A stale origin never gets
                            // here: the control gate has already located it, so an error
                            // below means a real failure.
                            if let Some(next) = next_attention_target(pane, backward, &state) {
                                selected = next;
                                let (target_si, target_wi) =
                                    state.locate(selected).ok_or(GridError::StaleTarget)?;
                                let target_workspace = state.sessions[target_si].id;
                                let target = &state.sessions[target_si];
                                let changes = target.active != target_wi
                                    || target.windows[target_wi].active != selected
                                    || target.windows[target_wi].zoomed;
                                // Same sharing rules as `autofocus_jump`: this viewer
                                // always resets its prior pane and pending edge; other
                                // native viewers follow only a shared view change.
                                let affected: Vec<_> = state
                                    .desktop
                                    .autofocus_viewers(&state.sessions)
                                    .into_iter()
                                    .filter(|viewer| {
                                        viewer.id == native_viewer_id(id)
                                            || (changes && viewer.session == target_workspace)
                                    })
                                    .collect();
                                state.desktop.note_shared_jump(
                                    &affected,
                                    selected,
                                    false,
                                    Instant::now(),
                                );
                                state.sessions[target_si].windows[target_wi].zoomed = false;
                                if !state.focus_pane(selected) {
                                    return Err(GridError::StaleTarget);
                                }
                                state.desktop.clients.get_mut(&id).unwrap().workspace =
                                    target_workspace;
                            }
                        }
                        Cmd::SourceFile(path) => {
                            // The private daemon config, or one explicitly named file; a
                            // configured binding is server-owned, and an explicit path
                            // is validated against the protected original-Crew roots
                            // inside `reload_config`.
                            if state.reload_config(path.as_deref()).is_err() {
                                // A failing config `commands` list can leave the new
                                // bindings applied before the error: republish so native
                                // viewers never keep stale controls or prefix.
                                state.mark_dirty();
                                state.desktop.invalidate();
                                return Err(GridError::InvalidRequest);
                            }
                            // Bindings, prefix and labels may all have changed: the frame
                            // and the Controls model are republished below.
                            selected = state.active_pane(si);
                        }
                        Cmd::SwitchClient { next } => {
                            // Maps onto the client's own workspace selection: only the
                            // invoking viewer moves.
                            let current_workspace = state.desktop.clients[&id].workspace;
                            if let Some(current) = state
                                .sessions
                                .iter()
                                .position(|session| session.id == current_workspace)
                            {
                                let count = state.sessions.len();
                                if count > 1 {
                                    let index = if next {
                                        (current + 1) % count
                                    } else {
                                        (current + count - 1) % count
                                    };
                                    // Only this viewer's own workspace changes: unlike the
                                    // `select_workspace` message it neither repoints shared
                                    // TUI/native views nor touches the MRU order.
                                    state.desktop.clients.get_mut(&id).unwrap().workspace =
                                        state.sessions[index].id;
                                    selected = state.active_pane(index);
                                }
                            }
                        }
                        _ => return Err(GridError::InvalidRequest),
                    }
                    if !no_target && selected != pane {
                        state.desktop.clients.get_mut(&id).unwrap().focus.prior = Some(pane);
                    }
                    if !no_target {
                        target_pane = Some(selected as u64);
                    }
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

/// After a pane closed, keep the viewer on its workspace, or move it to the most
/// recently used one when the workspace closed with its last pane. `None` means
/// nothing is left to show; the next capture resyncs the viewer.
fn retarget_after_close(state: &mut State, id: u64, workspace: usize) -> Option<u64> {
    if let Some(remaining) = state.sessions.iter().position(|s| s.id == workspace) {
        return Some(state.active_pane(remaining) as u64);
    }
    let next = state
        .sessions
        .iter()
        .enumerate()
        .max_by_key(|(_, session)| (session.last_used, session.id))
        .map(|(index, _)| index)?;
    let workspace = state.sessions[next].id;
    state.desktop.clients.get_mut(&id)?.workspace = workspace;
    Some(state.active_pane(next) as u64)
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
/// A snapshot when the store moved past `published`. Read by each client's own worker, so
/// a full wake queue can delay an update but never lose it. Oversized content is dropped
/// rather than the children, which must stay visible.
fn subagents_update(
    shared: &Shared,
    published: Option<u64>,
    limits: &GridLimits,
) -> Option<crate::subagent::Snapshot> {
    let mut snapshot = {
        let state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if published == Some(state.subagents.revision()) {
            return None;
        }
        state
            .subagents
            .snapshot(state.events.epoch(), limits.frame_bytes as usize)
    };
    let wire = |snapshot: &crate::subagent::Snapshot| {
        ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot.clone())))
    };
    if !grid::fits_frame(&wire(&snapshot), limits.frame_bytes) {
        for child in &mut snapshot.children {
            child.content.clear();
            child.truncated = true;
        }
        if !grid::fits_frame(&wire(&snapshot), limits.frame_bytes) {
            // Unreachable above MIN_FRAME_BYTES. A write error would drop the terminal
            // connection, so a view update is skipped instead.
            crate::log!("subagent snapshot does not fit the negotiated frame; skipped");
            return None;
        }
    }
    Some(snapshot)
}

/// A client whose frames cannot hold the largest child list is told so in its welcome,
/// and keeps a working terminal connection without subagent views.
fn withhold_unfit_subagents(welcome: &mut grid::GridWelcome) {
    if welcome.limits.frame_bytes < crate::subagent::MIN_FRAME_BYTES {
        welcome.enabled_capabilities.retain(|c| c != "subagents");
    }
}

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
                    |mut welcome| {
                        withhold_unfit_subagents(&mut welcome);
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
    let welcome_subagents = welcome
        .enabled_capabilities
        .iter()
        .any(|c| c == "subagents");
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
    let wants_subagents = welcome_subagents;
    let mut published_subagents = None;
    'connection: loop {
        if closed.load(Ordering::Acquire) {
            break;
        }
        if wants_subagents
            && let Some(snapshot) = subagents_update(&shared, published_subagents, &limits)
        {
            let revision = snapshot.revision;
            if pending.is_none() {
                connection.arm(Some(Instant::now() + ACK_TIMEOUT));
            }
            if connection
                .write(GridServerMessage::Subagents(snapshot), limits.frame_bytes)
                .is_err()
            {
                break;
            }
            if pending.is_none() {
                connection.arm(None);
            }
            published_subagents = Some(revision);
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
            Wake::Clipboard(copy) => {
                if connection
                    .write(GridServerMessage::Clipboard(*copy), limits.frame_bytes)
                    .is_err()
                {
                    break;
                }
            }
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
        // Only the two documented refusals remain unavailable: the prefix bindings
        // named in docs/team/crewdesk/compat/brief.md are native now.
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
        assert_eq!(unsupported, [":", "R"].into_iter().collect());
        let renamed: std::collections::BTreeMap<_, _> = model
            .bindings
            .iter()
            .filter_map(|binding| match binding.control.action {
                GridControlAction::Rename { target } => Some((binding.key.as_str(), target)),
                _ => None,
            })
            .collect();
        assert_eq!(
            renamed,
            [(',', RenameTarget::Window), ('$', RenameTarget::Session)]
                .into_iter()
                .map(|(key, target)| {
                    let key = match key {
                        ',' => ",",
                        _ => "$",
                    };
                    (key, target)
                })
                .collect::<std::collections::BTreeMap<&str, _>>()
        );
        for key in ["Tab", "BTab", "a", "(", ")", "&", "r"] {
            let binding = model
                .bindings
                .iter()
                .find(|binding| binding.key == key)
                .unwrap_or_else(|| panic!("missing binding {key}"));
            assert_eq!(binding.control.action, expected_control(key), "{key}");
        }
        assert_eq!(
            model
                .bindings
                .iter()
                .find(|binding| binding.key == "?")
                .unwrap()
                .control
                .action,
            GridControlAction::ListKeys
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
        // Aurora binds n to the now-native next-attention; b stays unsupported.
        assert!(
            aurora
                .bindings
                .iter()
                .any(|binding| binding.key == "n"
                    && binding.control.action == GridControlAction::Core)
        );
        assert!(aurora.bindings.iter().any(|binding| binding.key == "b"
            && matches!(
                binding.control.action,
                GridControlAction::Unavailable { .. }
            )));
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

    /// The complete default-binding mapping table the GUI overlay renders. Every
    /// entry is asserted by equality, so a silently broadened `Core` cannot pass.
    fn expected_control(key: &str) -> GridControlAction {
        match key {
            "," => GridControlAction::Rename {
                target: RenameTarget::Window,
            },
            "$" => GridControlAction::Rename {
                target: RenameTarget::Session,
            },
            "?" => GridControlAction::ListKeys,
            ":" => GridControlAction::Unavailable {
                reason: "CrewDesk does not accept arbitrary commands".into(),
            },
            "R" => GridControlAction::Unavailable {
                reason: "Use the Recent sidebar to resume a session".into(),
            },
            "[" => GridControlAction::Copy { page_up: false },
            "PageUp" => GridControlAction::Copy { page_up: true },
            "s" | "g" => GridControlAction::Choose {
                windows_only: false,
            },
            "w" => GridControlAction::Choose { windows_only: true },
            "b" => GridControlAction::ToggleSidebar,
            "d" => GridControlAction::Detach,
            _ => GridControlAction::Core,
        }
    }

    #[test]
    fn default_prefix_bindings_map_to_their_native_actions() {
        for (key, line) in crate::commands::DEFAULT_BINDINGS {
            let (action, confirmation, command) = control_action(line);
            assert_eq!(action, expected_control(key), "action for {key:?}");
            // Only the two confirm-before bindings and the always-confirmed
            // kill-window ask first; everything new asks for nothing.
            assert_eq!(
                confirmation,
                matches!(*key, "x" | "&"),
                "confirmation for {key:?}"
            );
            assert!(command.is_some(), "parse of {line:?} must be kept");
        }
        // The brief's two refusals keep their exact reasons.
        assert_eq!(
            control_action("command-prompt").0,
            GridControlAction::Unavailable {
                reason: "CrewDesk does not accept arbitrary commands".into()
            }
        );
        assert_eq!(
            control_action("resume-pane").0,
            GridControlAction::Unavailable {
                reason: "Use the Recent sidebar to resume a session".into()
            }
        );
        // rename-window/-session and list-keys are GUI-local, never Core.
        assert_eq!(
            control_action("rename-window").0,
            GridControlAction::Rename {
                target: RenameTarget::Window
            }
        );
        assert_eq!(
            control_action("rename-session").0,
            GridControlAction::Rename {
                target: RenameTarget::Session
            }
        );
        assert_eq!(control_action("list-keys").0, GridControlAction::ListKeys);
        // kill-window requires confirmation with or without its own wrapper.
        for line in ["kill-window", "confirm-before kill-window"] {
            let (action, confirmed, _) = control_action(line);
            assert_eq!(action, GridControlAction::Core, "{line}");
            assert!(confirmed, "{line} must be confirmed");
        }
        // The new Core bindings ask for no confirmation at all.
        for (key, line) in [
            ("Tab", "next-attention"),
            ("BTab", "next-attention -p"),
            ("a", "next-attention"),
            ("(", "switch-client -p"),
            (")", "switch-client -n"),
            ("r", "source-file"),
        ] {
            let (action, confirmed, _) = control_action(line);
            assert_eq!(action, expected_control(key), "{key}");
            assert!(!confirmed, "{key} needs no confirmation");
        }
        // An unknown configured command stays unavailable and keeps no command.
        let (unknown, confirmed, command) = control_action("definitely-not-a-command");
        assert_eq!(
            unknown,
            GridControlAction::Unavailable {
                reason: "Configured command is invalid".into()
            }
        );
        assert!(!confirmed);
        assert!(command.is_none());
    }

    #[test]
    fn pane_resize_is_capability_scoped_validated_and_uses_existing_pty_path() {
        use crate::layout::{Dir, Node};
        use std::sync::atomic::Ordering;
        let (mut state, input, counts) = super::super::arrangements::tests::mock_pane_state();
        let window = &mut state.sessions[0].windows[0];
        window.zoomed = false;
        window.layout = Node::Leaf(9);
        window.layout.split_with(9, 3, Dir::H, 0.5);
        window.layout.split_with(3, 7, Dir::V, 0.5);
        let tab_id = window.id as u64;
        state
            .desktop
            .native
            .insert(1, Viewport { cols: 81, rows: 41 });
        state.desktop.clients.insert(1, subscription(&[]));
        state.relayout(0);
        let initial_layout = state.sessions[0].windows[0].layout.clone();
        let initial_focus = state.sessions[0].windows[0].active;
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        let resize = |tab_id, pane_id, other_pane_id, dir, position| GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch.clone(),
            action: GridAction::ResizePane {
                tab_id,
                pane_id,
                other_pane_id,
                dir,
                position,
            },
        };
        assert_eq!(
            action(&shared, 1, resize(tab_id, 9, 3, Dir::H, Some(56.5))),
            Err(GridError::UnsupportedCapability)
        );
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .capabilities
            .push("pane_resize".into());
        let mut wrong_epoch = resize(tab_id, 9, 3, Dir::H, Some(56.5));
        if let GridClientMessage::Action { daemon_epoch, .. } = &mut wrong_epoch {
            daemon_epoch.push_str("-stale");
        }
        assert_eq!(action(&shared, 1, wrong_epoch), Err(GridError::WrongEpoch));
        assert_eq!(
            shared.lock().unwrap().sessions[0].windows[0].layout,
            initial_layout
        );
        for (tab, a, b, dir, p, error) in [
            (tab_id, 99, 3, Dir::H, Some(20.0), GridError::StaleTarget),
            (tab_id, 9, 99, Dir::H, None, GridError::StaleTarget),
            (9999, 9, 3, Dir::H, None, GridError::StaleTarget),
            (
                tab_id,
                9,
                3,
                Dir::H,
                Some(f32::NAN),
                GridError::InvalidRequest,
            ),
            (
                tab_id,
                9,
                3,
                Dir::H,
                Some(f32::INFINITY),
                GridError::InvalidRequest,
            ),
            (
                tab_id,
                9,
                3,
                Dir::H,
                Some(f32::NEG_INFINITY),
                GridError::InvalidRequest,
            ),
            (tab_id, 9, 3, Dir::H, Some(-1.0), GridError::InvalidRequest),
            (tab_id, 9, 3, Dir::H, Some(82.0), GridError::InvalidRequest),
            (tab_id, 9, 9, Dir::H, None, GridError::InvalidRequest),
            (tab_id, 3, 9, Dir::H, None, GridError::InvalidRequest),
            (tab_id, 9, 3, Dir::V, None, GridError::InvalidRequest),
        ] {
            assert_eq!(action(&shared, 1, resize(tab, a, b, dir, p)), Err(error));
            assert_eq!(
                shared.lock().unwrap().sessions[0].windows[0].layout,
                initial_layout
            );
        }
        {
            let mut state = shared.lock().unwrap();
            state.desktop.clients.get_mut(&1).unwrap().workspace = 99;
        }
        assert_eq!(
            action(&shared, 1, resize(tab_id, 9, 3, Dir::H, None)),
            Err(GridError::StaleTarget)
        );
        {
            let mut state = shared.lock().unwrap();
            state.desktop.clients.get_mut(&1).unwrap().workspace = 1;
            let mut other_tab = crate::server::test_session("other", 81, 41, 42)
                .windows
                .remove(0);
            other_tab.id = 2;
            state.sessions[0].windows.push(other_tab);
            state.sessions[0].active = 1;
        }
        assert_eq!(
            action(&shared, 1, resize(tab_id, 9, 3, Dir::H, None)),
            Err(GridError::StaleTarget)
        );
        {
            let mut state = shared.lock().unwrap();
            state.sessions[0].active = 0;
            assert!(state.sessions[0].windows.pop().is_some());
            assert_eq!(state.sessions[0].windows[0].layout, initial_layout);
            state.sessions[0].windows[0].zoomed = true;
        }
        assert_eq!(
            action(&shared, 1, resize(tab_id, 9, 3, Dir::H, None)),
            Err(GridError::InvalidRequest)
        );
        shared.lock().unwrap().sessions[0].windows[0].zoomed = false;
        assert!(action(&shared, 1, resize(tab_id, 9, 7, Dir::H, Some(56.5))).is_ok());
        {
            let state = shared.lock().unwrap();
            assert_eq!(state.panes[&9].rect.w, 56);
            assert_eq!(state.sessions[0].windows[0].active, initial_focus);
            assert_eq!(state.sessions[0].windows[0].layout_preset, None);
            assert!(state.dirty);
        }
        let resizes: Vec<_> = counts.iter().map(|c| c.load(Ordering::SeqCst)).collect();
        assert!(action(&shared, 1, resize(tab_id, 9, 7, Dir::H, Some(56.5))).is_ok());
        assert_eq!(
            counts
                .iter()
                .map(|c| c.load(Ordering::SeqCst))
                .collect::<Vec<_>>(),
            resizes,
            "identical position must not resize PTYs again"
        );
        assert!(action(&shared, 1, resize(tab_id, 3, 7, Dir::V, Some(12.5))).is_ok());
        assert_eq!(shared.lock().unwrap().panes[&3].rect.h, 12);
        assert!(action(&shared, 1, resize(tab_id, 9, 7, Dir::H, None)).is_ok());
        let state = shared.lock().unwrap();
        assert!(
            matches!(&state.sessions[0].windows[0].layout, Node::Split { ratio, .. } if *ratio == 0.5)
        );
        assert_eq!(
            input.load(Ordering::SeqCst),
            0,
            "resizing never types in the terminal"
        );
    }

    #[test]
    fn pane_resize_roundtrips_through_existing_snapshot_and_rebuild() {
        use crate::layout::{Dir, Node};
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let window = &mut state.sessions[0].windows[0];
        window.zoomed = false;
        window.layout = Node::Leaf(9);
        window.layout.split_with(9, 3, Dir::H, 0.5);
        window.layout.split_with(3, 7, Dir::V, 0.5);
        let original = window.layout.clone();
        let tab_id = window.id as u64;
        state
            .desktop
            .native
            .insert(1, Viewport { cols: 81, rows: 41 });
        state
            .desktop
            .clients
            .insert(1, subscription(&["pane_resize"]));
        state.relayout(0);
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        for (request_id, pane_id, other_pane_id, dir, position) in
            [(1, 9, 3, Dir::H, 56.5), (2, 3, 7, Dir::V, 12.5)]
        {
            action(
                &shared,
                1,
                GridClientMessage::Action {
                    request_id,
                    daemon_epoch: epoch.clone(),
                    action: GridAction::ResizePane {
                        tab_id,
                        pane_id,
                        other_pane_id,
                        dir,
                        position: Some(position),
                    },
                },
            )
            .unwrap();
        }
        let state = shared.lock().unwrap();
        let expected = &state.sessions[0].windows[0].layout;
        assert_ne!(
            expected, &original,
            "the action must change the split ratios"
        );
        let mut pane_ids = Vec::new();
        expected.leaves(&mut pane_ids);
        let restored = crate::persist::test_rebuild_snapshot(&state, pane_ids).unwrap();
        assert_eq!(&restored, expected);
    }

    /// Closing and moving panes: explicit capabilities, confirmation, stable-ID scoping.
    #[test]
    fn close_and_swap_panes_are_confirmed_scoped_and_typed() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        state.desktop.clients.insert(1, subscription(&[]));
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        let send = |action_value: GridAction| GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch.clone(),
            action: action_value,
        };
        let close = |pane_id, confirmed| send(GridAction::ClosePane { pane_id, confirmed });
        let swap = |pane_id, other_pane_id| {
            send(GridAction::SwapPanes {
                pane_id,
                other_pane_id,
            })
        };
        assert_eq!(
            action(&shared, 1, close(3, true)),
            Err(GridError::UnsupportedCapability)
        );
        assert_eq!(
            action(&shared, 1, swap(9, 3)),
            Err(GridError::UnsupportedCapability)
        );
        {
            let mut state = shared.lock().unwrap();
            let caps = &mut state.desktop.clients.get_mut(&1).unwrap().capabilities;
            caps.push("close_pane".into());
            caps.push("move_pane".into());
        }
        let order = |shared: &Shared| shared.lock().unwrap().sessions[0].windows[0].panes();
        assert_eq!(order(&shared), vec![9, 3, 7]);

        // Swap moves occupants; unknown and self targets are refused.
        assert!(action(&shared, 1, swap(9, 7)).is_ok());
        assert_eq!(order(&shared), vec![7, 3, 9]);
        assert_eq!(action(&shared, 1, swap(9, 42)), Err(GridError::StaleTarget));
        assert!(action(&shared, 1, swap(3, 3)).is_ok());
        assert_eq!(order(&shared), vec![7, 3, 9]);

        // Close needs explicit confirmation and an existing pane.
        assert_eq!(
            action(&shared, 1, close(3, false)),
            Err(GridError::InvalidRequest)
        );
        assert!(shared.lock().unwrap().panes.contains_key(&3));
        assert_eq!(
            action(&shared, 1, close(42, true)),
            Err(GridError::StaleTarget)
        );
        assert!(action(&shared, 1, close(3, true)).is_ok());
        assert!(!shared.lock().unwrap().panes.contains_key(&3));
        assert_eq!(order(&shared), vec![7, 9]);

        // A pane of another workspace is out of reach.
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .workspace = 99;
        assert_eq!(
            action(&shared, 1, close(7, true)),
            Err(GridError::StaleTarget)
        );
    }

    /// Closing a tab: explicit capability, confirmation, stable-ID scoping, and the same
    /// teardown as the CLI `tab close` (every pane of the tab is killed).
    #[test]
    fn close_tab_is_confirmed_scoped_and_kills_every_pane_of_the_tab() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        state.desktop.clients.insert(1, subscription(&[]));
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        let send = |action_value: GridAction| GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch.clone(),
            action: action_value,
        };
        let tab_id = {
            let state = shared.lock().unwrap();
            state.sessions[0].windows[0].id as u64
        };
        let close = |tab_id, confirmed| send(GridAction::CloseTab { tab_id, confirmed });
        assert_eq!(
            action(&shared, 1, close(tab_id, true)),
            Err(GridError::UnsupportedCapability)
        );
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .capabilities
            .push("close_tab".into());

        // Closing needs explicit confirmation and an existing tab.
        assert_eq!(
            action(&shared, 1, close(tab_id, false)),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(
            action(&shared, 1, close(9999, true)),
            Err(GridError::StaleTarget)
        );
        assert!(
            [9, 3, 7]
                .iter()
                .all(|pid| shared.lock().unwrap().panes.contains_key(pid))
        );

        // A tab of another workspace is out of reach.
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .workspace = 99;
        assert_eq!(
            action(&shared, 1, close(tab_id, true)),
            Err(GridError::StaleTarget)
        );
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .workspace = 1;

        // The confirmed close kills all three panes; the emptied workspace is removed.
        assert!(action(&shared, 1, close(tab_id, true)).is_ok());
        let state = shared.lock().unwrap();
        assert!([9, 3, 7].iter().all(|pid| !state.panes.contains_key(pid)));
        assert!(state.sessions.iter().all(|s| s.windows.is_empty()));
    }

    /// Renames: explicit capability, the protocol's own validation, stable-ID scoping
    /// and a mutation shape identical to the JSON `tab rename` / `workspace rename`.
    #[test]
    fn rename_actions_validate_names_and_resolve_stable_ids() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        state.desktop.clients.insert(1, subscription(&["rename"]));
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        let rename_tab = |tab_id: u64, name: &str| GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch.clone(),
            action: GridAction::RenameTab {
                tab_id,
                name: name.into(),
            },
        };
        let rename_ws = |workspace_id: u64, name: &str| GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch.clone(),
            action: GridAction::RenameWorkspace {
                workspace_id,
                name: name.into(),
            },
        };
        let view = |shared: &Shared| shared.lock().unwrap().desktop.view_revision;

        // The capability gate is explicit; renames never ride on "controls".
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
            action(&shared, 1, rename_tab(1, "build")),
            Err(GridError::UnsupportedCapability)
        );
        assert_eq!(
            action(&shared, 1, rename_ws(1, "build")),
            Err(GridError::UnsupportedCapability)
        );
        shared
            .lock()
            .unwrap()
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .capabilities
            .push("rename".into());

        // The daemon re-checks with the protocol validator before any mutation.
        for (name, error) in [
            ("", GridError::InvalidRequest),
            ("  pad", GridError::InvalidRequest),
            ("pad ", GridError::InvalidRequest),
            ("   ", GridError::InvalidRequest),
            ("pad\tname", GridError::InvalidRequest),
            ("\u{202e}evil", GridError::InvalidRequest),
            ("\u{2066}isolate", GridError::InvalidRequest),
            (
                "0123456789012345678901234567890123456789012345678901234567890123x",
                GridError::LimitExceeded,
            ),
        ] {
            assert_eq!(
                action(&shared, 1, rename_tab(1, name)),
                Err(error),
                "tab name {name:?}"
            );
            assert_eq!(
                action(&shared, 1, rename_ws(1, name)),
                Err(error),
                "workspace name {name:?}"
            );
        }
        // Same reserved names as the JSON `tab rename` / `workspace rename` API: an
        // ID-shaped name would be resolved as another object's stable ID.
        for name in ["t1", "t42", "name:x"] {
            assert_eq!(
                action(&shared, 1, rename_tab(1, name)),
                Err(GridError::InvalidRequest),
                "reserved tab name {name:?}"
            );
        }
        for name in ["w1", "w42", "name:x"] {
            assert_eq!(
                action(&shared, 1, rename_ws(1, name)),
                Err(GridError::InvalidRequest),
                "reserved workspace name {name:?}"
            );
        }
        {
            let state = shared.lock().unwrap();
            assert_eq!(state.sessions[0].windows[0].name, "w");
            assert_eq!(state.sessions[0].name, "private");
        }

        // Unknown stable IDs are StaleTarget, never a silent fallback by name.
        assert_eq!(
            action(&shared, 1, rename_tab(999, "build")),
            Err(GridError::StaleTarget)
        );
        assert_eq!(
            action(&shared, 1, rename_ws(999, "build")),
            Err(GridError::StaleTarget)
        );
        // Another workspace's tab or workspace is out of this client's scope.
        {
            let mut state = shared.lock().unwrap();
            let mut other = super::super::test_session("elsewhere", 40, 11, 42);
            other.id = 5;
            other.windows[0].id = 6;
            state.sessions.push(other);
        }
        assert_eq!(
            action(&shared, 1, rename_tab(6, "build")),
            Err(GridError::StaleTarget)
        );
        assert_eq!(
            action(&shared, 1, rename_ws(5, "build")),
            Err(GridError::StaleTarget)
        );

        // A valid tab rename sets the API's fields and republishes the metadata.
        let before = view(&shared);
        let GridServerMessage::Reply(response) =
            action(&shared, 1, rename_tab(1, "build")).unwrap()
        else {
            panic!("expected reply");
        };
        assert_eq!(response.status, DeliveryStatus::Delivered);
        assert_eq!(
            response.pane_id,
            Some(9),
            "the renamed tab's active pane is reported"
        );
        assert!(view(&shared) > before, "metadata must be republished");
        {
            let state = shared.lock().unwrap();
            let window = &state.sessions[0].windows[0];
            assert_eq!(window.name, "build");
            assert!(window.manual_name, "a manual rename stops auto-naming");
            assert_eq!(state.sessions[0].name, "private");
            assert!(state.dirty);
        }

        // A valid workspace rename re-points attached clients and keeps stable IDs.
        let GridServerMessage::Reply(response) =
            action(&shared, 1, rename_ws(1, "renamed")).unwrap()
        else {
            panic!("expected reply");
        };
        assert_eq!(response.workspace_id, Some(1));
        {
            let state = shared.lock().unwrap();
            assert_eq!(state.sessions[0].name, "renamed");
            assert_eq!(state.sessions[0].id, 1, "the stable ID survives");
            assert_eq!(state.sessions[0].windows[0].name, "build");
            assert_eq!(state.sessions[0].windows[0].id, 1);
        }

        // Duplicate names stay refused, exactly as the JSON API refuses them.
        {
            let mut state = shared.lock().unwrap();
            let mut second = crate::server::model::Window {
                id: 77,
                name: "second".into(),
                manual_name: true,
                layout: crate::layout::Node::Leaf(55),
                active: 55,
                zoomed: false,
                layout_preset: None,
            };
            second.name = "second".into();
            state.sessions[0].windows.push(second);
        }
        assert_eq!(
            action(&shared, 1, rename_tab(77, "build")),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(
            action(&shared, 1, rename_tab(1, "second")),
            Err(GridError::InvalidRequest)
        );
        // Renaming to the current name is a no-op, not a duplicate error.
        assert!(action(&shared, 1, rename_ws(1, "renamed")).is_ok());
        assert!(action(&shared, 1, rename_tab(1, "build")).is_ok());
    }

    #[test]
    fn kill_window_control_requires_confirmation_and_closes_the_whole_tab() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let binding = model
            .bindings
            .iter()
            .find(|binding| binding.key == "&")
            .expect("the kill-window binding is published");
        assert_eq!(
            binding.control.action,
            GridControlAction::Core,
            "kill-window is a Core action"
        );
        assert!(
            binding.control.confirmation,
            "kill-window is always confirmed"
        );
        let id = binding.control.id.clone();
        let revision = model.revision;
        let shared = Arc::new(Mutex::new(state));
        let invoke = |confirmed, input_seq| GridClientMessage::Action {
            request_id: input_seq,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: id.clone(),
                pane_id: 9,
                confirmed,
                input_seq,
            },
        };
        // Unconfirmed is refused before a single pane is touched.
        assert_eq!(
            action(&shared, 1, invoke(false, 1)),
            Err(GridError::InvalidRequest)
        );
        assert_eq!(shared.lock().unwrap().panes.len(), 3);
        // Confirmed: every pane of the target tab closes, not only the active one.
        let response = action(&shared, 1, invoke(true, 2)).unwrap();
        assert!(matches!(
            response,
            GridServerMessage::Reply(GridReply {
                status: DeliveryStatus::Delivered,
                ..
            })
        ));
        let state = shared.lock().unwrap();
        assert!(state.panes.is_empty(), "the whole tab's panes are gone");
        assert!(
            state.sessions.is_empty(),
            "closing the last tab closes its workspace"
        );
        assert!(state.dirty);
    }

    fn report_attention(state: &mut super::super::State, panes: &[(usize, crate::api::Status)]) {
        for (pane, status) in panes {
            let info = state.panes.get_mut(pane).unwrap();
            info.agent = Some(crate::api::AgentInfo {
                instance: 1,
                source: "test".into(),
                agent: "test".into(),
                state: *status,
                message: None,
                seq: None,
                name: None,
                resume: vec![],
            });
            info.attention = *status == crate::api::Status::Blocked;
        }
    }

    #[test]
    fn next_status_capture_includes_hidden_tab_states_and_cli_attention() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        state.sessions[0].windows[0].layout =
            crate::layout::Preset::EvenVertical.build(&[9, 3]).unwrap();
        state.sessions[0].windows.push(crate::server::Window {
            id: 2,
            name: "hidden".into(),
            manual_name: true,
            layout: crate::layout::Node::Leaf(7),
            active: 7,
            zoomed: false,
            layout_preset: None,
        });
        report_attention(
            &mut state,
            &[
                (3, crate::api::Status::Blocked),
                (7, crate::api::Status::Done),
            ],
        );
        state.desktop.clients.insert(1, subscription(&["controls"]));
        let shared = Arc::new(Mutex::new(state));
        let capture = capture(&shared, 1).unwrap();
        assert_eq!(
            capture.frame.pane_metadata.len(),
            1,
            "zoomed transcript stays bounded"
        );
        assert_eq!(
            capture
                .frame
                .tabs
                .iter()
                .find(|t| t.tab_id == 1)
                .unwrap()
                .state,
            Some(PaneState::Blocked)
        );
        assert_eq!(
            capture
                .frame
                .tabs
                .iter()
                .find(|t| t.tab_id == 2)
                .unwrap()
                .state,
            Some(PaneState::Done)
        );
        let model = capture.controls.unwrap();
        let id = model
            .next_attention
            .as_deref()
            .expect("configured next-attention");
        assert_eq!(model.control(id).unwrap().action, GridControlAction::Core);
        assert!(!model.control(id).unwrap().confirmation);
        let state = shared.lock().unwrap();
        assert_eq!(
            crate::api::pane_json(&state, 3).unwrap()["status"],
            "blocked"
        );
        assert_eq!(crate::api::pane_json(&state, 7).unwrap()["status"], "done");
    }

    #[test]
    fn next_attention_prefers_blocked_over_done_in_both_directions() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        // Pane 9 is active; the tab order around it is [9, 3, 7].
        report_attention(
            &mut state,
            &[
                (9, crate::api::Status::Idle),
                (3, crate::api::Status::Done),
                (7, crate::api::Status::Blocked),
            ],
        );
        assert_eq!(next_attention_target(9, false, &state), Some(7));
        assert_eq!(next_attention_target(9, true, &state), Some(7));
        // Blocked outranks Done regardless of distance or direction, as in the TUI.
        report_attention(
            &mut state,
            &[
                (9, crate::api::Status::Idle),
                (3, crate::api::Status::Blocked),
                (7, crate::api::Status::Done),
            ],
        );
        assert_eq!(next_attention_target(9, false, &state), Some(3));
        assert_eq!(next_attention_target(9, true, &state), Some(3));
        // With only Done left, Done is the next stop in both directions.
        report_attention(&mut state, &[(3, crate::api::Status::Idle)]);
        assert_eq!(next_attention_target(9, false, &state), Some(7));
        assert_eq!(next_attention_target(9, true, &state), Some(7));
        // The origin is never returned; a quiet daemon has no target.
        report_attention(&mut state, &[(7, crate::api::Status::Idle)]);
        assert_eq!(next_attention_target(9, false, &state), None);
        assert_eq!(next_attention_target(9, true, &state), None);
        // An unknown origin has no ring position and still yields the first
        // attention pane in list order, exactly like `pick_attention(None)`.
        report_attention(&mut state, &[(3, crate::api::Status::Blocked)]);
        assert_eq!(next_attention_target(12345, false, &state), Some(3));
        assert_eq!(next_attention_target(12345, true, &state), Some(3));
    }

    #[test]
    fn next_attention_control_moves_focus_inside_the_invoking_workspace() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        state.sessions[0].windows[0].zoomed = true;
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        report_attention(
            &mut state,
            &[
                (3, crate::api::Status::Done),
                (7, crate::api::Status::Blocked),
            ],
        );
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let revision = model.revision;
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "BTab")
            .expect("next-attention -p is published")
            .control
            .id
            .clone();
        let shared = Arc::new(Mutex::new(state));
        let response = action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id: 1,
                daemon_epoch: epoch,
                action: GridAction::InvokeControl {
                    revision,
                    id,
                    pane_id: 9,
                    confirmed: false,
                    input_seq: 1,
                },
            },
        )
        .unwrap();
        let GridServerMessage::Reply(response) = response else {
            panic!("expected reply");
        };
        assert_eq!(response.workspace_id, Some(1));
        assert_eq!(response.pane_id, Some(7), "the Blocked pane wins");
        let state = shared.lock().unwrap();
        assert_eq!(state.sessions[0].windows[0].active, 7);
        assert!(
            !state.sessions[0].windows[0].zoomed,
            "an attention jump unzooms"
        );
        assert_eq!(state.desktop.clients[&1].workspace, 1);
        assert_eq!(state.desktop.clients[&1].focus.prior, Some(9));
        assert!(
            !state
                .desktop
                .clients
                .get(&1)
                .unwrap()
                .focus
                .queue
                .iter()
                .any(|edge| edge.pane == 7),
            "the answered edge is consumed, as after any shared jump"
        );
    }

    #[test]
    fn source_file_control_reloads_the_config_and_forces_a_controls_publish() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        // One explicit, absolute temporary profile: the control must never fall back
        // to this machine's real config, so no `config_path()` is ever consulted.
        let path = std::env::temp_dir().join(format!(
            "crewdesk-source-file-{}-{}.toml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(
            &path,
            "prefix = 'C-a'\ntoolbar = false\n[bind]\n'z' = 'next-layout'\n",
        )
        .unwrap();
        assert!(path.is_absolute());
        // `commands::tokenize` treats `\` as an escape even inside quotes, so the
        // binding line has to be built with the crate's own quoting helper. A
        // hand-quoted Windows path would arrive mangled and silently load defaults.
        let line = format!(
            "source-file {}",
            crate::commands::quote(&path.to_string_lossy())
        );
        let parsed = crate::commands::parse(&line).unwrap();
        assert!(
            matches!(&parsed, crate::commands::Cmd::SourceFile(Some(target)) if target == &path.to_string_lossy()),
            "the configured line must carry the exact path: {line}"
        );
        let published = controls(&state).unwrap().0;
        assert_eq!(published.prefix, "C-b", "nothing has been reloaded yet");
        let view_before = state.desktop.view_revision;
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        // A configured `source-file <path>` names one explicit profile file.
        shared.lock().unwrap().bindings.insert("r".into(), line);
        let (revision, source_id) = {
            let state = shared.lock().unwrap();
            let model = controls(&state).unwrap().0;
            assert_eq!(model.prefix, "C-b", "nothing has been reloaded yet");
            let id = model
                .bindings
                .iter()
                .find(|binding| binding.key == "r")
                .expect("the source-file binding is published")
                .control
                .id
                .clone();
            (model.revision, id)
        };
        let response = action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id: 1,
                daemon_epoch: epoch,
                action: GridAction::InvokeControl {
                    revision,
                    id: source_id,
                    pane_id: 9,
                    confirmed: false,
                    input_seq: 1,
                },
            },
        )
        .unwrap();
        assert!(matches!(
            response,
            GridServerMessage::Reply(GridReply {
                status: DeliveryStatus::Delivered,
                ..
            })
        ));
        let state = shared.lock().unwrap();
        // `reload_config` applied the file, and the frame was republished.
        assert_eq!(state.cfg.prefix, "C-a");
        assert!(!state.cfg.toolbar);
        assert_eq!(state.bindings, state.cfg.bindings().0);
        assert_eq!(
            state.bindings.get("z").map(String::as_str),
            Some("next-layout")
        );
        let republished = controls(&state).unwrap().0;
        assert_eq!(
            republished.prefix, "C-a",
            "the controls carry the new prefix"
        );
        assert_ne!(republished.revision, revision);
        assert!(!republished.toolbar_visible);
        assert!(state.desktop.view_revision > view_before);
        assert!(state.dirty);
        assert_eq!(state.panes.len(), 3, "a reload spawns and kills nothing");
        assert_eq!(state.sessions.len(), 1);
        drop(state);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn switch_client_controls_are_core_and_wrap_between_workspaces() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        // Two workspaces, the minimum `switch-client` needs. The second one takes over
        // the mock's real pane 7 so the wrap can go through the full message path.
        state.sessions[0].windows[0].layout =
            crate::layout::Preset::EvenVertical.build(&[9, 3]).unwrap();
        let mut other = super::super::test_session("second", 40, 11, 7);
        other.id = 2;
        other.windows[0].id = 2;
        state.sessions.push(other);
        let size = state.panes[&7].parser.screen().size();
        state.desktop.pane_changed(7, size, false, false);
        let version7 = state.desktop.panes[&7];
        state
            .desktop
            .clients
            .get_mut(&1)
            .unwrap()
            .acknowledged
            .insert(7, version7);
        // A second native viewer parked on the most recently used workspace (the
        // shared view the `select_workspace` message would repoint) must never be
        // dragged along when the invoker switches away from it.
        state.sessions[1].last_used = Instant::now() + std::time::Duration::from_secs(60);
        let mut bystander = subscription(&["controls"]);
        bystander.acknowledged.insert(7, version7);
        bystander.workspace = 2;
        state.desktop.clients.insert(2, bystander);
        let bystander_workspace = state.desktop.clients[&2].workspace;
        let model = controls(&state).unwrap().0;
        for key in ["(", ")"] {
            let binding = model
                .bindings
                .iter()
                .find(|binding| binding.key == key)
                .unwrap_or_else(|| panic!("missing {key}"));
            assert_eq!(binding.control.action, GridControlAction::Core);
            assert!(!binding.control.confirmation);
        }
        let revision = model.revision;
        let next = model
            .bindings
            .iter()
            .find(|binding| binding.key == ")")
            .unwrap()
            .control
            .id
            .clone();
        let previous = model
            .bindings
            .iter()
            .find(|binding| binding.key == "(")
            .unwrap()
            .control
            .id
            .clone();
        assert_ne!(previous, next, "the two directions are distinct controls");
        let epoch = state.events.epoch().to_owned();
        let shared = Arc::new(Mutex::new(state));
        let invoke = |id: &str, input_seq| GridClientMessage::Action {
            request_id: input_seq,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: id.into(),
                pane_id: 9,
                confirmed: false,
                input_seq,
            },
        };
        // `)` moves forward to the next workspace and repoints the invoking viewer.
        action(&shared, 1, invoke(&next, 1)).unwrap();
        {
            let state = shared.lock().unwrap();
            assert_eq!(
                state.desktop.clients[&1].workspace, 2,
                "switch-client repoints the invoking viewer"
            );
            assert_eq!(state.sessions[1].windows[0].active, 7);
            assert_eq!(state.sessions[0].name, "private");
            assert_eq!(state.sessions[1].name, "second");
        }
        // The viewer now looks at workspace 2, so its old pane 9 is out of scope:
        // switch-client never acts on a pane of a workspace it left.
        let revision = controls(&shared.lock().unwrap()).unwrap().0.revision;
        let stale = GridClientMessage::Action {
            request_id: 2,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: next.clone(),
                pane_id: 9,
                confirmed: false,
                input_seq: 2,
            },
        };
        assert_eq!(action(&shared, 1, stale), Err(GridError::StaleTarget));
        assert_eq!(shared.lock().unwrap().desktop.clients[&1].workspace, 2);
        // `(` from workspace 2 wraps back to the first workspace through the real
        // control path, invoked on the viewer's pane in workspace 2.
        let revision = controls(&shared.lock().unwrap()).unwrap().0.revision;
        let wrap = GridClientMessage::Action {
            request_id: 3,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: previous.clone(),
                pane_id: 7,
                confirmed: false,
                input_seq: 3,
            },
        };
        action(&shared, 1, wrap).unwrap();
        {
            let state = shared.lock().unwrap();
            assert_eq!(
                state.desktop.clients[&1].workspace, 1,
                "switch-client -p wraps to the previous workspace"
            );
            assert_eq!(
                state.desktop.clients[&2].workspace, bystander_workspace,
                "only the invoking viewer moves"
            );
            assert!(
                state.sessions[1].windows[0].panes().contains(&7),
                "no pane was moved or closed"
            );
            assert_eq!(state.panes.len(), 3, "switching never spawns or kills");
        }
    }

    /// `kill-window -t` names a tab by session and index, which stable IDs cannot address.
    /// It stays Unavailable, and invoking it is refused before any pane is closed.
    #[test]
    fn kill_window_with_explicit_target_is_unavailable_and_kills_nothing() {
        let (action_kind, confirmed, command) = control_action("kill-window -t private:0");
        assert_eq!(
            action_kind,
            GridControlAction::Unavailable {
                reason: "kill-window with an explicit target is unavailable in CrewDesk".into()
            }
        );
        assert!(confirmed, "kill-window is always confirmed");
        assert!(matches!(
            command,
            Some(crate::commands::Cmd::KillWindow { target: Some(_) })
        ));
        assert_eq!(control_action("kill-window").0, GridControlAction::Core);

        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        state
            .bindings
            .insert("Q".into(), "kill-window -t private:0".into());
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let binding = model
            .bindings
            .iter()
            .find(|binding| binding.key == "Q")
            .expect("the explicit kill-window binding is published");
        assert!(matches!(
            binding.control.action,
            GridControlAction::Unavailable { .. }
        ));
        let id = binding.control.id.clone();
        let revision = model.revision;
        let shared = Arc::new(Mutex::new(state));
        for (input_seq, confirmed) in [(1, false), (2, true)] {
            let message = GridClientMessage::Action {
                request_id: input_seq,
                daemon_epoch: epoch.clone(),
                action: GridAction::InvokeControl {
                    revision,
                    id: id.clone(),
                    pane_id: 9,
                    confirmed,
                    input_seq,
                },
            };
            assert_eq!(
                action(&shared, 1, message),
                Err(GridError::InvalidRequest),
                "confirmed={confirmed}"
            );
        }
        let state = shared.lock().unwrap();
        assert_eq!(state.panes.len(), 3, "no pane was closed");
        assert_eq!(state.sessions.len(), 1, "no tab or workspace was closed");
        assert_eq!(state.sessions[0].windows[0].panes().len(), 3);
    }

    /// A layout leaf whose pane is already gone from `panes` is an orphan. The orphan
    /// must leave with the tab, or killing the live panes never finishes the tab.
    #[test]
    fn kill_window_removes_orphaned_leaves_with_the_live_tab() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        // The orphan (3) sits first in layout order, before the live invoking pane (9).
        state.sessions[0].windows[0].layout = crate::layout::Preset::EvenVertical
            .build(&[3, 9, 7])
            .unwrap();
        let size = state.panes[&3].parser.screen().size();
        state.desktop.pane_changed(3, size, false, false);
        let orphan_version = state.desktop.panes[&3];
        state.panes.remove(&3);
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        client.acknowledged.insert(3, orphan_version);
        state.desktop.clients.insert(1, client);
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "&")
            .expect("the kill-window binding is published")
            .control
            .id
            .clone();
        let revision = model.revision;
        let shared = Arc::new(Mutex::new(state));
        let response = action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id: 1,
                daemon_epoch: epoch,
                action: GridAction::InvokeControl {
                    revision,
                    id,
                    pane_id: 9,
                    confirmed: true,
                    input_seq: 1,
                },
            },
        )
        .unwrap();
        assert!(matches!(
            response,
            GridServerMessage::Reply(GridReply {
                status: DeliveryStatus::Delivered,
                ..
            })
        ));
        let state = shared.lock().unwrap();
        assert!(state.panes.is_empty(), "both live panes are closed");
        assert!(
            state.sessions.is_empty(),
            "the orphan leaf must not keep its tab or workspace alive"
        );
        assert!(
            !state.desktop.panes.contains_key(&3),
            "the orphan's grid state is dropped"
        );
        assert!(!state.desktop.clients[&1].acknowledged.contains_key(&3));
    }

    /// `next-attention` with nothing waiting is a successful no-op. The invoking pane
    /// stays selected, and focus, zoom, workspace and layout are left as they were.
    #[test]
    fn next_attention_with_nothing_to_attend_keeps_the_pane_and_changes_no_state() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        // Every pane is idle, so there is no Blocked or Done pane to jump to.
        report_attention(
            &mut state,
            &[
                (9, crate::api::Status::Idle),
                (3, crate::api::Status::Idle),
                (7, crate::api::Status::Idle),
            ],
        );
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let revision = model.revision;
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "Tab")
            .expect("next-attention is published")
            .control
            .id
            .clone();
        let shared = Arc::new(Mutex::new(state));
        let response = action(
            &shared,
            1,
            GridClientMessage::Action {
                request_id: 1,
                daemon_epoch: epoch,
                action: GridAction::InvokeControl {
                    revision,
                    id,
                    pane_id: 9,
                    confirmed: false,
                    input_seq: 1,
                },
            },
        )
        .unwrap();
        let GridServerMessage::Reply(response) = response else {
            panic!("expected reply");
        };
        assert_eq!(response.status, DeliveryStatus::Delivered);
        assert_eq!(
            response.pane_id,
            Some(9),
            "the invoking pane stays selected"
        );
        assert_eq!(response.workspace_id, Some(1));
        let state = shared.lock().unwrap();
        let window = &state.sessions[0].windows[0];
        assert_eq!(window.active, 9);
        assert!(window.zoomed, "nothing jumped, so nothing unzoomed");
        assert_eq!(window.panes(), vec![9, 3, 7]);
        assert_eq!(state.desktop.clients[&1].focus.prior, None);
        assert_eq!(state.desktop.clients[&1].workspace, 1);
        // The shared post-action republish still runs (dirty and invalidate), as for
        // every accepted control; the checks above are the selection and layout state.
        assert_eq!(state.panes.len(), 3);
    }

    /// The no-op above must not mask staleness: a pane that has left its tab's layout is
    /// still refused as StaleTarget, whether or not some other pane needs attention.
    #[test]
    fn next_attention_from_a_stale_pane_is_still_stale_target() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        // Pane 9 stays in `panes` but leaves the layout, so it is stale.
        state.sessions[0].windows[0].layout =
            crate::layout::Preset::EvenVertical.build(&[3, 7]).unwrap();
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let revision = model.revision;
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "Tab")
            .expect("next-attention is published")
            .control
            .id
            .clone();
        let shared = Arc::new(Mutex::new(state));
        let invoke = |input_seq| GridClientMessage::Action {
            request_id: input_seq,
            daemon_epoch: epoch.clone(),
            action: GridAction::InvokeControl {
                revision,
                id: id.clone(),
                pane_id: 9,
                confirmed: false,
                input_seq,
            },
        };
        // With a Blocked pane present and with nothing to attend, the stale origin errors.
        report_attention(
            &mut shared.lock().unwrap(),
            &[(3, crate::api::Status::Blocked)],
        );
        assert_eq!(action(&shared, 1, invoke(1)), Err(GridError::StaleTarget));
        report_attention(
            &mut shared.lock().unwrap(),
            &[(3, crate::api::Status::Idle)],
        );
        assert_eq!(action(&shared, 1, invoke(2)), Err(GridError::StaleTarget));
        let state = shared.lock().unwrap();
        assert_eq!(state.desktop.clients[&1].focus.prior, None);
        assert_eq!(state.panes.len(), 3, "nothing was closed");
    }

    fn subagent_fixture(content: &str) -> (Shared, GridLimits) {
        use crate::subagent::{ChildKey, Event};
        let shared: Shared = Arc::new(Mutex::new(crate::server::test_state()));
        {
            let mut state = shared.lock().unwrap();
            for index in 0..crate::subagent::MAX_CHILDREN {
                let key = ChildKey {
                    pane: index / crate::subagent::MAX_CHILDREN_PER_PANE + 1,
                    source: "demo:s".into(),
                    child: format!("c{index}"),
                };
                state
                    .subagents
                    .apply(
                        &key,
                        Event::Output {
                            event_id: "1".into(),
                            text: content.into(),
                        },
                    )
                    .unwrap();
            }
        }
        (shared, GridLimits::default())
    }

    #[test]
    fn subagent_update_is_sent_once_per_revision_and_round_trips() {
        let (shared, limits) = subagent_fixture("line");
        let snapshot = subagents_update(&shared, None, &limits).expect("first snapshot");
        assert_eq!(snapshot.children.len(), crate::subagent::MAX_CHILDREN);
        assert_eq!(snapshot.children[0].content, "line");
        assert!(subagents_update(&shared, Some(snapshot.revision), &limits).is_none());

        let message = ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot.clone())));
        let mut wire = Vec::new();
        grid::write_frame(&mut wire, &message, limits.frame_bytes).unwrap();
        let read: ServerMsg = grid::read_frame(&mut wire.as_slice(), limits.frame_bytes).unwrap();
        let ServerMsg::Grid(read) = read else {
            panic!("expected a grid message");
        };
        assert_eq!(*read, GridServerMessage::Subagents(snapshot));
    }

    #[test]
    fn subagent_update_always_fits_and_keeps_every_child_visible() {
        let (shared, limits) = subagent_fixture(&"\"".repeat(crate::subagent::MAX_CHUNK_BYTES));
        let small = GridLimits {
            frame_bytes: crate::subagent::MIN_FRAME_BYTES,
            ..limits
        };
        let snapshot = subagents_update(&shared, None, &small).expect("snapshot");
        assert_eq!(snapshot.children.len(), crate::subagent::MAX_CHILDREN);
        let message = ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot)));
        assert!(grid::fits_frame(&message, small.frame_bytes));
    }

    #[test]
    fn longest_child_metadata_fits_the_smallest_frame_that_gets_the_capability() {
        use crate::subagent::{
            ChildState, ChildView, MAX_CHILDREN, MAX_LABEL_CHARS, MAX_MESSAGE_CHARS,
            MIN_FRAME_BYTES, Snapshot,
        };
        let id = |index: usize| format!("{index:02}{}", "x".repeat(78));
        let snapshot = Snapshot {
            daemon_epoch: "e".repeat(256),
            revision: u64::MAX,
            children: (0..MAX_CHILDREN)
                .map(|index| ChildView {
                    pane_id: u64::MAX,
                    source: id(index),
                    child: id(index),
                    agent: Some(id(index)),
                    label: "𝕏".repeat(MAX_LABEL_CHARS),
                    state: ChildState::Unknown,
                    message: Some("𝕏".repeat(MAX_MESSAGE_CHARS)),
                    content: String::new(),
                    truncated: true,
                    stop_reported: true,
                })
                .collect(),
        };
        assert!(snapshot.validate());
        let message = ServerMsg::Grid(Box::new(GridServerMessage::Subagents(snapshot)));
        assert!(grid::fits_frame(&message, MIN_FRAME_BYTES));
    }

    #[test]
    fn the_smallest_valid_frame_keeps_its_connection_without_the_capability() {
        let welcome = |frame_bytes| {
            let mut welcome = grid::negotiate(
                &GridHello {
                    receive_limits: GridLimits {
                        frame_bytes,
                        ..GridLimits::default()
                    },
                    optional_capabilities: vec!["subagents".into()],
                    ..Default::default()
                },
                "epoch",
                1,
                CAPABILITIES,
            )
            .expect("a valid frame limit is accepted");
            withhold_unfit_subagents(&mut welcome);
            welcome.enabled_capabilities
        };
        assert!(!welcome(2048).iter().any(|c| c == "subagents"));
        assert!(
            welcome(crate::subagent::MIN_FRAME_BYTES)
                .iter()
                .any(|c| c == "subagents")
        );
    }

    /// A failed `source-file` still republishes. The state is marked dirty, the desktop
    /// view is invalidated, and the viewer gets InvalidRequest.
    #[test]
    fn source_file_failure_marks_dirty_invalidates_and_is_refused() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        // An absolute path that does not exist: `reload_config` fails before it applies
        // anything.
        let path = std::env::temp_dir().join(format!(
            "crewdesk-missing-source-{}-{}.conf",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert!(!path.exists());
        let line = format!(
            "source-file {}",
            crate::commands::quote(&path.to_string_lossy())
        );
        state.bindings.insert("Q".into(), line);
        state.dirty = false;
        let prefix_before = state.cfg.prefix.clone();
        let view_before = state.desktop.view_revision;
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let revision = model.revision;
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "Q")
            .expect("the source-file binding is published")
            .control
            .id
            .clone();
        let shared = Arc::new(Mutex::new(state));
        let message = GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::InvokeControl {
                revision,
                id,
                pane_id: 9,
                confirmed: false,
                input_seq: 1,
            },
        };
        assert_eq!(action(&shared, 1, message), Err(GridError::InvalidRequest));
        let state = shared.lock().unwrap();
        assert!(state.dirty, "the failed reload is marked dirty");
        assert!(
            state.desktop.view_revision > view_before,
            "native viewers are republished"
        );
        assert_eq!(state.cfg.prefix, prefix_before, "nothing was applied");
        assert_eq!(state.panes.len(), 3);
    }

    /// A TOML profile can apply its prefix before a failing `commands` entry reports the
    /// error. The viewer must then receive the controls that were actually applied.
    #[test]
    fn source_file_partial_failure_republishes_the_applied_controls() {
        let (mut state, _, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let version = state.desktop.panes[&9];
        let mut client = subscription(&["controls"]);
        client.acknowledged.insert(9, version);
        state.desktop.clients.insert(1, client);
        let path = std::env::temp_dir().join(format!(
            "crewdesk-partial-source-{}-{}.toml",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(
            &path,
            "prefix = 'C-a'\ncommands = ['definitely-not-a-command']\n",
        )
        .unwrap();
        let line = format!(
            "source-file {}",
            crate::commands::quote(&path.to_string_lossy())
        );
        state.bindings.insert("E".into(), line);
        assert_eq!(controls(&state).unwrap().0.prefix, "C-b");
        let view_before = state.desktop.view_revision;
        let epoch = state.events.epoch().to_owned();
        let model = controls(&state).unwrap().0;
        let revision = model.revision;
        let id = model
            .bindings
            .iter()
            .find(|binding| binding.key == "E")
            .expect("the source-file binding is published")
            .control
            .id
            .clone();
        let shared = Arc::new(Mutex::new(state));
        let message = GridClientMessage::Action {
            request_id: 1,
            daemon_epoch: epoch,
            action: GridAction::InvokeControl {
                revision,
                id,
                pane_id: 9,
                confirmed: false,
                input_seq: 1,
            },
        };
        let result = action(&shared, 1, message);
        let _ = std::fs::remove_file(&path);
        assert_eq!(result, Err(GridError::InvalidRequest));
        let state = shared.lock().unwrap();
        assert_eq!(
            state.cfg.prefix, "C-a",
            "the profile's prefix is applied before the error"
        );
        assert!(state.dirty);
        assert!(
            state.desktop.view_revision > view_before,
            "native viewers are republished"
        );
        assert_eq!(
            controls(&state).unwrap().0.prefix,
            "C-a",
            "the republished controls carry the applied prefix"
        );
    }

    #[test]
    fn stale_grid_epoch_rejects_pointer_and_history_but_delivers_text_key_paste_and_composition() {
        use crate::desktop_protocol::{KeyModifiers, PointerButton, PointerKind, TerminalKey};
        let (mut state, input, _) = super::super::arrangements::tests::mock_pane_state();
        let size = state.panes[&9].parser.screen().size();
        state.desktop.pane_changed(9, size, false, false);
        let stale_version = state.desktop.panes[&9];
        let mut client =
            subscription(&["pointer", "history", "composition", "text", "key", "paste"]);
        client.acknowledged.insert(9, stale_version);
        state.desktop.clients.insert(1, client);
        // Simulate a resize / alternate-screen toggle advancing `grid` before the viewer
        // acknowledges the next snapshot.
        state
            .desktop
            .pane_changed(9, (size.0, size.1 + 4), false, true);
        let current_version = state.desktop.panes[&9];
        assert!(current_version.grid > stale_version.grid);
        let epoch = state.events.epoch().to_owned();
        let stale_target = GridTarget {
            daemon_epoch: epoch.clone(),
            pane_id: 9,
            grid_epoch: stale_version.grid,
        };
        let shared = Arc::new(Mutex::new(state));

        // Coordinate- and history-indexed requests still reject a stale `grid_epoch`.
        assert_eq!(
            action(
                &shared,
                1,
                GridClientMessage::Pointer {
                    request_id: 1,
                    target: stale_target.clone(),
                    input_seq: 1,
                    row: 0,
                    col: 0,
                    button: PointerButton::Left,
                    kind: PointerKind::Press,
                    modifiers: KeyModifiers::default(),
                }
            ),
            Err(GridError::StaleTarget)
        );
        assert_eq!(
            action(
                &shared,
                1,
                GridClientMessage::HistoryPage {
                    request_id: 2,
                    target: stale_target.clone(),
                    history_epoch: current_version.history,
                    offset_from_live_rows: 1,
                    count: 1,
                }
            ),
            Err(GridError::StaleTarget)
        );
        assert_eq!(input.load(Ordering::SeqCst), 0);

        // IME composition and committed text on the existing acknowledged pane succeed
        // across the grid_epoch bump, while still enforcing pane existence and input_seq.
        assert!(
            action(
                &shared,
                1,
                GridClientMessage::Composition {
                    request_id: 3,
                    target: stale_target.clone(),
                    active: true,
                }
            )
            .is_ok()
        );
        // Capture keeps the active composition across a grid_epoch advance on the same pane.
        let captured = capture(&shared, 1).unwrap();
        assert_eq!(captured.frame.focus.composition_pane, Some(9));

        let commit = |target: GridTarget, seq: u64, text: &str| GridClientMessage::TextCommit {
            request_id: 10 + seq,
            target,
            input_seq: seq,
            text: text.into(),
        };
        // While composition is pinned to pane 9, another pane is rejected.
        assert_eq!(
            action(
                &shared,
                1,
                commit(
                    GridTarget {
                        daemon_epoch: epoch.clone(),
                        pane_id: 3,
                        grid_epoch: stale_version.grid,
                    },
                    1,
                    "x"
                )
            ),
            Err(GridError::StaleTarget)
        );
        // Non-existent pane or future grid_epoch is rejected.
        assert_eq!(
            action(
                &shared,
                1,
                commit(
                    GridTarget {
                        daemon_epoch: epoch.clone(),
                        pane_id: 999,
                        grid_epoch: stale_version.grid,
                    },
                    1,
                    "x"
                )
            ),
            Err(GridError::StaleTarget)
        );
        assert_eq!(
            action(
                &shared,
                1,
                commit(
                    GridTarget {
                        daemon_epoch: epoch,
                        pane_id: 9,
                        grid_epoch: current_version.grid + 1,
                    },
                    1,
                    "x"
                )
            ),
            Err(GridError::StaleTarget)
        );

        // Old-epoch TextCommit delivers and clears the composition lock.
        let GridServerMessage::Reply(reply_msg) =
            action(&shared, 1, commit(stale_target.clone(), 1, "測試")).unwrap()
        else {
            panic!("expected reply");
        };
        assert_eq!(reply_msg.status, DeliveryStatus::Delivered);
        assert_eq!(input.load(Ordering::SeqCst), "測試".len());
        assert_eq!(shared.lock().unwrap().desktop.clients[&1].composition, None);

        // Duplicate input_seq is still rejected.
        assert_eq!(
            action(&shared, 1, commit(stale_target.clone(), 1, "a")),
            Err(GridError::WrongSequence)
        );

        // Old-epoch Key and Paste with strictly increasing input_seq also deliver.
        assert!(
            action(
                &shared,
                1,
                GridClientMessage::Key {
                    request_id: 20,
                    target: stale_target.clone(),
                    input_seq: 2,
                    key: TerminalKey::Character('a'),
                    modifiers: KeyModifiers::default(),
                    repeat: false,
                }
            )
            .is_ok()
        );
        assert!(
            action(
                &shared,
                1,
                GridClientMessage::Paste {
                    request_id: 21,
                    target: stale_target,
                    input_seq: 3,
                    text: "ok".into(),
                }
            )
            .is_ok()
        );
        assert_eq!(input.load(Ordering::SeqCst), "測試".len() + 1 + 2);
    }

    /// Review round 4: the size check must measure the `ServerMsg::Grid` envelope that is
    /// actually written. 174,754 U+0001 fit as a bare clipboard message (1,048,575 bytes)
    /// but not once wrapped (1,048,584 bytes); 174,752 fit wrapped (1,048,572 bytes).
    #[test]
    fn app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy() {
        let limit = GridLimits::default().frame_bytes;
        assert_eq!(limit, 1 << 20);
        let wrapped = |count: usize| {
            ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(GridClipboard {
                pane_id: 1,
                text: "\u{1}".repeat(count),
            })))
        };
        let bare = GridServerMessage::Clipboard(GridClipboard {
            pane_id: 1,
            text: "\u{1}".repeat(174_754),
        });
        assert_eq!(serde_json::to_vec(&bare).unwrap().len(), 1_048_575);
        assert!(
            grid::fits_frame(&bare, limit),
            "the bare message alone fits"
        );
        let over = wrapped(174_754);
        assert_eq!(serde_json::to_vec(&over).unwrap().len(), 1_048_584);
        assert!(!grid::fits_frame(&over, limit));
        let mut out = Vec::new();
        assert!(grid::write_frame(&mut out, &over, limit).is_err());
        assert!(out.is_empty(), "nothing partial is written");
        let under = wrapped(174_752);
        assert_eq!(serde_json::to_vec(&under).unwrap().len(), 1_048_572);
        assert!(grid::fits_frame(&under, limit));
        let mut out = Vec::new();
        grid::write_frame(&mut out, &under, limit).unwrap();
        assert_eq!(out.len(), 4 + 1_048_572);

        let mut hub = Hub::default();
        let (wake, receiver) = mpsc::sync_channel(4);
        let mut client = subscription(&["clipboard"]);
        client.wake = wake;
        hub.clients.insert(1, client);
        let closed = hub.clients[&1].closed.clone();
        // Oversized once wrapped: dropped, nothing queued, the viewer stays connected.
        assert_eq!(hub.app_clipboard(1, 1, &"\u{1}".repeat(174_754)), 0);
        assert!(receiver.try_recv().is_err());
        assert!(!closed.load(Ordering::Acquire));
        assert!(hub.clients.contains_key(&1));
        // Just fitting: queued for the worker, which writes it with the same cap.
        assert_eq!(hub.app_clipboard(1, 1, &"\u{1}".repeat(174_752)), 1);
        let Ok(Wake::Clipboard(copy)) = receiver.try_recv() else {
            panic!("expected a queued clipboard copy");
        };
        let mut out = Vec::new();
        grid::write_frame(
            &mut out,
            &ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(*copy))),
            limit,
        )
        .unwrap();
        // A later small copy still reaches the same viewer.
        assert_eq!(hub.app_clipboard(1, 1, "ok"), 1);
    }
}
