//! Encoder parity, linear-work and differential tests for display transactions.
use super::*;

/// Byte-for-byte copy of the pre-linear encoder, which re-serialized the whole chunk
/// for every span pushed. Kept only as the parity oracle for [`transaction_messages`].
fn old_transaction_messages(
    begin: SnapshotBegin,
    spans: Vec<GridSpan>,
    previous: Option<&GridFrame>,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    let budget = limits.frame_bytes as usize - ENVELOPE_RESERVE;
    let mut messages = vec![GridServerMessage::SnapshotBegin(begin.clone())];
    let mut wire_bytes = encoded_size(&messages[0], budget)? + ENVELOPE_RESERVE + 4;
    let mut chunk = SnapshotChunk {
        stream_id: begin.stream_id,
        seq: begin.seq,
        index: 0,
        spans: Vec::new(),
    };
    let mut cells = 0u64;
    let mut pending: std::collections::VecDeque<GridSpan> = spans.into();
    while let Some(span) = pending.pop_front() {
        chunk.spans.push(span);
        if encoded_size(&GridServerMessage::SnapshotChunk(chunk.clone()), budget).is_err() {
            let mut span = chunk.spans.pop().ok_or(GridError::InvalidRequest)?;
            if !chunk.spans.is_empty() {
                wire_bytes +=
                    encoded_size(&GridServerMessage::SnapshotChunk(chunk.clone()), budget)?
                        + ENVELOPE_RESERVE
                        + 4;
                messages.push(GridServerMessage::SnapshotChunk(chunk.clone()));
                chunk.index = chunk.index.checked_add(1).ok_or(GridError::LimitExceeded)?;
                chunk.spans.clear();
                pending.push_front(span);
            } else {
                let mut middle = span.cells.len() / 2;
                let old_row = previous
                    .and_then(|frame| frame.panes.iter().find(|p| p.pane_id == span.pane_id))
                    .filter(|_| !begin.replaced_panes.contains(&span.pane_id))
                    .map(|p| &p.row_data[usize::from(span.row)]);
                while middle > 0
                    && (span.cells[middle].width == 0
                        || old_row.is_some_and(|row| {
                            row.cells[usize::from(span.col) + middle].width == 0
                        }))
                {
                    middle -= 1;
                }
                if middle == 0 {
                    return Err(GridError::LimitExceeded);
                }
                let right = span.cells.split_off(middle);
                let tail = GridSpan {
                    pane_id: span.pane_id,
                    row: span.row,
                    col: span.col + middle as u16,
                    wrapped: span.wrapped,
                    cells: right,
                };
                pending.push_front(tail);
                pending.push_front(span);
            }
        } else {
            cells += chunk
                .spans
                .last()
                .ok_or(GridError::InvalidRequest)?
                .cells
                .len() as u64;
        }
        if wire_bytes > limits.pending_bytes as usize || wire_bytes > limits.staging_bytes as usize
        {
            return Err(GridError::LimitExceeded);
        }
    }
    if !chunk.spans.is_empty() {
        wire_bytes += encoded_size(&GridServerMessage::SnapshotChunk(chunk.clone()), budget)?
            + ENVELOPE_RESERVE
            + 4;
        messages.push(GridServerMessage::SnapshotChunk(chunk));
    }
    let chunks = u32::try_from(messages.len() - 1).map_err(|_| GridError::LimitExceeded)?;
    let end = GridServerMessage::SnapshotEnd(SnapshotEnd {
        stream_id: begin.stream_id,
        seq: begin.seq,
        chunks,
        panes: begin.frame.panes.len() as u16,
        cells,
    });
    wire_bytes += encoded_size(&end, budget)? + ENVELOPE_RESERVE + 4;
    if wire_bytes > limits.pending_bytes as usize || wire_bytes > limits.staging_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    messages.push(end);
    Ok(DisplayTransaction {
        stream_id: begin.stream_id,
        seq: begin.seq,
        messages,
        wire_bytes,
    })
}

/// Deterministic 64-bit LCG (Knuth MMIX constants); no new dependency.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

const WIDE: [&str; 5] = ["中", "文", "字", "漢", "あ"];
const NARROW: [&str; 6] = ["a", "Z", "", "e\u{301}", "\"", "\u{1}"];

fn color(rng: &mut Lcg) -> GridColor {
    match rng.below(3) {
        0 => GridColor::Default,
        1 => GridColor::Indexed(rng.below(256) as u8),
        _ => GridColor::Rgb(rng.below(256) as u8, rng.below(256) as u8, 7),
    }
}

fn random_cells(rng: &mut Lcg, n: usize) -> Vec<GridCell> {
    let mut cells = Vec::with_capacity(n);
    while cells.len() < n {
        let at = cells.len();
        let edge = at == 0 || at + 2 == n;
        let fg = color(rng);
        let bg = color(rng);
        let attrs = GridAttrs {
            bold: rng.chance(20),
            dim: rng.chance(10),
            italic: rng.chance(10),
            underline: rng.chance(10),
            inverse: rng.chance(5),
        };
        if at + 1 < n && rng.chance(if edge { 60 } else { 25 }) {
            cells.push(GridCell {
                text: WIDE[rng.below(WIDE.len() as u64) as usize].into(),
                width: 2,
                fg,
                bg,
                attrs,
            });
            cells.push(GridCell {
                text: String::new(),
                width: 0,
                fg,
                bg,
                attrs,
            });
        } else {
            cells.push(GridCell {
                text: NARROW[rng.below(NARROW.len() as u64) as usize].into(),
                width: 1,
                fg,
                bg,
                attrs,
            });
        }
    }
    cells
}

/// Repair wide pairs broken by overwriting part of a row.
fn normalize_row(cells: &mut [GridCell]) {
    let mut i = 0;
    while i < cells.len() {
        match cells[i].width {
            2 if i + 1 < cells.len() && cells[i + 1].width == 0 => i += 2,
            1 => i += 1,
            _ => {
                cells[i] = GridCell {
                    text: "?".into(),
                    ..GridCell::default()
                };
                i += 1;
            }
        }
    }
}

fn random_pane(rng: &mut Lcg, pane_id: u64, grid_epoch: u64, rows: u16, cols: u16) -> PaneGrid {
    PaneGrid {
        pane_id,
        grid_epoch,
        revision: 1,
        rows,
        cols,
        cursor: GridCursor {
            row: rng.below(u64::from(rows)) as u16,
            col: rng.below(u64::from(cols) + 1) as u16,
            visible: rng.chance(80),
            shape: CursorShape::Block,
            blink: false,
        },
        modes: GridModes::default(),
        history: HistoryInfo::default(),
        row_data: (0..rows)
            .map(|row| GridRow {
                row,
                wrapped: rng.chance(20),
                cells: random_cells(rng, usize::from(cols)),
            })
            .collect(),
    }
}

/// Wrap panes in a valid frame: one tab per pane, each pane at the tab origin.
fn frame_of(panes: Vec<PaneGrid>, view_revision: u64) -> GridFrame {
    let rows = panes.iter().map(|p| p.rows).max().unwrap_or(1);
    let cols = panes.iter().map(|p| p.cols).max().unwrap_or(1);
    GridFrame {
        daemon_epoch: "synthetic-daemon".into(),
        view_revision,
        viewport: Viewport { rows, cols },
        workspaces: vec![WorkspaceMeta {
            workspace_id: 1,
            name: "合成工作區".into(),
        }],
        tabs: panes
            .iter()
            .map(|p| TabMeta {
                tab_id: 100 + p.pane_id,
                workspace_id: 1,
                title: format!("tab {}", p.pane_id),
                state: None,
            })
            .collect(),
        pane_metadata: Vec::new(),
        active_workspace: Some(1),
        active_tab: panes.first().map(|p| 100 + p.pane_id),
        active_pane: panes.first().map(|p| p.pane_id),
        focus: FocusState::default(),
        layouts: panes
            .iter()
            .map(|p| PaneRect {
                pane_id: p.pane_id,
                tab_id: 100 + p.pane_id,
                row: 0,
                col: 0,
                rows: p.rows,
                cols: p.cols,
            })
            .collect(),
        panes,
    }
}

fn dense_frame(seed: u64, rows: u16, cols: u16) -> GridFrame {
    let mut rng = Lcg(seed);
    frame_of(vec![random_pane(&mut rng, 1, 1, rows, cols)], 1)
}

fn apply(cache: &mut TransactionAssembler, transaction: &DisplayTransaction) {
    let mut applied = None;
    for message in &transaction.messages {
        let mut wire = Vec::new();
        write_frame(&mut wire, message, cache.limits.frame_bytes).unwrap();
        let decoded: GridServerMessage =
            read_frame(&mut &wire[..], cache.limits.frame_bytes).unwrap();
        assert_eq!(&decoded, message);
        let result = cache.push(decoded).unwrap();
        assert!(applied.is_none(), "a transaction may commit only once");
        applied = applied.or(result);
    }
    let applied = applied.expect("SnapshotEnd commits");
    assert_eq!(applied.stream_id, transaction.stream_id);
    assert_eq!(applied.seq, transaction.seq);
    assert_wire_cache(cache);
}

/// The assembler's cached applied-frame size equals a fresh whole-frame encode, per row
/// and in total.
fn assert_wire_cache(cache: &TransactionAssembler) {
    let frame = &cache.current().unwrap().frame;
    assert_eq!(
        cache.current_wire,
        encoded_size(frame, usize::MAX).unwrap(),
        "cached applied-frame size"
    );
    let rows: Vec<Vec<usize>> = frame
        .panes
        .iter()
        .map(|pane| {
            pane.row_data
                .iter()
                .map(|row| encoded_size(row, usize::MAX).unwrap())
                .collect()
        })
        .collect();
    assert_eq!(cache.current_row_wire, rows);
}

fn chunk_count(tx: &DisplayTransaction) -> usize {
    tx.messages
        .iter()
        .filter(|m| matches!(m, GridServerMessage::SnapshotChunk(_)))
        .count()
}

/// New and old encoders agree byte for byte, and every emitted chunk's incremental size
/// (empty base + spans + commas) equals its real encoded size.
fn assert_parity(
    begin: SnapshotBegin,
    spans: Vec<GridSpan>,
    previous: Option<&GridFrame>,
    limits: &GridLimits,
) -> Option<DisplayTransaction> {
    let new = transaction_messages(begin.clone(), spans.clone(), previous, limits);
    let old = old_transaction_messages(begin, spans, previous, limits);
    let (new, old) = match (new, old) {
        (Ok(new), Ok(old)) => (new, old),
        (Err(new), Err(old)) => {
            assert_eq!(new, old);
            return None;
        }
        (new, old) => panic!("encoders disagree: new {new:?} old {old:?}"),
    };
    assert_eq!(new.wire_bytes, old.wire_bytes);
    assert_eq!((new.stream_id, new.seq), (old.stream_id, old.seq));
    assert_eq!(new.messages.len(), old.messages.len());
    let budget = limits.frame_bytes as usize - ENVELOPE_RESERVE;
    let mut wire_bytes = 0;
    for (new, old) in new.messages.iter().zip(&old.messages) {
        assert_eq!(new, old);
        let bytes = serde_json::to_vec(new).unwrap();
        assert_eq!(bytes, serde_json::to_vec(old).unwrap());
        assert!(bytes.len() <= budget);
        assert_eq!(encoded_size(new, usize::MAX).unwrap(), bytes.len());
        wire_bytes += bytes.len() + ENVELOPE_RESERVE + 4;
        if let GridServerMessage::SnapshotChunk(chunk) = new {
            let incremental = empty_chunk_size(chunk.stream_id, chunk.seq, chunk.index, false)
                .unwrap()
                + chunk
                    .spans
                    .iter()
                    .map(|span| encoded_size(span, usize::MAX).unwrap())
                    .sum::<usize>()
                + chunk.spans.len().saturating_sub(1);
            assert_eq!(incremental, bytes.len());
        }
    }
    assert_eq!(wire_bytes, new.wire_bytes);
    Some(new)
}

fn small_limits() -> GridLimits {
    GridLimits {
        frame_bytes: 2048,
        ..GridLimits::default()
    }
}

#[test]
fn linear_encoder_matches_old_encoder_byte_for_byte() {
    let wide = {
        let mut frame = dense_frame(7, 6, 40);
        // Wide pairs at both row edges and a full row of them.
        let row = &mut frame.panes[0].row_data;
        row[0].cells = random_cells(&mut Lcg(1), 40);
        for col in (0..40).step_by(2) {
            row[1].cells[col] = GridCell {
                text: "漢".into(),
                width: 2,
                ..GridCell::default()
            };
            row[1].cells[col + 1] = GridCell {
                width: 0,
                ..GridCell::default()
            };
        }
        frame
    };
    let two_large = {
        let mut rng = Lcg(3);
        frame_of(
            vec![
                random_pane(&mut rng, 1, 1, 50, 120),
                random_pane(&mut rng, 2, 1, 50, 120),
            ],
            1,
        )
    };
    let mut multi_chunk = 0;
    for (frame, limits) in [
        (&wide, small_limits()),
        (&wide, GridLimits::default()),
        (&two_large, GridLimits::default()),
        (&two_large, small_limits()),
        (
            &dense_frame(11, 50, 120),
            GridLimits {
                frame_bytes: 64 * 1024,
                ..GridLimits::default()
            },
        ),
    ] {
        let (begin, spans) = full_parts(frame, 5, 1);
        let tx = assert_parity(begin, spans, None, &limits).expect("full transaction fits");
        if chunk_count(&tx) > 1 {
            multi_chunk += 1;
        }
        let public = full_transaction(frame, 5, 1, &limits).unwrap();
        assert_eq!(public.messages, tx.messages);
        assert_eq!(public.wire_bytes, tx.wire_bytes);
        let mut cache = TransactionAssembler::new(frame.daemon_epoch.clone(), limits).unwrap();
        apply(&mut cache, &tx);
        assert_eq!(&cache.current().unwrap().frame, frame);
    }
    assert!(multi_chunk >= 4, "cases must force chunk splits");

    // Patch splits must respect the old row's wide pairs too.
    let mut next = wide.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    for row in &mut next.panes[0].row_data {
        row.cells = random_cells(&mut Lcg(u64::from(row.row) + 40), 40);
    }
    let limits = small_limits();
    let (begin, spans) = patch_parts(&wide, &next, 5, 2, 1).unwrap();
    let tx = assert_parity(begin, spans, Some(&wide), &limits).unwrap();
    assert!(chunk_count(&tx) > 1);
}

#[test]
fn full_transaction_encoder_work_is_linear_in_frame_size() {
    let frame = dense_frame(42, 50, 120);
    let limits = GridLimits::default();
    let frame_json = serde_json::to_vec(&frame).unwrap().len();
    ENCODED_BYTES.with(|bytes| bytes.set(0));
    let tx = full_transaction(&frame, 9, 1, &limits).unwrap();
    let measured = ENCODED_BYTES.with(|bytes| bytes.replace(0));
    assert!(
        measured <= 3 * frame_json,
        "encoded {measured} bytes for a {frame_json}-byte frame"
    );
    // The guard is meaningful: the old per-span re-serialization blows far past it.
    let (begin, spans) = full_parts(&frame, 9, 1);
    let old = old_transaction_messages(begin, spans, None, &limits).unwrap();
    let old_measured = ENCODED_BYTES.with(|bytes| bytes.replace(0));
    assert!(
        old_measured > 10 * frame_json,
        "old encoder: {old_measured}"
    );
    assert_eq!(old.messages, tx.messages);
    // Validation counts the frame instead of serializing it, so it now adds only the header.
    let prevalidated = full_transaction_prevalidated(&frame, 9, 1, &limits).unwrap();
    let prevalidated_measured = ENCODED_BYTES.with(|bytes| bytes.replace(0));
    assert!(prevalidated_measured <= measured);
    assert!(measured - prevalidated_measured < frame_json / 10);
    assert_eq!(prevalidated.messages, tx.messages);
    assert_eq!(prevalidated.wire_bytes, tx.wire_bytes);
}

#[test]
fn one_row_change_patch_is_small_and_applies() {
    let limits = GridLimits::default();
    let previous = dense_frame(42, 50, 120);
    let mut next = previous.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    next.panes[0].row_data[25].cells = (0..120)
        .map(|_| GridCell {
            text: "Z".into(),
            ..GridCell::default()
        })
        .collect();
    let full = full_transaction(&previous, 10, 1, &limits).unwrap();
    let patch = patch_transaction(&previous, &next, 10, 2, 1, &limits).unwrap();
    assert!(
        patch.wire_bytes < full.wire_bytes / 20,
        "patch {} vs full {}",
        patch.wire_bytes,
        full.wire_bytes
    );
    let prevalidated = patch_transaction_prevalidated(&previous, &next, 10, 2, 1, &limits).unwrap();
    assert_eq!(prevalidated.messages, patch.messages);
    assert_eq!(prevalidated.wire_bytes, patch.wire_bytes);
    let mut cache = TransactionAssembler::new(previous.daemon_epoch.clone(), limits).unwrap();
    apply(&mut cache, &full);
    assert_eq!(&cache.current().unwrap().frame, &previous);
    apply(&mut cache, &patch);
    assert_eq!(&cache.current().unwrap().frame, &next);
}

#[test]
fn cursor_only_patch_has_no_chunks_and_applies() {
    let limits = GridLimits::default();
    let previous = dense_frame(5, 50, 120);
    let mut next = previous.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    next.panes[0].cursor.row = (previous.panes[0].cursor.row + 1) % 50;
    next.panes[0].cursor.col = (previous.panes[0].cursor.col + 7) % 120;
    let patch = patch_transaction(&previous, &next, 10, 2, 1, &limits).unwrap();
    assert_eq!(chunk_count(&patch), 0);
    assert_eq!(patch.messages.len(), 2);
    let mut cache =
        TransactionAssembler::new(previous.daemon_epoch.clone(), limits.clone()).unwrap();
    apply(
        &mut cache,
        &full_transaction(&previous, 10, 1, &limits).unwrap(),
    );
    apply(&mut cache, &patch);
    assert_eq!(&cache.current().unwrap().frame, &next);
}

#[test]
fn prevalidated_entry_points_keep_sequence_and_epoch_errors() {
    let limits = GridLimits::default();
    let frame = dense_frame(1, 4, 8);
    assert_eq!(
        full_transaction_prevalidated(&frame, 0, 1, &limits).unwrap_err(),
        GridError::WrongSequence
    );
    assert_eq!(
        full_transaction_prevalidated(&frame, 1, 2, &limits).unwrap_err(),
        GridError::WrongSequence
    );
    assert_eq!(
        patch_transaction_prevalidated(&frame, &frame, 1, 3, 1, &limits).unwrap_err(),
        GridError::WrongSequence
    );
    let mut other = frame.clone();
    other.daemon_epoch = "other-daemon".into();
    assert_eq!(
        patch_transaction_prevalidated(&frame, &other, 1, 2, 1, &limits).unwrap_err(),
        GridError::WrongEpoch
    );
    // The validating wrappers still reject invalid frames before encoding.
    let mut invalid = frame.clone();
    invalid.panes[0].row_data.pop();
    assert_eq!(
        full_transaction(&invalid, 1, 1, &limits).unwrap_err(),
        GridError::InvalidGeometry
    );
    assert_eq!(
        patch_transaction(&frame, &invalid, 1, 2, 1, &limits).unwrap_err(),
        GridError::InvalidGeometry
    );
}

/// Mutate `previous` into a random successor; `Some(error)` when the API must refuse it.
fn mutate(rng: &mut Lcg, previous: &GridFrame) -> (GridFrame, Option<GridError>) {
    let mut panes = previous.panes.clone();
    let mut expected = None;
    if panes.len() > 1 && rng.chance(15) {
        panes.remove(rng.below(panes.len() as u64) as usize);
    }
    for pane in &mut panes {
        if rng.chance(10) {
            // Epoch bump: a full pane replacement, possibly resized or alternate screen.
            let (rows, cols) = if rng.chance(50) {
                (1 + rng.below(10) as u16, 2 + rng.below(22) as u16)
            } else {
                (pane.rows, pane.cols)
            };
            let mut replaced = random_pane(rng, pane.pane_id, pane.grid_epoch + 1, rows, cols);
            replaced.revision = pane.revision + 1;
            replaced.modes.alternate_screen = pane.modes.alternate_screen ^ rng.chance(30);
            *pane = replaced;
            continue;
        }
        pane.revision += rng.below(2);
        let cols = usize::from(pane.cols);
        for _ in 0..rng.below(4) {
            let row = rng.below(u64::from(pane.rows)) as usize;
            let start = if rng.chance(30) {
                // Hit the row edges, where wide pairs are easiest to split badly.
                if rng.chance(50) {
                    0
                } else {
                    cols.saturating_sub(2)
                }
            } else {
                rng.below(cols as u64) as usize
            };
            let len = 1 + rng.below((cols - start) as u64) as usize;
            let cells = &mut pane.row_data[row].cells;
            cells[start..start + len].clone_from_slice(&random_cells(rng, len));
            normalize_row(cells);
        }
        if rng.chance(25) {
            let row = rng.below(u64::from(pane.rows)) as usize;
            pane.row_data[row].wrapped ^= true;
        }
        if rng.chance(30) {
            pane.cursor.row = rng.below(u64::from(pane.rows)) as u16;
            pane.cursor.col = rng.below(u64::from(pane.cols) + 1) as u16;
        }
    }
    if panes.len() < 3 && rng.chance(15) {
        let id = previous
            .panes
            .iter()
            .chain(&panes)
            .map(|p| p.pane_id)
            .max()
            .unwrap_or(0)
            + 1;
        let (rows, cols) = (1 + rng.below(10) as u16, 2 + rng.below(22) as u16);
        panes.push(random_pane(rng, id, 1, rows, cols));
    }
    if rng.chance(5) {
        // Alternate screen on the same grid epoch is never a patch.
        if let Some(pane) = panes.iter_mut().find(|p| {
            previous
                .panes
                .iter()
                .any(|old| old.grid_epoch == p.grid_epoch && old.pane_id == p.pane_id)
        }) {
            pane.modes.alternate_screen ^= true;
            expected = Some(GridError::WrongEpoch);
        }
    }
    let view_revision = previous.view_revision + rng.below(2);
    (frame_of(panes, view_revision), expected)
}

#[test]
fn seeded_random_full_then_patch_reproduces_next_frame() {
    let mut rng = Lcg(0x5eed_c0de);
    let (mut patched, mut refused, mut split) = (0, 0, 0);
    for iteration in 0..300u64 {
        let pane_count = 1 + rng.below(3);
        let panes = (1..=pane_count)
            .map(|id| {
                let (rows, cols) = (1 + rng.below(10) as u16, 2 + rng.below(22) as u16);
                random_pane(&mut rng, id, 1, rows, cols)
            })
            .collect();
        let previous = frame_of(panes, 1);
        let (next, expected) = mutate(&mut rng, &previous);
        let limits = if rng.chance(50) {
            small_limits()
        } else {
            GridLimits::default()
        };
        previous.validate(&limits).unwrap();
        next.validate(&limits).unwrap();
        let stream_id = iteration + 1;
        let (begin, spans) = full_parts(&previous, stream_id, 1);
        let Some(full) = assert_parity(begin, spans, None, &limits) else {
            continue;
        };
        let mut cache =
            TransactionAssembler::new(previous.daemon_epoch.clone(), limits.clone()).unwrap();
        apply(&mut cache, &full);
        assert_eq!(
            &cache.current().unwrap().frame,
            &previous,
            "iteration {iteration}"
        );
        let result = patch_transaction(&previous, &next, stream_id, 2, 1, &limits);
        if let Some(error) = expected {
            assert_eq!(result.unwrap_err(), error, "iteration {iteration}");
            refused += 1;
            continue;
        }
        let patch = result.unwrap_or_else(|e| panic!("iteration {iteration}: {e:?}"));
        let (begin, spans) = patch_parts(&previous, &next, stream_id, 2, 1).unwrap();
        let oracle = assert_parity(begin, spans, Some(&previous), &limits).unwrap();
        assert_eq!(oracle.messages, patch.messages);
        if chunk_count(&full) > 1 || chunk_count(&patch) > 1 {
            split += 1;
        }
        apply(&mut cache, &patch);
        assert_eq!(
            &cache.current().unwrap().frame,
            &next,
            "iteration {iteration}"
        );
        patched += 1;
    }
    assert!(patched >= 200, "patched {patched}");
    assert!(refused > 0 && split > 0, "refused {refused} split {split}");
}

use proptest::prelude::*;
use proptest::test_runner::RngSeed;

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        rng_seed: RngSeed::Fixed(0x4352_4557_4445_534b),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn prop_invariant_grid_stream_commits_only_complete_transactions_and_recovers(
        steps in prop::collection::vec((0u8..4, any::<u64>()), 2..=16),
    ) {
        let limits = GridLimits::default();
        let mut expected = AppliedFrame { stream_id: 1, seq: 1, frame: dense_frame(11, 3, 5) };
        let mut receiver = TransactionAssembler::new(expected.frame.daemon_epoch.clone(), limits.clone()).unwrap();
        apply(&mut receiver, &full_transaction(&expected.frame, 1, 1, &limits).unwrap());
        prop_assert_eq!(receiver.current(), Some(&expected));

        for (kind, seed) in steps {
            if receiver.is_stale() {
                let old_stream = patch_transaction(
                    &expected.frame, &expected.frame, expected.stream_id, expected.seq + 1, expected.seq, &limits,
                ).unwrap();
                prop_assert_eq!(receiver.push(old_stream.messages[0].clone()), Err(GridError::WrongBase));
                prop_assert_eq!(receiver.current(), Some(&expected));

                expected.stream_id += 1;
                expected.seq = 1;
                apply(&mut receiver, &full_transaction(&expected.frame, expected.stream_id, 1, &limits).unwrap());
                prop_assert_eq!(receiver.current(), Some(&expected));
                prop_assert!(!receiver.is_stale());
            }

            let (next, refusal) = mutate(&mut Lcg(seed), &expected.frame);
            let patch = patch_transaction(
                &expected.frame, &next, expected.stream_id, expected.seq + 1, expected.seq, &limits,
            );
            if let Some(refusal) = refusal {
                prop_assert_eq!(patch.unwrap_err(), refusal);
                continue;
            }
            let patch = patch.unwrap();
            let mut bytes = Vec::new();
            for mut message in patch.messages {
                if let GridServerMessage::SnapshotEnd(end) = &mut message {
                    if kind == 2 {
                        end.cells += 1;
                    } else if kind == 3 {
                        break;
                    }
                }
                prop_assert!(fits_frame(&message, limits.frame_bytes));
                write_frame(&mut bytes, &message, limits.frame_bytes).unwrap();
            }

            let mut remaining = bytes.as_slice();
            let mut committed = false;
            while !remaining.is_empty() {
                let message = read_frame(&mut remaining, limits.frame_bytes).unwrap();
                if matches!(message, GridServerMessage::SnapshotEnd(_)) {
                    if kind == 2 {
                        prop_assert_eq!(receiver.push(message), Err(GridError::MissingChunk));
                    } else {
                        expected.seq += 1;
                        prop_assert_eq!(receiver.push(message), Ok(Some(AppliedTransaction {
                            stream_id: expected.stream_id, seq: expected.seq,
                        })));
                        committed = true;
                    }
                } else {
                    prop_assert_eq!(receiver.push(message), Ok(None));
                }
                if !committed {
                    prop_assert_eq!(receiver.current(), Some(&expected));
                }
            }
            if kind == 3 {
                prop_assert_eq!(receiver.finish_eof(), Err(GridError::IncompleteTransaction));
            }
            prop_assert_eq!(committed, kind < 2);
            prop_assert_eq!(receiver.is_stale(), kind >= 2);
            if committed {
                expected.frame = next;
            }
            prop_assert_eq!(receiver.current(), Some(&expected));
            assert_wire_cache(&receiver);
        }
    }
}

#[test]
#[ignore = "COUNTEREXAMPLE: INV-GRID-04"]
fn counterexample_grid_frame_requires_the_active_pane_to_belong_to_the_active_tab() {
    let limits = GridLimits::default();
    let mut frame = dense_frame(11, 1, 2);
    frame.tabs.push(TabMeta {
        tab_id: 102,
        workspace_id: 1,
        title: "other".into(),
        state: None,
    });
    assert!(frame.validate(&limits).is_ok());
    frame.active_tab = Some(102);
    assert!(
        frame.validate(&limits).is_err(),
        "the active pane still belongs to tab 101"
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(0x4352_4557_4445_534b),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Removing embedded paste terminators cannot create a new terminator at a
    /// join. This uses only inert synthetic text (fd2afb0).
    #[test]
    fn prop_protocol_paste_removes_markers_to_a_fixed_point(
        text in "[a-z界]{1,24}",
        nesting in 1usize..25,
    ) {
        let wrapped = format!("{}\x1b[201~{}", "\x1b[20".repeat(nesting), "1~".repeat(nesting));
        let input = format!("{text}{wrapped}{text}");
        let expected = format!("{text}{text}");
        let cleaned = strip_paste_end(&input);
        prop_assert_eq!(cleaned, expected);
    }

    /// Cursor-only patches preserve the grid without re-encoding the baseline
    /// frame whose cursor they change (51421ef).
    #[test]
    fn prop_protocol_cursor_patch_does_not_reencode_the_frame(
        seed in any::<u64>(),
        rows in 5u16..8,
        cols in 8u16..13,
        step in 1u16..8,
    ) {
        let limits = GridLimits::default();
        let baseline = dense_frame(seed, rows, cols);
        let mut cache = TransactionAssembler::new(baseline.daemon_epoch.clone(), limits.clone()).unwrap();
        for message in full_transaction(&baseline, 1, 1, &limits).unwrap().messages {
            cache.push(message).unwrap();
        }
        let mut next = baseline.clone();
        next.view_revision = 2;
        next.panes[0].cursor.col = (next.panes[0].cursor.col + step) % cols;
        let patch = patch_transaction(&baseline, &next, 1, 2, 1, &limits).unwrap();
        prop_assert_eq!(chunk_count(&patch), 0);
        let full_size = serde_json::to_vec(&baseline).unwrap().len();
        ENCODED_BYTES.with(|bytes| bytes.set(0));
        let mut applied = None;
        for message in patch.messages {
            applied = cache.push(message).unwrap().or(applied);
        }
        let measured = ENCODED_BYTES.with(|bytes| bytes.replace(0));
        let wanted = AppliedTransaction { stream_id: 1, seq: 2 };
        prop_assert_eq!(applied, Some(wanted));
        prop_assert!(measured < full_size, "patch encoded {} bytes, frame is {}", measured, full_size);
        prop_assert_eq!(&cache.current().unwrap().frame, &next);
    }
}

#[test]
fn applying_a_one_row_patch_does_not_encode_the_whole_frame() {
    let limits = GridLimits::default();
    let previous = dense_frame(42, 50, 120);
    let mut next = previous.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    next.panes[0].row_data[25].cells[3] = GridCell {
        text: "Z".into(),
        ..GridCell::default()
    };
    normalize_row(&mut next.panes[0].row_data[25].cells);
    let frame_json = serde_json::to_vec(&previous).unwrap().len();
    let full = full_transaction(&previous, 10, 1, &limits).unwrap();
    let patch = patch_transaction(&previous, &next, 10, 2, 1, &limits).unwrap();
    let mut cache = TransactionAssembler::new(previous.daemon_epoch.clone(), limits).unwrap();
    for message in full.messages {
        cache.push(message).unwrap();
    }
    ENCODED_BYTES.with(|bytes| bytes.set(0));
    let mut applied = None;
    for message in patch.messages {
        applied = cache.push(message).unwrap().or(applied);
    }
    let measured = ENCODED_BYTES.with(|bytes| bytes.replace(0));
    assert!(applied.is_some());
    assert!(
        measured * 20 < frame_json,
        "patch apply encoded {measured} bytes; whole frame is {frame_json}"
    );
    assert_eq!(&cache.current().unwrap().frame, &next);
    assert_wire_cache(&cache);
}

#[test]
fn patch_begin_staging_rejection_matches_whole_frame_encode_exactly() {
    let previous = dense_frame(9, 20, 60);
    let mut next = previous.clone();
    next.view_revision = 2;
    next.panes[0].cursor.col = (previous.panes[0].cursor.col + 1) % 60;
    let limits = GridLimits::default();
    let patch = patch_transaction(&previous, &next, 10, 2, 1, &limits).unwrap();
    let GridServerMessage::SnapshotBegin(begin) = &patch.messages[0] else {
        panic!("expected begin");
    };
    // The pre-cache formula: header memory + whole applied frame encode + incoming Begin.
    let needed = frame_memory(&begin.frame).unwrap()
        + encoded_size(&previous, usize::MAX).unwrap()
        + encoded_size(&patch.messages[0], usize::MAX).unwrap();
    let end_bytes = encoded_size(&patch.messages[1], usize::MAX).unwrap();
    for (staging, accepted) in [(needed - 1, false), (needed + end_bytes, true)] {
        let mut cache =
            TransactionAssembler::new(previous.daemon_epoch.clone(), limits.clone()).unwrap();
        apply(
            &mut cache,
            &full_transaction(&previous, 10, 1, &limits).unwrap(),
        );
        cache.limits.staging_bytes = staging as u32;
        let begin = cache.push(patch.messages[0].clone());
        if accepted {
            assert_eq!(begin, Ok(None));
            assert!(cache.push(patch.messages[1].clone()).unwrap().is_some());
            assert_eq!(&cache.current().unwrap().frame, &next);
        } else {
            assert_eq!(begin, Err(GridError::LimitExceeded));
            assert!(cache.is_stale());
            assert_eq!(&cache.current().unwrap().frame, &previous);
        }
    }
}

#[test]
fn failed_patch_after_rows_were_touched_keeps_the_applied_frame() {
    let limits = small_limits();
    let previous = dense_frame(21, 8, 40);
    let mut next = previous.clone();
    next.view_revision = 2;
    next.panes[0].revision = 2;
    for row in &mut next.panes[0].row_data {
        row.cells = random_cells(&mut Lcg(u64::from(row.row) + 900), 40);
    }
    let patch = patch_transaction(&previous, &next, 10, 2, 1, &limits).unwrap();
    assert!(chunk_count(&patch) > 1);
    let mut cache =
        TransactionAssembler::new(previous.daemon_epoch.clone(), limits.clone()).unwrap();
    apply(
        &mut cache,
        &full_transaction(&previous, 10, 1, &limits).unwrap(),
    );
    // Apply every chunk, then a SnapshotEnd with a wrong cell count.
    let (end, body) = patch.messages.split_last().unwrap();
    for message in body {
        assert_eq!(cache.push(message.clone()), Ok(None));
    }
    let GridServerMessage::SnapshotEnd(mut end) = end.clone() else {
        panic!("expected end");
    };
    end.cells += 1;
    assert_eq!(
        cache.push(GridServerMessage::SnapshotEnd(end)),
        Err(GridError::MissingChunk)
    );
    assert!(cache.is_stale());
    assert_eq!(&cache.current().unwrap().frame, &previous);
    assert_wire_cache(&cache);
    // A fresh full stream recovers, and the cache tracks it.
    apply(
        &mut cache,
        &full_transaction(&next, 11, 1, &limits).unwrap(),
    );
    assert_eq!(&cache.current().unwrap().frame, &next);
}
