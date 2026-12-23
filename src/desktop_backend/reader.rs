//! Reader thread of one grid connection: applies snapshots, replies and pushes to shared state.
use super::*;
use sha2::Digest;

/// Bytes the `{"Grid":...}` envelope adds around each message.
const GRID_ENVELOPE: usize = r#"{"Grid":}"#.len();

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

/// One stale episode asks for one resync. Once the assembler rejects a message, the rest of
/// that transaction (every chunk, its end) and any transaction already in flight are rejected
/// too; a resync for each would make the hub answer each with a Full, and the acks of all but
/// the last would then be refused as superseded. The gate opens again once a Full begins
/// cleanly or a frame is applied.
#[derive(Default)]
struct ResyncGate {
    requested: bool,
}

/// What the reader does with one snapshot message.
#[derive(Debug, PartialEq, Eq)]
enum SnapshotStep {
    Applied(grid::AppliedTransaction),
    Staged,
    /// Ask the hub for a resync with this reason.
    Resync(grid::GridError),
    /// Rejected, but this stale episode already asked for its resync.
    AwaitingResync,
}

fn snapshot_step(
    assembler: &mut grid::TransactionAssembler,
    gate: &mut ResyncGate,
    message: grid::GridServerMessage,
    encoded_bytes: usize,
) -> SnapshotStep {
    let kind = match &message {
        grid::GridServerMessage::SnapshotBegin(begin) => Some(begin.kind),
        grid::GridServerMessage::PackedBegin(begin) => Some(begin.kind),
        _ => None,
    };
    let full_begin = kind == Some(grid::TransactionKind::Full);
    match assembler.push_received(message, encoded_bytes) {
        Ok(Some(applied)) => {
            gate.requested = false;
            SnapshotStep::Applied(applied)
        }
        Ok(None) => {
            if full_begin {
                gate.requested = false;
            }
            SnapshotStep::Staged
        }
        Err(_) if gate.requested => SnapshotStep::AwaitingResync,
        Err(reason) => {
            gate.requested = true;
            SnapshotStep::Resync(reason)
        }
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
    let mut resync_gate = ResyncGate::default();
    while let Ok((ServerMsg::Grid(message), payload)) =
        grid::read_frame_sized::<ServerMsg>(&mut io, welcome.limits.frame_bytes)
    {
        match *message {
            grid::GridServerMessage::SnapshotBegin(_)
            | grid::GridServerMessage::SnapshotChunk(_)
            | grid::GridServerMessage::PackedBegin(_)
            | grid::GridServerMessage::PackedChunk(_)
            | grid::GridServerMessage::SnapshotEnd(_) => {
                let encoded = payload.saturating_sub(GRID_ENVELOPE);
                match snapshot_step(&mut assembler, &mut resync_gate, *message, encoded) {
                    SnapshotStep::Applied(applied) => {
                        if !publish_snapshot(&shared, &outgoing, &assembler, applied) {
                            break;
                        }
                        wake(&shared);
                    }
                    SnapshotStep::Staged | SnapshotStep::AwaitingResync => {}
                    SnapshotStep::Resync(reason) => {
                        let queued = queue_resync(&shared, &outgoing, &assembler, reason);
                        wake(&shared);
                        if !queued {
                            break;
                        }
                    }
                }
            }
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
                        // A resync already asked for in this stale episode brings a Full.
                        if !std::mem::replace(&mut resync_gate.requested, true)
                            && !queue_resync(&shared, &outgoing, &assembler, reply.error.unwrap())
                        {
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
            grid::GridServerMessage::AgentSessions(snapshot) => {
                use crate::desktop_model::AgentSessionsFrame;
                let negotiated = welcome
                    .enabled_capabilities
                    .iter()
                    .any(|value| value == "agent_sessions");
                // The frame is external input: one that breaks the bounds, or is older
                // than what is shown, is dropped and the previous state stays.
                let outcome = crate::desktop_model::accept_agent_sessions(
                    &mut shared.lock().unwrap_or_else(|e| e.into_inner()).state,
                    negotiated,
                    snapshot,
                );
                match outcome {
                    AgentSessionsFrame::NotNegotiated => break,
                    AgentSessionsFrame::Applied => wake(&shared),
                    AgentSessionsFrame::Invalid | AgentSessionsFrame::Stale => {}
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(text: &str) -> grid::GridFrame {
        let cols = 4u16;
        let cells = (0..cols)
            .map(|col| grid::GridCell {
                text: text
                    .chars()
                    .nth(usize::from(col))
                    .map(String::from)
                    .unwrap_or_default(),
                ..grid::GridCell::default()
            })
            .collect();
        grid::GridFrame {
            daemon_epoch: "epoch".into(),
            view_revision: 1,
            viewport: grid::Viewport { cols, rows: 1 },
            workspaces: vec![grid::WorkspaceMeta {
                workspace_id: 1,
                name: "w".into(),
            }],
            tabs: vec![grid::TabMeta {
                tab_id: 1,
                workspace_id: 1,
                title: "t".into(),
                state: None,
            }],
            pane_metadata: Vec::new(),
            active_workspace: None,
            active_tab: None,
            active_pane: Some(1),
            focus: grid::FocusState::default(),
            layouts: vec![grid::PaneRect {
                pane_id: 1,
                tab_id: 1,
                row: 0,
                col: 0,
                rows: 1,
                cols,
            }],
            panes: vec![grid::PaneGrid {
                pane_id: 1,
                grid_epoch: 1,
                revision: 1,
                rows: 1,
                cols,
                cursor: grid::GridCursor {
                    row: 0,
                    col: 0,
                    visible: true,
                    shape: grid::CursorShape::Block,
                    blink: false,
                },
                modes: grid::GridModes::default(),
                history: grid::HistoryInfo::default(),
                row_data: vec![grid::GridRow {
                    row: 0,
                    wrapped: false,
                    cells,
                }],
            }],
        }
    }

    fn sized_step(
        assembler: &mut grid::TransactionAssembler,
        gate: &mut ResyncGate,
        message: grid::GridServerMessage,
    ) -> SnapshotStep {
        let bytes = serde_json::to_vec(&message).unwrap().len();
        snapshot_step(assembler, gate, message, bytes)
    }

    #[test]
    fn the_envelope_length_is_what_the_wire_adds() {
        let message = grid::GridServerMessage::ResyncRequired(grid::GridError::WrongBase);
        let wire = serde_json::to_vec(&ServerMsg::Grid(Box::new(message.clone()))).unwrap();
        assert_eq!(
            wire.len(),
            serde_json::to_vec(&message).unwrap().len() + GRID_ENVELOPE
        );
    }

    fn steps(
        assembler: &mut grid::TransactionAssembler,
        gate: &mut ResyncGate,
        transaction: grid::DisplayTransaction,
    ) -> Vec<SnapshotStep> {
        transaction
            .messages
            .into_iter()
            .map(|message| sized_step(assembler, gate, message))
            .collect()
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// A burst of obsolete transactions asks for exactly one resync per
        /// episode. An accepted Full resets that episode (462a467).
        #[test]
        fn prop_desktop_requests_one_resync_per_stale_burst(
            bursts in prop::collection::vec(1usize..6, 2..6),
            label in "[a-z]{1,3}",
        ) {
            let limits = grid::GridLimits::default();
            let mut assembler = grid::TransactionAssembler::new("epoch".into(), limits.clone()).unwrap();
            let mut gate = ResyncGate::default();
            let first = frame(&label);
            let mut next = frame(&format!("{label}Z"));
            next.panes[0].revision = 2;
            let stale = grid::patch_transaction(&first, &next, 1, 2, 1, &limits).unwrap();
            for (epoch, count) in bursts.into_iter().enumerate() {
                let mut requested = 0;
                for _ in 0..count {
                    let rejected = steps(&mut assembler, &mut gate, stale.clone());
                    prop_assert!(rejected.iter().all(|step| matches!(
                        step, SnapshotStep::Resync(_) | SnapshotStep::AwaitingResync
                    )));
                    requested += rejected.iter().filter(|step| matches!(step, SnapshotStep::Resync(_))).count();
                }
                prop_assert_eq!(requested, 1);
                let full = grid::full_transaction(&next, epoch as u64 + 2, 1, &limits).unwrap();
                let applied = steps(&mut assembler, &mut gate, full);
                prop_assert!(matches!(applied.last(), Some(SnapshotStep::Applied(_))));
            }
        }
    }

    #[test]
    fn a_stale_client_asks_for_one_resync_until_the_next_full_begins() {
        let limits = grid::GridLimits::default();
        let mut assembler =
            grid::TransactionAssembler::new("epoch".into(), limits.clone()).unwrap();
        let mut gate = ResyncGate::default();
        let first = frame("ab");
        let mut second = frame("abc");
        second.panes[0].revision = 2;
        let mut third = frame("abcd");
        third.panes[0].revision = 3;

        // A patch with no applied frame under it: Begin, chunk and End are all rejected,
        // and only the first rejection asks for a resync.
        let patch = grid::patch_transaction(&first, &second, 1, 2, 1, &limits).unwrap();
        assert!(patch.messages.len() >= 3);
        let rejected = steps(&mut assembler, &mut gate, patch.clone());
        assert!(
            matches!(rejected[0], SnapshotStep::Resync(_)),
            "{rejected:?}"
        );
        assert!(
            rejected[1..]
                .iter()
                .all(|step| *step == SnapshotStep::AwaitingResync),
            "{rejected:?}"
        );
        // Another transaction already in flight asks for nothing more.
        assert!(
            steps(&mut assembler, &mut gate, patch)
                .iter()
                .all(|step| *step == SnapshotStep::AwaitingResync)
        );

        // The hub's answer: a Full on a new stream is applied and reopens the gate.
        let full = grid::full_transaction(&second, 2, 1, &limits).unwrap();
        let applied = steps(&mut assembler, &mut gate, full);
        assert_eq!(
            applied.last(),
            Some(&SnapshotStep::Applied(grid::AppliedTransaction {
                stream_id: 2,
                seq: 1,
            }))
        );
        assert!(!gate.requested);

        // A later failure (a patch still on the replaced stream) is a new episode with its
        // own single resync.
        let wrong_base = grid::patch_transaction(&first, &third, 1, 2, 1, &limits).unwrap();
        let rejected = steps(&mut assembler, &mut gate, wrong_base);
        assert!(
            matches!(rejected[0], SnapshotStep::Resync(_)),
            "{rejected:?}"
        );
        assert!(
            rejected[1..]
                .iter()
                .all(|step| *step == SnapshotStep::AwaitingResync)
        );

        // A Full whose Begin is accepted reopens the gate even before it completes.
        let full = grid::full_transaction(&third, 3, 1, &limits).unwrap();
        assert_eq!(
            sized_step(&mut assembler, &mut gate, full.messages[0].clone()),
            SnapshotStep::Staged
        );
        assert!(!gate.requested);
    }
}
