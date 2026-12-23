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
mod action;
mod agent_sessions;
mod attach;
mod capture;
mod controls;
mod export;
mod resume;
mod target;
#[cfg(test)]
mod tests;

pub(crate) use attach::attach;
#[cfg(test)]
pub(crate) use attach::withhold_unfit_image_previews;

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
    "account",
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
    "image_previews",
    "patch",
    "agent_sessions",
    "compact",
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

/// The latest undelivered OSC 52 copy for one desktop client. The hub stores into it and
/// then rings the capacity-one wake; the client's worker takes it at the top of every loop
/// iteration, so a wake slot already holding `Wake::Dirty` cannot drop the copy.
type ClipboardMailbox = Arc<Mutex<Option<GridClipboard>>>;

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
    clipboard: ClipboardMailbox,
    wake: mpsc::SyncSender<Wake>,
    closed: Arc<AtomicBool>,
    acknowledged: BTreeMap<usize, PaneVersion>,
    scroll: HashMap<usize, ScrollPin>,
    composition: Option<GridTarget>,
    input: InputSequence,
    focus: ClientFocus,
}

/// A viewer's scrollback offset for one pane, pinned to the content it showed.
///
/// The offset counts rows above the live screen, so each row that new output pushes into
/// history would slide a scrolled-back view up by one. The pin remembers how many rows
/// history held, and in which grid epoch, when the offset was last anchored; while the
/// grid epoch is unchanged, the offset grows by the rows added since, so the view stays
/// on the same content in the same frame that brings the new rows.
///
/// The grid epoch, not the history epoch, is the reference: the history epoch advances on
/// every parser operation, while the grid epoch changes only on reset, resize or an
/// alternate-screen switch, which is when the row count stops being comparable.
/// Limitation: once the scrollback is full, the row count stops growing while the oldest
/// rows are dropped, so the content still shifts then; the count cannot show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScrollPin {
    offset: u32,
    rows: usize,
    grid: u64,
}

impl ScrollPin {
    fn new(offset: u32, rows: usize, grid: u64) -> Self {
        Self { offset, rows, grid }
    }

    /// The offset to show now, re-anchored at the current row count and grid epoch so
    /// later growth is counted from here. Live (0) stays live; the result never exceeds
    /// the rows history holds. After a grid epoch change the last offset is kept, capped.
    fn follow(&mut self, rows: usize, grid: u64) -> u32 {
        if self.offset != 0 {
            let available = u32::try_from(rows).unwrap_or(u32::MAX);
            let grown = if grid == self.grid {
                u32::try_from(rows.saturating_sub(self.rows)).unwrap_or(u32::MAX)
            } else {
                0
            };
            self.offset = self.offset.saturating_add(grown).min(available);
        }
        self.rows = rows;
        self.grid = grid;
        self.offset
    }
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
    /// Workspace id the following native viewers (those without a composition) show.
    /// May go stale (closed, or every follower moved itself); `State::followed_workspace_id`
    /// checks it is live and still followed.
    followed: Option<usize>,
    /// The controls model last built; see `controls::cached_controls`.
    controls: Option<Arc<controls::CachedControls>>,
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

    /// Whether an open desktop client receives image previews. Remote and undersized clients
    /// have the capability withheld at registration, so this means a local desktop GUI.
    /// O(clients), no I/O; cheap enough for the housekeeping loop.
    pub(crate) fn wants_image_previews(&self) -> bool {
        self.clients.values().any(|client| {
            !client.closed.load(Ordering::Acquire)
                && client.capabilities.iter().any(|c| c == "image_previews")
        })
    }

    /// Register a subscription with `capabilities` that is never written to (tests only).
    #[cfg(test)]
    pub(crate) fn insert_test_client(&mut self, capabilities: &[&str]) -> u64 {
        let (wake, _) = mpsc::sync_channel(1);
        self.next_client += 1;
        let id = self.next_client;
        self.clients.insert(
            id,
            Subscription {
                workspace: 1,
                viewport: Viewport { cols: 80, rows: 24 },
                limits: GridLimits::default(),
                capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
                dirty: Arc::new(AtomicBool::new(false)),
                clipboard: Arc::new(Mutex::new(None)),
                closed: Arc::new(AtomicBool::new(false)),
                wake,
                acknowledged: BTreeMap::new(),
                scroll: HashMap::new(),
                composition: None,
                input: InputSequence::default(),
                focus: ClientFocus::default(),
            },
        );
        id
    }

    /// Wake every attach worker so it re-checks what it publishes besides the grid (agent
    /// sessions), without marking any grid dirty or bumping the view revision: no client
    /// prepares a grid frame because of it. Same cost class as `invalidate`: a
    /// non-blocking capacity-one send per client.
    pub(crate) fn wake(&mut self) {
        self.clients.retain(|_, client| {
            if client.closed.load(Ordering::Acquire) {
                return false;
            }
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

    /// Advances with every parser operation and resize of `pane`: an unchanged value
    /// means an unchanged screen.
    pub(crate) fn pane_revision(&self, pane: usize) -> Option<u64> {
        self.panes.get(&pane).map(|version| version.revision)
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
    /// is dropped; the client stays connected. A fitting copy is stored in the client's
    /// mailbox (a newer copy replaces an undelivered one) before the wake is rung, so a
    /// full wake queue no longer drops it. Returns how many mailboxes were set.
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
            .map(|client| {
                *client.clipboard.lock().unwrap_or_else(|e| e.into_inner()) = Some(copy.clone());
                // A full slot means a wake is already pending; the worker drains the
                // mailbox after every receive.
                let _ = client.wake.try_send(Wake::Dirty);
            })
            .count()
    }

    pub(crate) fn clear_native_viewport(&mut self, workspace: usize) {
        self.native.remove(&workspace);
    }

    pub(crate) fn followed(&self) -> Option<usize> {
        self.followed
    }

    pub(crate) fn set_followed(&mut self, workspace: usize) {
        self.followed = Some(workspace);
    }

    /// Whether a native viewer without a composition (a follower) shows `workspace`.
    pub(crate) fn has_follower(&self, workspace: usize) -> bool {
        self.clients
            .values()
            .any(|c| c.workspace == workspace && c.composition.is_none())
    }

    /// Workspace focus follows the existing policy: followers of the old shared
    /// workspace move together; independently attached workspaces remain attached.
    pub(crate) fn shared_workspace_changed(&mut self, previous: usize, selected: usize) {
        for client in self.clients.values_mut() {
            if client.workspace == previous && client.composition.is_none() {
                client.workspace = selected;
            }
        }
        if self.followed.is_none_or(|followed| followed == previous) {
            self.followed = Some(selected);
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
                        || client.scroll.iter().any(|(pane, pin)| {
                            pin.offset != 0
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
        let policy = autofocus::policy_from_config(&self.cfg);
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
