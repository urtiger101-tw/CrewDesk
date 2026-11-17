//! Native grid attach: registration, the reader and writer loops, and ordered frame delivery.
use crate::server::desktop::action::action;
use crate::server::desktop::capture::capture;
use crate::server::desktop::export::export_pane;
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
    std::process::exit(0)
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
    let welcome_image_previews = welcome
        .enabled_capabilities
        .iter()
        .any(|c| c == "image_previews");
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
    let mut pending: Option<Pending> = None;
    let mut stream_id = 0u64;
    let mut acknowledged_fingerprint = None;
    let mut published_controls = None;
    let wants_subagents = welcome_subagents;
    let mut published_subagents = None;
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
            let prepared = prepare_frame(&shared, id, &limits);
            let PreparedFrame {
                frame,
                targets,
                fingerprint,
                controls,
            } = match prepared {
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

/// One complete full-frame transaction, prepared outside the state lock.
struct PreparedFrame {
    frame: GridFrame,
    targets: BTreeMap<usize, PaneVersion>,
    fingerprint: [u8; 32],
    controls: Option<GridControls>,
}

fn prepare_frame(
    shared: &Shared,
    id: u64,
    limits: &GridLimits,
) -> Result<PreparedFrame, GridError> {
    let capture = capture(shared, id)?;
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
    frame.validate(limits)?;
    let revision = frame.view_revision;
    frame.view_revision = 0;
    let mut fingerprint = Fingerprint(Sha256::new());
    serde_json::to_writer(&mut fingerprint, &frame).map_err(|_| GridError::InvalidRequest)?;
    let fingerprint: [u8; 32] = fingerprint.0.finalize().into();
    frame.view_revision = revision;
    Ok(PreparedFrame {
        frame,
        targets,
        fingerprint,
        controls,
    })
}
