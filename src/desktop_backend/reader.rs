//! Reader thread of one grid connection: applies snapshots, replies and pushes to shared state.
use super::*;
use sha2::Digest;

/// Drop a connection whose welcome is missing or invalid.
fn reject_welcome(
    shared: &Arc<Mutex<Shared>>,
    stream: &Stream,
    outgoing: &mpsc::SyncSender<Message>,
) {
    disconnected(shared, true);
    cancel(stream);
    let _ = outgoing.try_send(Message::Detach { request_id: 0 });
}

/// Publish an assembled snapshot and queue its ACK. Returns false when the connection must end.
fn publish_snapshot(
    shared: &Arc<Mutex<Shared>>,
    outgoing: &mpsc::SyncSender<Message>,
    assembler: &grid::TransactionAssembler,
    applied: grid::AppliedTransaction,
) -> bool {
    let frame = Arc::new(assembler.current().unwrap().frame.clone());
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    if s.closed {
        return false;
    }
    let Ok(id) = request_id(&mut s) else {
        return false;
    };
    if outgoing
        .try_send(Message::Ack {
            request_id: id,
            stream_id: applied.stream_id,
            applied_seq: applied.seq,
        })
        .is_err()
    {
        return false;
    }
    s.state.agents = frame
        .layouts
        .iter()
        .map(|p| {
            let meta = frame.pane_metadata.iter().find(|m| m.pane_id == p.pane_id);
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
    s.state.autofocus = if frame.focus.autofocus { "on" } else { "off" }.into();
    s.state.frame = Some(frame);
    s.state.connection = ConnectionState::Connected;
    s.state.notice = None;
    true
}

/// Mark the connection as reconnecting and queue a resync request for `reason`.
fn queue_resync(
    shared: &Arc<Mutex<Shared>>,
    outgoing: &mpsc::SyncSender<Message>,
    assembler: &grid::TransactionAssembler,
    reason: grid::GridError,
) -> bool {
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    s.state.connection = ConnectionState::Connecting;
    match request_id(&mut s) {
        Ok(id) => outgoing
            .try_send(assembler.resync_request(id, reason))
            .is_ok(),
        Err(_) => false,
    }
}

pub(super) fn reader(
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
                reject_welcome(&shared, &stream, &outgoing);
                return;
            }
        },
        _ => {
            reject_welcome(&shared, &stream, &outgoing);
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
        reject_welcome(&shared, &stream, &outgoing);
        return;
    }
    let Ok(mut assembler) =
        grid::TransactionAssembler::new(welcome.daemon_epoch, welcome.limits.clone())
    else {
        reject_welcome(&shared, &stream, &outgoing);
        return;
    };
    {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        s.limits = welcome.limits.clone();
        s.capabilities = welcome.enabled_capabilities.clone();
        s.state.pane_resize = s.capabilities.iter().any(|cap| cap == "pane_resize");
    }
    let mut pending_accumulator = crate::desktop_model::PendingPreviewAccumulator::new();
    while let Ok(ServerMsg::Grid(message)) =
        grid::read_frame::<ServerMsg>(&mut io, welcome.limits.frame_bytes)
    {
        match *message {
            grid::GridServerMessage::SnapshotBegin(_)
            | grid::GridServerMessage::SnapshotChunk(_)
            | grid::GridServerMessage::SnapshotEnd(_) => match assembler.push(*message) {
                Ok(Some(applied)) => {
                    if !publish_snapshot(&shared, &outgoing, &assembler, applied) {
                        break;
                    }
                    wake(&shared);
                }
                Ok(None) => {}
                Err(reason) => {
                    let queued = queue_resync(&shared, &outgoing, &assembler, reason);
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
                        if !queue_resync(&shared, &outgoing, &assembler, reply.error.unwrap()) {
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
            grid::GridServerMessage::ImagePreviews(snapshot) => {
                pending_accumulator.reset();
                if !welcome
                    .enabled_capabilities
                    .iter()
                    .any(|value| value == "image_previews")
                    || !snapshot.validate()
                {
                    break;
                }
                let is_local = shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .endpoint
                    .is_none();
                if !is_local {
                    continue;
                }
                let mut decoded = Vec::new();
                for p in snapshot.previews {
                    let hash = format!("{:x}", sha2::Sha256::digest(&p.png));
                    if hash != p.sha256 {
                        continue;
                    }
                    crate::image_preview::note_png_title(p.pane_id, p.id, &p.png);
                    if let Ok(img) = crate::desktop_model::decode_preview_to_rgba8(
                        p.id, p.revision, p.width, p.height, &p.sha256, &p.png,
                    ) {
                        decoded.push(DecodedImagePreview {
                            pane_id: p.pane_id,
                            id: p.id,
                            revision: p.revision,
                            width: p.width,
                            height: p.height,
                            sha256: p.sha256,
                            image: img,
                        });
                    }
                }
                shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .state
                    .image_previews = Some(Arc::new(ImagePreviewSnapshot {
                    daemon_epoch: snapshot.daemon_epoch,
                    revision: snapshot.revision,
                    previews: decoded,
                }));
                wake(&shared);
            }
            grid::GridServerMessage::ImagePreviewPart(frame) => {
                if !welcome
                    .enabled_capabilities
                    .iter()
                    .any(|value| value == "image_previews")
                    || !frame.validate()
                {
                    break;
                }
                let is_local = shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .endpoint
                    .is_none();
                if !is_local {
                    continue;
                }
                if let Some(snapshot) = pending_accumulator
                    .ingest_frame(&frame, crate::image_preview::MAX_TOTAL_STORE_BYTES)
                {
                    shared
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .state
                        .image_previews = Some(Arc::new(snapshot));
                    wake(&shared);
                }
            }
            grid::GridServerMessage::HistoryPage(_) => {}
            grid::GridServerMessage::ResyncRequired(reason) => {
                let _ = assembler.finish_eof();
                let queued = queue_resync(&shared, &outgoing, &assembler, reason);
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
