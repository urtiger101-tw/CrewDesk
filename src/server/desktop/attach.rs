//! Native grid attach: registration, the reader and writer loops, and ordered frame delivery.
use crate::server::desktop::action::action;
use crate::server::desktop::agent_sessions::{
    Throttle, agent_sessions_update, withhold_unfit_agent_sessions,
};
use crate::server::desktop::capture::{PaneView, capture, same_view_metadata};
use crate::server::desktop::target::request_id;
use crate::server::desktop::*;

/// Only reached after an epoch-matched, explicitly confirmed typed QuitAll was
/// accepted on this private daemon and its response write completed or canceled.
fn quit_private_daemon(shared: &Shared) -> ! {
    let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
    crate::persist::clear();
    while !state.sessions.is_empty() {
        state.kill_session(0);
    }
    // Protocol agents are child processes of this hub; `exit` would leave them running.
    // `finish_shutdown` signals them (it never waits on them) and flushes queued ANSI
    // `Exit` messages within a bounded deadline before the process ends.
    state.finish_shutdown()
}

/// A snapshot when the store moved past `published`. Read by each client's own worker, so
/// a full wake queue can delay an update but never lose it. Oversized content is dropped
/// rather than the children, which must stay visible.
pub(super) fn subagents_update(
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
pub(super) fn withhold_unfit_subagents(welcome: &mut grid::GridWelcome) {
    if welcome.limits.frame_bytes < crate::subagent::MIN_FRAME_BYTES {
        welcome.enabled_capabilities.retain(|c| c != "subagents");
    }
}

pub(crate) fn image_preview_frames_update(
    shared: &Shared,
    published: Option<u64>,
    limits: &GridLimits,
) -> Option<Vec<GridServerMessage>> {
    let (epoch, revision, previews) = {
        let state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if published == Some(state.image_previews.revision()) {
            return None;
        }
        let epoch = state.events.epoch().to_string();
        let revision = state.image_previews.revision();
        let previews = state
            .image_previews
            .snapshot(&epoch, limits.frame_bytes as usize)
            .previews;
        (epoch, revision, previews)
    };

    if previews.is_empty() {
        let empty_snapshot = crate::image_preview::Snapshot {
            daemon_epoch: epoch,
            revision,
            previews: Vec::new(),
        };
        return Some(vec![GridServerMessage::ImagePreviews(empty_snapshot)]);
    }

    let count = previews.len() as u32;
    let mut frames = Vec::with_capacity(previews.len());
    for (index, preview) in previews.into_iter().enumerate() {
        let frame = crate::image_preview::ImagePreviewFrame {
            daemon_epoch: epoch.clone(),
            revision,
            index: index as u32,
            count,
            preview,
        };
        let msg = GridServerMessage::ImagePreviewPart(frame);
        let wire = ServerMsg::Grid(Box::new(msg.clone()));
        if !grid::fits_frame(&wire, limits.frame_bytes) {
            crate::log!("image preview part does not fit the negotiated frame; skipped");
            return None;
        }
        frames.push(msg);
    }
    Some(frames)
}

#[allow(dead_code)]
pub(crate) fn image_previews_update(
    shared: &Shared,
    published: Option<u64>,
    limits: &GridLimits,
) -> Option<crate::image_preview::Snapshot> {
    let mut snapshot = {
        let state = shared.lock().unwrap_or_else(|e| e.into_inner());
        if published == Some(state.image_previews.revision()) {
            return None;
        }
        state
            .image_previews
            .snapshot(state.events.epoch(), limits.frame_bytes as usize)
    };
    let wire = |snapshot: &crate::image_preview::Snapshot| {
        ServerMsg::Grid(Box::new(GridServerMessage::ImagePreviews(snapshot.clone())))
    };
    if !grid::fits_frame(&wire(&snapshot), limits.frame_bytes) {
        while snapshot.previews.len() > 1 && !grid::fits_frame(&wire(&snapshot), limits.frame_bytes)
        {
            snapshot.previews.remove(0);
        }
        if !grid::fits_frame(&wire(&snapshot), limits.frame_bytes) {
            crate::log!("image preview snapshot does not fit the negotiated frame; skipped");
            return None;
        }
    }
    Some(snapshot)
}

pub(crate) fn withhold_unfit_image_previews(welcome: &mut grid::GridWelcome, local: bool) {
    if !local || welcome.limits.frame_bytes < crate::image_preview::MIN_FRAME_BYTES {
        welcome
            .enabled_capabilities
            .retain(|c| c != "image_previews");
    }
}

/// Called after the bounded outer AttachGrid hello, before legacy TUI splitting.
/// No caller may put this stream in State.clients or send it ANSI output.
pub(crate) fn attach(hello: GridHello, stream: Arc<Stream>, shared: Shared, local: bool) {
    let (wake, receiver) = mpsc::sync_channel(1);
    let closed = Arc::new(AtomicBool::new(false));
    let dirty = Arc::new(AtomicBool::new(true));
    let clipboard: ClipboardMailbox = Arc::new(Mutex::new(None));
    let connection = Arc::new(Connection {
        stream,
        closed: closed.clone(),
        deadline: Mutex::new(Some(Instant::now() + ACK_TIMEOUT)),
        timer: Condvar::new(),
        wake: wake.clone(),
    });
    let watchdog = connection.clone();
    let watchdog_thread = std::thread::spawn(move || watch_deadline(watchdog));
    let registration = register(&shared, &hello, &wake, &closed, &dirty, &clipboard, local);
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
    let wants_agent_sessions = welcome
        .enabled_capabilities
        .iter()
        .any(|c| c == "agent_sessions");
    let welcome_image_previews = welcome
        .enabled_capabilities
        .iter()
        .any(|c| c == "image_previews");
    let patches = welcome.enabled_capabilities.iter().any(|c| c == "patch");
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
    let reader_thread = spawn_reader(connection.clone(), wake, limits.clone());
    // At most one transaction is unacknowledged. A patch is always diffed against exactly
    // the frame the client acknowledged last (`baseline`).
    let mut pending: Option<Pending> = None;
    let mut baseline: Option<Baseline> = None;
    let mut stream_id = 0u64;
    let mut slow_frames = SlowFrames::default();
    let mut published_controls = None;
    let wants_subagents = welcome_subagents;
    let mut published_subagents = None;
    let mut agent_throttle = Throttle::default();
    // How long until a throttled agent session revision may be published.
    let mut agent_retry: Option<Duration>;
    let wants_image_previews = welcome_image_previews;
    let mut published_image_previews = None;
    'connection: loop {
        if closed.load(Ordering::Acquire) {
            break;
        }
        // Drained before every receive, so every `continue` path delivers it too. The hub
        // stores before it rings the wake, so no copy waits for an unrelated event.
        let copy = clipboard.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(copy) = copy
            && connection
                .write(GridServerMessage::Clipboard(copy), limits.frame_bytes)
                .is_err()
        {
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
        agent_retry = None;
        if wants_agent_sessions {
            let update =
                agent_sessions_update(&shared, &mut agent_throttle, Instant::now(), &limits);
            agent_retry = update.retry_in;
            if let Some(snapshot) = update.snapshot {
                if pending.is_none() {
                    connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                }
                if connection
                    .write(
                        GridServerMessage::AgentSessions(snapshot),
                        limits.frame_bytes,
                    )
                    .is_err()
                {
                    break;
                }
                if pending.is_none() {
                    connection.arm(None);
                }
            }
        }
        if wants_image_previews
            && let Some(messages) =
                image_preview_frames_update(&shared, published_image_previews, &limits)
        {
            let mut failed = false;
            let mut new_rev = None;
            for msg in messages {
                if let GridServerMessage::ImagePreviewPart(ref f) = msg {
                    new_rev = Some(f.revision);
                } else if let GridServerMessage::ImagePreviews(ref s) = msg {
                    new_rev = Some(s.revision);
                }
                if pending.is_none() {
                    connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                }
                if connection.write(msg, limits.frame_bytes).is_err() {
                    failed = true;
                    break;
                }
                if pending.is_none() {
                    connection.arm(None);
                }
            }
            if failed {
                break;
            }
            if let Some(rev) = new_rev {
                published_image_previews = Some(rev);
            }
        }
        if pending.is_none() && dirty.swap(false, Ordering::AcqRel) {
            let started = Instant::now();
            let prepared = prepare_frame(&shared, id, &limits, baseline.as_ref());
            if let Some((count, max)) = slow_frames.note(started.elapsed(), Instant::now()) {
                crate::log!(
                    "desktop client {id}: {count} frame(s) took over {} ms to prepare since the last report, the slowest {} ms",
                    SLOW_PREPARE.as_millis(),
                    max.as_millis()
                );
            }
            let PreparedFrame { grid, controls } = match prepared {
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
            if let Some(grid) = grid
                && !baseline
                    .as_ref()
                    .is_some_and(|baseline| same_content(&baseline.frame, &grid.frame))
            {
                let next = next_transaction(
                    baseline.as_ref(),
                    &grid.frame,
                    patches,
                    &mut stream_id,
                    &limits,
                );
                let transaction = match next {
                    Some(transaction) => transaction,
                    None => {
                        connection.arm(Some(Instant::now() + ACK_TIMEOUT));
                        let _ = connection.write(
                            GridServerMessage::ResyncRequired(GridError::LimitExceeded),
                            limits.frame_bytes,
                        );
                        break;
                    }
                };
                let (transaction_stream, transaction_seq) =
                    (transaction.stream_id, transaction.seq);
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
                    stream: transaction_stream,
                    seq: transaction_seq,
                    deadline,
                    grid,
                });
            }
        }
        let wait = pending
            .as_ref()
            .map_or(Duration::from_secs(3600), |pending| {
                pending.deadline.saturating_duration_since(Instant::now())
            });
        // A throttled agent session revision wakes the worker when its interval ends.
        let wait = agent_retry.map_or(wait, |retry| wait.min(retry));
        let event = match receiver.recv_timeout(wait) {
            Ok(event) => event,
            Err(mpsc::RecvTimeoutError::Timeout)
                if pending
                    .as_ref()
                    .is_none_or(|pending| Instant::now() < pending.deadline) =>
            {
                continue;
            }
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
                        if pending.as_ref().is_some_and(|pending| {
                            pending.stream == stream_id && pending.seq == applied_seq
                        }) {
                            let accepted = pending.take().unwrap();
                            let targets = accepted
                                .grid
                                .pane_views
                                .iter()
                                .map(|pane| (pane.id, pane.version))
                                .collect();
                            baseline = Some(Baseline::acknowledge(
                                accepted.stream,
                                accepted.seq,
                                accepted.grid,
                            ));
                            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(client) = state.desktop.clients.get_mut(&id) {
                                client.acknowledged = targets;
                            }
                            connection.arm(None);
                            continue;
                        }
                        Err(GridError::WrongSequence)
                    }
                    GridClientMessage::Resync { .. } => {
                        pending = None;
                        baseline = None;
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

fn register(
    shared: &Shared,
    hello: &GridHello,
    wake: &mpsc::SyncSender<Wake>,
    closed: &Arc<AtomicBool>,
    dirty: &Arc<AtomicBool>,
    clipboard: &ClipboardMailbox,
    local: bool,
) -> Result<GridWelcome, GridError> {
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
            grid::negotiate(hello, state.events.epoch(), id, CAPABILITIES).and_then(
                |mut welcome| {
                    withhold_unfit_subagents(&mut welcome);
                    withhold_unfit_agent_sessions(&mut welcome);
                    withhold_unfit_image_previews(&mut welcome, local);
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
                            clipboard: clipboard.clone(),
                            wake: wake.clone(),
                            closed: closed.clone(),
                            acknowledged: BTreeMap::new(),
                            scroll: HashMap::new(),
                            composition: None,
                            input: InputSequence::default(),
                            focus: ClientFocus::default(),
                        },
                    );
                    state.native_viewer_attached(workspace);
                    Ok(welcome)
                },
            )
        }
    }
}

fn spawn_reader(
    reader_connection: Arc<Connection>,
    wake: mpsc::SyncSender<Wake>,
    limits: GridLimits,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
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
    })
}

/// A frame preparation slower than this is counted as slow.
const SLOW_PREPARE: Duration = Duration::from_millis(5);
/// Slow frames are reported at most once per this interval per client worker.
const SLOW_REPORT_INTERVAL: Duration = Duration::from_secs(10);

/// Slow frame preparations since the last report, so a pane that is always slow logs one
/// line per interval instead of one per frame.
#[derive(Default)]
pub(super) struct SlowFrames {
    reported: Option<Instant>,
    count: u64,
    max: Duration,
}

impl SlowFrames {
    /// Count one preparation. Returns the slow frames since the last report (this one
    /// included) and the slowest of them when a report is due: on the first slow frame, then
    /// on the first one at least `SLOW_REPORT_INTERVAL` after the previous report.
    pub(super) fn note(&mut self, elapsed: Duration, now: Instant) -> Option<(u64, Duration)> {
        if elapsed <= SLOW_PREPARE {
            return None;
        }
        self.count += 1;
        self.max = self.max.max(elapsed);
        if self
            .reported
            .is_some_and(|at| now.saturating_duration_since(at) < SLOW_REPORT_INTERVAL)
        {
            return None;
        }
        self.reported = Some(now);
        let report = (self.count, self.max);
        self.count = 0;
        self.max = Duration::ZERO;
        Some(report)
    }
}

/// The last frame the client acknowledged, and the transaction that carried it.
pub(super) struct Baseline {
    pub(super) stream: u64,
    pub(super) seq: u64,
    pub(super) frame: GridFrame,
    pane_views: Vec<PaneView>,
    /// Exact JSON bytes from validating this frame before sending it.
    encoded_bytes: usize,
}

impl Baseline {
    fn acknowledge(stream: u64, seq: u64, grid: PreparedGrid) -> Self {
        Self {
            stream,
            seq,
            frame: grid.frame,
            pane_views: grid.pane_views,
            encoded_bytes: grid.encoded_bytes,
        }
    }

    #[cfg(test)]
    pub(super) fn new(stream: u64, seq: u64, frame: GridFrame, limits: &GridLimits) -> Self {
        let encoded_bytes = frame.validate_with_encoded_size(limits).unwrap();
        Self {
            stream,
            seq,
            frame,
            pane_views: Vec::new(),
            encoded_bytes,
        }
    }
}

/// The one written, not yet acknowledged transaction and the frame it leaves the client on.
struct Pending {
    stream: u64,
    seq: u64,
    deadline: Instant,
    grid: PreparedGrid,
}

/// Capture under the hub lock, then validate the exported frame outside the lock.
struct PreparedGrid {
    frame: GridFrame,
    pane_views: Vec<PaneView>,
    encoded_bytes: usize,
}

struct PreparedFrame {
    grid: Option<PreparedGrid>,
    controls: Option<GridControls>,
}

/// Whether two frames show the same thing. The view revision is ignored: every
/// invalidation bumps it, including ones that change nothing this client sees.
pub(super) fn same_content(a: &GridFrame, b: &GridFrame) -> bool {
    same_view_metadata(a, b) && a.panes == b.panes
}

/// The next transaction toward `frame`. With the `patch` capability and an acknowledged
/// baseline it is a patch on the baseline's stream at the next sequence. Otherwise, or when
/// the patch cannot be built or is over the pending budget (a size change without an epoch
/// bump, for one), it is a Full on a new stream at sequence 1, which replaces every pane.
/// `None`: not even a Full fits the negotiated limits.
///
/// Use the assembler's staging cost: the new grid's memory and message payloads, and
/// for a patch the acknowledged frame's JSON size as well.
///
/// Both `frame` and the baseline's frame come from `prepare_frame`, which already ran
/// `GridFrame::validate`, so the prevalidated builders skip a second full-frame encode.
pub(super) fn next_transaction(
    baseline: Option<&Baseline>,
    frame: &GridFrame,
    patches: bool,
    stream_id: &mut u64,
    limits: &GridLimits,
) -> Option<grid::DisplayTransaction> {
    debug_assert!(frame.validate(limits).is_ok());
    debug_assert!(baseline.is_none_or(|base| base.frame.validate(limits).is_ok()));
    let fits = |transaction: &grid::DisplayTransaction, applied_frame_bytes| {
        transaction.wire_bytes <= limits.pending_bytes as usize
            && transaction
                .staging_bytes(applied_frame_bytes)
                .is_ok_and(|bytes| bytes <= limits.staging_bytes as usize)
    };
    if patches
        && let Some(base) = baseline
        && let Some(seq) = base.seq.checked_add(1)
        && let Ok(transaction) = grid::patch_transaction_prevalidated(
            &base.frame,
            frame,
            base.stream,
            seq,
            base.seq,
            limits,
        )
        && fits(&transaction, base.encoded_bytes)
    {
        return Some(transaction);
    }
    *stream_id = stream_id.checked_add(1)?;
    grid::full_transaction_prevalidated(frame, *stream_id, 1, limits)
        .ok()
        .filter(|transaction| fits(transaction, 0))
}

fn prepare_frame(
    shared: &Shared,
    id: u64,
    limits: &GridLimits,
    baseline: Option<&Baseline>,
) -> Result<PreparedFrame, GridError> {
    let acknowledged = baseline.map(|base| (&base.frame, base.pane_views.as_slice()));
    let capture = capture(shared, id, acknowledged)?;
    let controls = capture.controls;
    if let Some(model) = &controls {
        grid::write_frame(
            &mut io::sink(),
            &ServerMsg::Grid(Box::new(GridServerMessage::Controls(model.clone()))),
            limits.frame_bytes,
        )
        .map_err(|_| GridError::LimitExceeded)?;
    }
    let grid = capture
        .grid
        .map(|(frame, pane_views)| {
            let encoded_bytes = frame.validate_with_encoded_size(limits)?;
            Ok(PreparedGrid {
                frame,
                pane_views,
                encoded_bytes,
            })
        })
        .transpose()?;
    Ok(PreparedFrame { grid, controls })
}

#[cfg(test)]
mod capture_bench {
    use super::*;
    use std::hint::black_box;

    #[test]
    #[ignore = "opt-in release timing; use --release --ignored --nocapture"]
    fn repeated_desktop_capture_timing() {
        let (mut state, _, _) = crate::server::arrangements::tests::mock_pane_state();
        let (rows, cols) = (50, 160);
        let session = &mut state.sessions[0];
        session.rows = rows;
        session.cols = cols;
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.screen_mut().set_size(rows, cols);
        let fill = format!(
            "{}\x1b[1;31m{}界a\u{301}\x1b[0m",
            "text ".repeat(17),
            "中".repeat(5)
        );
        for _ in 0..250 {
            pane.parser.process(fill.as_bytes());
            pane.parser.process(b"\r\n");
        }
        state.desktop.pane_changed(9, (rows, cols), false, false);
        let id = state.desktop.insert_test_client(&[]);
        let shared = Arc::new(Mutex::new(state));
        let limits = GridLimits::default();
        let first = prepare_frame(&shared, id, &limits, None)
            .unwrap()
            .grid
            .unwrap();
        let first_frame = first.frame.clone();
        let first_encoded = first.encoded_bytes;
        let baseline = Baseline::acknowledge(1, 1, first);

        sample("idle-check", 100, || {
            shared.lock().unwrap().desktop.invalidate();
            let prepared = prepare_frame(black_box(&shared), id, &limits, Some(&baseline)).unwrap();
            assert!(black_box(prepared).grid.is_none());
        });

        {
            let mut state = shared.lock().unwrap();
            let pane = state.panes.get_mut(&9).unwrap();
            pane.parser.process(b"\x1b[24;15Htyped!");
            state.desktop.pane_changed(9, (rows, cols), false, false);
        }
        let next = prepare_frame(&shared, id, &limits, Some(&baseline))
            .unwrap()
            .grid
            .unwrap()
            .frame;
        let patch_inputs = (0..100).map(|_| first_frame.clone()).collect::<Vec<_>>();
        sample_batched("first-patch-after-ack", &patch_inputs, |frame| {
            let baseline = Baseline {
                frame,
                stream: 1,
                seq: 1,
                pane_views: Vec::new(),
                encoded_bytes: first_encoded,
            };
            let mut stream = 1;
            let tx = next_transaction(
                Some(&baseline),
                black_box(&next),
                true,
                &mut stream,
                &limits,
            )
            .unwrap();
            assert_eq!(black_box(tx).seq, 2);
            baseline
        });

        let state = shared.lock().unwrap();
        let screen = state.panes[&9].parser.screen();
        let version = state.desktop.panes[&9];
        for (label, scroll) in [("live-export", 0), ("history-export", 85)] {
            sample(label, 200, || {
                black_box(
                    super::super::export::export_pane(black_box(screen), 9, version, scroll)
                        .unwrap(),
                );
            });
        }
    }

    fn sample(label: &str, iterations: usize, mut run: impl FnMut()) {
        let mut samples = Vec::with_capacity(7);
        for round in 0..8 {
            let start = Instant::now();
            for _ in 0..iterations {
                run();
            }
            let elapsed = start.elapsed().as_secs_f64() * 1e6 / iterations as f64;
            if round > 0 {
                samples.push(elapsed);
            }
        }
        report(label, samples);
    }

    fn sample_batched(
        label: &str,
        inputs: &[GridFrame],
        mut run: impl FnMut(GridFrame) -> Baseline,
    ) {
        let mut samples = Vec::with_capacity(7);
        for round in 0..8 {
            let fresh = inputs.to_vec();
            let mut outputs = Vec::with_capacity(inputs.len());
            let start = Instant::now();
            for input in fresh {
                outputs.push(black_box(run(black_box(input))));
            }
            let elapsed = start.elapsed().as_secs_f64() * 1e6 / inputs.len() as f64;
            if round > 0 {
                samples.push(elapsed);
            }
        }
        report(label, samples);
    }

    fn report(label: &str, mut samples: Vec<f64>) {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "{label}: median {:.2} us/op, samples {samples:.2?}",
            samples[samples.len() / 2]
        );
    }
}
