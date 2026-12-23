use super::*;
use std::collections::BTreeSet;

const MESSAGE_WIRE_OVERHEAD: usize = ENVELOPE_RESERVE + 4;

#[derive(Clone, Debug)]
pub struct DisplayTransaction {
    pub stream_id: u64,
    pub seq: u64,
    pub messages: Vec<GridServerMessage>,
    pub wire_bytes: usize,
}

impl DisplayTransaction {
    /// Bytes charged by the receiver while staging these messages.
    ///
    /// Transaction builders count compact message JSON plus a fixed allowance per message.
    /// The assembler counts the compact JSON, declared frame memory, and (for a patch)
    /// the acknowledged frame's JSON size.
    pub fn staging_bytes(&self, applied_frame_bytes: usize) -> Result<usize, GridError> {
        let (memory, kind) = match self.messages.first() {
            Some(GridServerMessage::SnapshotBegin(begin)) => {
                (frame_memory(&begin.frame)?, begin.kind)
            }
            Some(GridServerMessage::PackedBegin(begin)) => (begin.declared_memory, begin.kind),
            _ => return Err(GridError::InvalidRequest),
        };
        let overhead = self
            .messages
            .len()
            .checked_mul(MESSAGE_WIRE_OVERHEAD)
            .ok_or(GridError::LimitExceeded)?;
        let payload = self
            .wire_bytes
            .checked_sub(overhead)
            .ok_or(GridError::LimitExceeded)?;
        let applied = match kind {
            TransactionKind::Patch => applied_frame_bytes,
            TransactionKind::Full => 0,
        };
        memory
            .checked_add(applied)
            .and_then(|bytes| bytes.checked_add(payload))
            .ok_or(GridError::LimitExceeded)
    }
}

/// Builds the full transaction for `frame` after validating it against `limits`.
pub fn full_transaction(
    frame: &GridFrame,
    stream_id: u64,
    seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    if seq != 1 || stream_id == 0 {
        return Err(GridError::WrongSequence);
    }
    frame.validate(limits)?;
    full_transaction_prevalidated(frame, stream_id, seq, limits)
}

/// [`full_transaction`] without re-running [`GridFrame::validate`].
///
/// Precondition: `frame.validate(limits)` has already returned `Ok(())` for these same
/// `limits` (for example while the hub prepared the frame). The output is identical to
/// [`full_transaction`] for such a frame; for an unvalidated frame it may be a
/// transaction the receiver rejects, or a panic.
pub fn full_transaction_prevalidated(
    frame: &GridFrame,
    stream_id: u64,
    seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    if seq != 1 || stream_id == 0 {
        return Err(GridError::WrongSequence);
    }
    let (begin, spans) = full_parts(frame, stream_id, seq);
    transaction_messages(begin, spans, None, limits)
}

/// [`full_transaction_prevalidated`] in the forms of the `compact` capability.
pub fn compact_full_transaction_prevalidated(
    frame: &GridFrame,
    stream_id: u64,
    seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    if seq != 1 || stream_id == 0 {
        return Err(GridError::WrongSequence);
    }
    let (begin, spans) = full_parts(frame, stream_id, seq);
    chunked_messages(begin, spans, None, limits, true)
}

/// [`patch_transaction_prevalidated`] in the forms of the `compact` capability.
pub fn compact_patch_transaction_prevalidated(
    previous: &GridFrame,
    next: &GridFrame,
    stream_id: u64,
    seq: u64,
    base_seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    let (begin, spans) = patch_parts(previous, next, stream_id, seq, base_seq)?;
    chunked_messages(begin, spans, Some(previous), limits, true)
}

fn full_parts(frame: &GridFrame, stream_id: u64, seq: u64) -> (SnapshotBegin, Vec<GridSpan>) {
    let spans = frame
        .panes
        .iter()
        .flat_map(|pane| {
            pane.row_data.iter().map(move |row| GridSpan {
                pane_id: pane.pane_id,
                row: row.row,
                col: 0,
                wrapped: row.wrapped,
                cells: row.cells.clone(),
            })
        })
        .collect();
    let begin = SnapshotBegin {
        stream_id,
        seq,
        base_seq: None,
        daemon_epoch: frame.daemon_epoch.clone(),
        view_revision: frame.view_revision,
        kind: TransactionKind::Full,
        frame: frame.header(),
        replaced_panes: frame.panes.iter().map(|p| p.pane_id).collect(),
        removed_panes: Vec::new(),
    };
    (begin, spans)
}

/// Diff only against the acknowledged baseline; a changed epoch/size is a full pane replacement.
/// Validates both frames against `limits` first.
pub fn patch_transaction(
    previous: &GridFrame,
    next: &GridFrame,
    stream_id: u64,
    seq: u64,
    base_seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    previous.validate(limits)?;
    next.validate(limits)?;
    patch_transaction_prevalidated(previous, next, stream_id, seq, base_seq, limits)
}

/// [`patch_transaction`] without re-running [`GridFrame::validate`].
///
/// Precondition: both `previous.validate(limits)` and `next.validate(limits)` have
/// already returned `Ok(())` for these same `limits`. The output is identical to
/// [`patch_transaction`] for such frames; for unvalidated frames it may be a
/// transaction the receiver rejects, or a panic.
pub fn patch_transaction_prevalidated(
    previous: &GridFrame,
    next: &GridFrame,
    stream_id: u64,
    seq: u64,
    base_seq: u64,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    let (begin, spans) = patch_parts(previous, next, stream_id, seq, base_seq)?;
    transaction_messages(begin, spans, Some(previous), limits)
}

fn patch_parts(
    previous: &GridFrame,
    next: &GridFrame,
    stream_id: u64,
    seq: u64,
    base_seq: u64,
) -> Result<(SnapshotBegin, Vec<GridSpan>), GridError> {
    if stream_id == 0 || base_seq.checked_add(1) != Some(seq) {
        return Err(GridError::WrongSequence);
    }
    if previous.daemon_epoch != next.daemon_epoch {
        return Err(GridError::WrongEpoch);
    }
    if next.view_revision < previous.view_revision {
        return Err(GridError::WrongSequence);
    }
    let mut spans = Vec::new();
    let mut replaced_panes = Vec::new();
    for pane in &next.panes {
        let old = previous
            .panes
            .iter()
            .find(|old| old.pane_id == pane.pane_id);
        let replacement = old.is_none_or(|old| {
            old.grid_epoch != pane.grid_epoch || old.rows != pane.rows || old.cols != pane.cols
        });
        if replacement {
            replaced_panes.push(pane.pane_id);
        }
        if let Some(old) = old
            && (pane.revision < old.revision
                || ((old.rows != pane.rows
                    || old.cols != pane.cols
                    || old.modes.alternate_screen != pane.modes.alternate_screen)
                    && old.grid_epoch == pane.grid_epoch))
        {
            return Err(GridError::WrongEpoch);
        }
        for row in &pane.row_data {
            if replacement {
                spans.push(GridSpan {
                    pane_id: pane.pane_id,
                    row: row.row,
                    col: 0,
                    wrapped: row.wrapped,
                    cells: row.cells.clone(),
                });
                continue;
            }
            let old_row = &old.ok_or(GridError::InvalidRequest)?.row_data[usize::from(row.row)];
            let first = row
                .cells
                .iter()
                .zip(&old_row.cells)
                .position(|(a, b)| a != b);
            if let Some(mut start) = first {
                let mut end = row
                    .cells
                    .iter()
                    .zip(&old_row.cells)
                    .rposition(|(a, b)| a != b)
                    .unwrap_or(start)
                    + 1;
                if row.cells[start].width == 0 || old_row.cells[start].width == 0 {
                    start -= 1;
                }
                if row.cells[end - 1].width == 2 || old_row.cells[end - 1].width == 2 {
                    end += 1;
                }
                spans.push(GridSpan {
                    pane_id: pane.pane_id,
                    row: row.row,
                    col: start as u16,
                    wrapped: row.wrapped,
                    cells: row.cells[start..end].to_vec(),
                });
            } else if row.wrapped != old_row.wrapped {
                spans.push(GridSpan {
                    pane_id: pane.pane_id,
                    row: row.row,
                    col: 0,
                    wrapped: row.wrapped,
                    cells: Vec::new(),
                });
            }
        }
    }
    let removed_panes = previous
        .panes
        .iter()
        .filter(|old| !next.panes.iter().any(|p| p.pane_id == old.pane_id))
        .map(|p| p.pane_id)
        .collect();
    let begin = SnapshotBegin {
        stream_id,
        seq,
        base_seq: Some(base_seq),
        daemon_epoch: next.daemon_epoch.clone(),
        view_revision: next.view_revision,
        kind: TransactionKind::Patch,
        frame: next.header(),
        replaced_panes,
        removed_panes,
    };
    Ok((begin, spans))
}

/// Encoded size of the chunk message with no spans. A chunk holding spans `s1..sn`
/// encodes as `{"type":"snapshot_chunk","data":{...,"spans":[s1,...,sn]}}` in compact
/// JSON, so its size is this base plus each span's own size plus `n - 1` commas.
fn empty_chunk_size(
    stream_id: u64,
    seq: u64,
    index: u32,
    compact: bool,
) -> Result<usize, GridError> {
    let empty = ChunkSpans::default().message(stream_id, seq, index, compact);
    // Tiny and bounded; a base above the budget simply makes every span fail to fit.
    encoded_size(&empty, usize::MAX)
}

/// The spans collected for the next chunk, in whichever form the client reads.
#[derive(Default)]
struct ChunkSpans {
    plain: Vec<GridSpan>,
    packed: Vec<PackedSpan>,
}

impl ChunkSpans {
    fn is_empty(&self) -> bool {
        self.plain.is_empty() && self.packed.is_empty()
    }

    fn message(self, stream_id: u64, seq: u64, index: u32, compact: bool) -> GridServerMessage {
        if compact {
            GridServerMessage::PackedChunk(PackedChunk {
                stream_id,
                seq,
                index,
                spans: self.packed,
            })
        } else {
            GridServerMessage::SnapshotChunk(SnapshotChunk {
                stream_id,
                seq,
                index,
                spans: self.plain,
            })
        }
    }
}

fn transaction_messages(
    begin: SnapshotBegin,
    spans: Vec<GridSpan>,
    previous: Option<&GridFrame>,
    limits: &GridLimits,
) -> Result<DisplayTransaction, GridError> {
    chunked_messages(begin, spans, previous, limits, false)
}

fn chunked_messages(
    begin: SnapshotBegin,
    spans: Vec<GridSpan>,
    previous: Option<&GridFrame>,
    limits: &GridLimits,
    compact: bool,
) -> Result<DisplayTransaction, GridError> {
    let budget = limits.frame_bytes as usize - ENVELOPE_RESERVE;
    let (stream_id, seq) = (begin.stream_id, begin.seq);
    let first = if compact {
        GridServerMessage::PackedBegin(PackedBegin::pack(begin.clone(), previous)?)
    } else {
        GridServerMessage::SnapshotBegin(begin.clone())
    };
    let mut messages = vec![first];
    let mut wire_bytes = encoded_size(&messages[0], budget)? + MESSAGE_WIRE_OVERHEAD;
    let mut chunk = ChunkSpans::default();
    let mut index = 0u32;
    // Running encoded size of the chunk message: each span is measured once instead of
    // re-serializing the whole chunk per span.
    let mut chunk_bytes = empty_chunk_size(stream_id, seq, index, compact)?;
    let mut cells = 0u64;
    // Split a large row at whole-wide-pair boundaries; never assume it fits a frame.
    let mut pending: std::collections::VecDeque<GridSpan> = spans.into();
    while let Some(mut span) = pending.pop_front() {
        let separator = usize::from(!chunk.is_empty());
        let packed = compact.then(|| PackedSpan::pack(&span));
        let size = match &packed {
            Some(packed) => encoded_size(packed, budget),
            None => encoded_size(&span, budget),
        };
        let grown = size
            .ok()
            .and_then(|size| chunk_bytes.checked_add(separator)?.checked_add(size))
            .filter(|size| *size <= budget);
        if let Some(grown) = grown {
            cells += span.cells.len() as u64;
            match packed {
                Some(packed) => chunk.packed.push(packed),
                None => chunk.plain.push(span),
            }
            chunk_bytes = grown;
        } else if !chunk.is_empty() {
            wire_bytes += chunk_bytes + MESSAGE_WIRE_OVERHEAD;
            let full = std::mem::take(&mut chunk);
            messages.push(full.message(stream_id, seq, index, compact));
            index = index.checked_add(1).ok_or(GridError::LimitExceeded)?;
            chunk_bytes = empty_chunk_size(stream_id, seq, index, compact)?;
            pending.push_front(span);
        } else {
            let mut middle = span.cells.len() / 2;
            let old_row = previous
                .and_then(|frame| frame.panes.iter().find(|p| p.pane_id == span.pane_id))
                .filter(|_| !begin.replaced_panes.contains(&span.pane_id))
                .map(|p| &p.row_data[usize::from(span.row)]);
            while middle > 0
                && (span.cells[middle].width == 0
                    || old_row
                        .is_some_and(|row| row.cells[usize::from(span.col) + middle].width == 0))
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
        if wire_bytes > limits.pending_bytes as usize || wire_bytes > limits.staging_bytes as usize
        {
            return Err(GridError::LimitExceeded);
        }
    }
    if !chunk.is_empty() {
        wire_bytes += chunk_bytes + MESSAGE_WIRE_OVERHEAD;
        messages.push(chunk.message(stream_id, seq, index, compact));
    }
    let chunks = u32::try_from(messages.len() - 1).map_err(|_| GridError::LimitExceeded)?;
    let end = GridServerMessage::SnapshotEnd(SnapshotEnd {
        stream_id,
        seq,
        chunks,
        panes: begin.frame.panes.len() as u16,
        cells,
    });
    wire_bytes += encoded_size(&end, budget)? + MESSAGE_WIRE_OVERHEAD;
    if wire_bytes > limits.pending_bytes as usize || wire_bytes > limits.staging_bytes as usize {
        return Err(GridError::LimitExceeded);
    }
    messages.push(end);
    Ok(DisplayTransaction {
        stream_id,
        seq,
        messages,
        wire_bytes,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedFrame {
    pub stream_id: u64,
    pub seq: u64,
    pub frame: GridFrame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedTransaction {
    pub stream_id: u64,
    pub seq: u64,
}

struct StagedPane {
    seen: Vec<bool>,
    wraps: Vec<Option<bool>>,
    replacement: bool,
    /// Rows written by this transaction. `None` is an untouched row of a kept pane: it is
    /// cloned from the applied frame only when a span first touches it, and otherwise
    /// moved (never cloned) from the applied frame on commit.
    rows: Vec<Option<GridRow>>,
    /// Index of this kept pane in the applied frame; `None` for a replacement.
    old_index: Option<usize>,
}

/// `validate_pane` for a staged pane whose untouched rows are byte-identical copies of
/// rows that already passed `validate_pane` (same limits, same index, same width) when
/// the applied frame was committed, so only written rows need checking.
fn validate_staged_pane(
    pane: &PaneGrid,
    coverage: &StagedPane,
    limits: &GridLimits,
) -> Result<(), GridError> {
    validate_geometry(pane.rows, pane.cols, limits)?;
    if pane.cursor.row >= pane.rows
        || pane.cursor.col > pane.cols
        || coverage.rows.len() != usize::from(pane.rows)
    {
        return Err(GridError::InvalidGeometry);
    }
    for (index, row) in coverage.rows.iter().enumerate() {
        let Some(row) = row else { continue };
        if usize::from(row.row) != index || row.cells.len() != usize::from(pane.cols) {
            return Err(GridError::InvalidGeometry);
        }
        validate_cells(&row.cells, limits)?;
    }
    Ok(())
}
struct StagedTransaction {
    begin: SnapshotBegin,
    frame: GridFrame,
    coverage: Vec<StagedPane>,
    next_chunk: u32,
    cells: u64,
    bytes: usize,
}

pub struct TransactionAssembler {
    daemon_epoch: String,
    pub(super) limits: GridLimits,
    current: Option<AppliedFrame>,
    /// Exact compact-JSON size of `current.frame`, so a Patch Begin's staging check needs
    /// no whole-frame encode. Kept per row (`current_row_wire[pane][row]`) so a commit
    /// re-measures only the rows it wrote.
    current_wire: usize,
    current_row_wire: Vec<Vec<usize>>,
    staged: Option<StagedTransaction>,
    stale: bool,
}

impl TransactionAssembler {
    pub fn new(daemon_epoch: String, limits: GridLimits) -> Result<Self, GridError> {
        bounded_string(&daemon_epoch)?;
        limits.validate()?;
        Ok(Self {
            daemon_epoch,
            limits,
            current: None,
            current_wire: 0,
            current_row_wire: Vec::new(),
            staged: None,
            stale: true,
        })
    }
    pub fn current(&self) -> Option<&AppliedFrame> {
        self.current.as_ref()
    }
    pub fn is_stale(&self) -> bool {
        self.stale
    }
    pub fn finish_eof(&mut self) -> Result<(), GridError> {
        self.staged = None;
        self.stale = true;
        Err(GridError::IncompleteTransaction)
    }
    pub fn resync_request(&self, request_id: u64, reason: GridError) -> GridClientMessage {
        GridClientMessage::Resync {
            request_id,
            last_applied_seq: self.current.as_ref().map(|f| f.seq),
            reason,
        }
    }

    pub fn push(
        &mut self,
        message: GridServerMessage,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let encoded = encoded_size(&message, self.message_budget());
        self.accept(message, encoded)
    }

    /// [`Self::push`] for a message whose compact JSON length the caller read off the wire,
    /// so it is not serialized again to learn it.
    pub fn push_received(
        &mut self,
        message: GridServerMessage,
        encoded_bytes: usize,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let encoded = (encoded_bytes <= self.message_budget())
            .then_some(encoded_bytes)
            .ok_or(GridError::LimitExceeded);
        self.accept(message, encoded)
    }

    fn message_budget(&self) -> usize {
        self.limits.frame_bytes as usize - ENVELOPE_RESERVE
    }

    fn accept(
        &mut self,
        message: GridServerMessage,
        encoded: Result<usize, GridError>,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let result = encoded.and_then(|bytes| self.push_inner(message, bytes));
        if result.is_err() {
            self.staged = None;
            self.stale = true;
        }
        result
    }

    fn push_inner(
        &mut self,
        message: GridServerMessage,
        incoming_bytes: usize,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        match message {
            GridServerMessage::SnapshotBegin(begin) => self.begin(begin, incoming_bytes),
            GridServerMessage::PackedBegin(packed) => {
                let current = self.current.as_ref().map(|applied| &applied.frame);
                let begin = packed.unpack(current, self.limits.max_panes)?;
                self.begin(begin, incoming_bytes)
            }
            GridServerMessage::SnapshotChunk(chunk) => self.chunk(
                (chunk.stream_id, chunk.seq, chunk.index),
                chunk.spans.len(),
                chunk.spans.into_iter().map(Ok),
                incoming_bytes,
            ),
            GridServerMessage::PackedChunk(chunk) => {
                // A span covers part of one row, so it never expands past the widest one.
                let columns = usize::from(self.limits.max_cols);
                self.chunk(
                    (chunk.stream_id, chunk.seq, chunk.index),
                    chunk.spans.len(),
                    chunk.spans.into_iter().map(|span| span.unpack(columns)),
                    incoming_bytes,
                )
            }
            GridServerMessage::SnapshotEnd(end) => self.end(end, incoming_bytes),
            GridServerMessage::ResyncRequired(reason) => Err(reason),
            _ => Err(GridError::UnexpectedMessage),
        }
    }

    fn begin(
        &mut self,
        begin: SnapshotBegin,
        incoming_bytes: usize,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        if self.staged.is_some() {
            return Err(GridError::IncompleteTransaction);
        }
        if begin.daemon_epoch != self.daemon_epoch {
            return Err(GridError::WrongEpoch);
        }
        validate_header(&begin.frame, &self.limits)?;
        let replacement: BTreeSet<_> = begin.replaced_panes.iter().copied().collect();
        let removed: BTreeSet<_> = begin.removed_panes.iter().copied().collect();
        let pane_ids: BTreeSet<_> = begin.frame.panes.iter().map(|p| p.pane_id).collect();
        if replacement.len() != begin.replaced_panes.len()
            || removed.len() != begin.removed_panes.len()
            || !replacement.is_subset(&pane_ids)
            || !removed.is_disjoint(&pane_ids)
        {
            return Err(GridError::InvalidRequest);
        }
        match begin.kind {
            TransactionKind::Full => {
                if begin.base_seq.is_some()
                    || begin.seq != 1
                    || begin.stream_id == 0
                    || replacement != pane_ids
                    || !removed.is_empty()
                    || self
                        .current
                        .as_ref()
                        .is_some_and(|f| f.stream_id == begin.stream_id)
                {
                    return Err(GridError::WrongSequence);
                }
            }
            TransactionKind::Patch => {
                let old = self
                    .current
                    .as_ref()
                    .filter(|_| !self.stale)
                    .ok_or(GridError::WrongBase)?;
                if begin.stream_id != old.stream_id || begin.base_seq != Some(old.seq) {
                    return Err(GridError::WrongBase);
                }
                if old.seq.checked_add(1) != Some(begin.seq)
                    || begin.view_revision < old.frame.view_revision
                {
                    return Err(GridError::WrongSequence);
                }
                let expected_removed: BTreeSet<_> = old
                    .frame
                    .panes
                    .iter()
                    .filter(|p| !pane_ids.contains(&p.pane_id))
                    .map(|p| p.pane_id)
                    .collect();
                if expected_removed != removed {
                    return Err(GridError::InvalidRequest);
                }
            }
        }
        let memory = frame_memory(&begin.frame)?;
        // Same value and rejection as encoding the applied frame against
        // `staging_bytes`, from the size cached when it was committed.
        let old_wire = if begin.kind == TransactionKind::Patch && self.current.is_some() {
            if self.current_wire > self.limits.staging_bytes as usize {
                return Err(GridError::LimitExceeded);
            }
            self.current_wire
        } else {
            0
        };
        let bytes = memory
            .checked_add(old_wire)
            .and_then(|n| n.checked_add(incoming_bytes))
            .filter(|n| *n <= self.limits.staging_bytes as usize)
            .ok_or(GridError::LimitExceeded)?;
        let mut panes = Vec::with_capacity(begin.frame.panes.len());
        let mut coverage = Vec::with_capacity(begin.frame.panes.len());
        for header in &begin.frame.panes {
            let old_index = self.current.as_ref().and_then(|f| {
                f.frame
                    .panes
                    .iter()
                    .position(|p| p.pane_id == header.pane_id)
            });
            let old =
                old_index.and_then(|index| self.current.as_ref().map(|f| &f.frame.panes[index]));
            let replacing = replacement.contains(&header.pane_id);
            if begin.kind == TransactionKind::Patch {
                if let Some(old) = old {
                    if header.revision < old.revision
                        || ((!replacing || old.grid_epoch == header.grid_epoch)
                            && (old.rows != header.rows || old.cols != header.cols))
                        || (!replacing && old.grid_epoch != header.grid_epoch)
                        || (old.grid_epoch == header.grid_epoch
                            && old.modes.alternate_screen != header.modes.alternate_screen)
                    {
                        return Err(GridError::WrongEpoch);
                    }
                } else if !replacing {
                    return Err(GridError::WrongEpoch);
                }
            }
            let rows = if replacing {
                (0..header.rows)
                    .map(|row| {
                        Some(GridRow {
                            row,
                            wrapped: false,
                            cells: vec![GridCell::default(); usize::from(header.cols)],
                        })
                    })
                    .collect()
            } else {
                let old = old.ok_or(GridError::WrongBase)?;
                if old.row_data.len() != usize::from(header.rows) {
                    return Err(GridError::WrongBase);
                }
                vec![None; usize::from(header.rows)]
            };
            panes.push(PaneGrid {
                pane_id: header.pane_id,
                grid_epoch: header.grid_epoch,
                revision: header.revision,
                rows: header.rows,
                cols: header.cols,
                cursor: header.cursor,
                modes: header.modes,
                history: header.history,
                row_data: Vec::new(),
            });
            coverage.push(StagedPane {
                seen: vec![false; usize::from(header.rows) * usize::from(header.cols)],
                wraps: vec![None; usize::from(header.rows)],
                replacement: replacing,
                rows,
                old_index: old_index.filter(|_| !replacing),
            });
        }
        let header = &begin.frame;
        let frame = GridFrame {
            daemon_epoch: begin.daemon_epoch.clone(),
            view_revision: begin.view_revision,
            viewport: header.viewport,
            workspaces: header.workspaces.clone(),
            tabs: header.tabs.clone(),
            pane_metadata: header.pane_metadata.clone(),
            active_workspace: header.active_workspace,
            active_tab: header.active_tab,
            active_pane: header.active_pane,
            focus: header.focus,
            layouts: header.layouts.clone(),
            panes,
        };
        self.staged = Some(StagedTransaction {
            begin,
            frame,
            coverage,
            next_chunk: 0,
            cells: 0,
            bytes,
        });
        Ok(None)
    }

    /// Apply one chunk, plain or packed. Spans are expanded one at a time, so a repeated
    /// span is refused before the next one is built.
    fn chunk(
        &mut self,
        (stream_id, seq, index): (u64, u64, u32),
        count: usize,
        spans: impl Iterator<Item = Result<GridSpan, GridError>>,
        incoming_bytes: usize,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let stage = self.staged.as_mut().ok_or(GridError::UnexpectedMessage)?;
        let current = self.current.as_ref();
        if stream_id != stage.begin.stream_id || seq != stage.begin.seq {
            return Err(GridError::WrongSequence);
        }
        if index != stage.next_chunk || count == 0 {
            return Err(GridError::MissingChunk);
        }
        stage.bytes = stage
            .bytes
            .checked_add(incoming_bytes)
            .filter(|n| *n <= self.limits.staging_bytes as usize)
            .ok_or(GridError::LimitExceeded)?;
        for span in spans {
            let span = span?;
            let pane_index = stage
                .frame
                .panes
                .iter()
                .position(|p| p.pane_id == span.pane_id)
                .ok_or(GridError::StaleTarget)?;
            let pane = &stage.frame.panes[pane_index];
            let coverage = &mut stage.coverage[pane_index];
            let start = usize::from(span.col);
            let end = start
                .checked_add(span.cells.len())
                .ok_or(GridError::InvalidGeometry)?;
            if span.row >= pane.rows
                || start >= usize::from(pane.cols)
                || end > usize::from(pane.cols)
                || (span.cells.is_empty() && (span.col != 0 || coverage.replacement))
            {
                return Err(GridError::InvalidGeometry);
            }
            validate_cells(&span.cells, &self.limits)?;
            let row = match &mut coverage.rows[usize::from(span.row)] {
                Some(row) => row,
                slot => {
                    let old = current
                        .zip(coverage.old_index)
                        .and_then(|(f, index)| f.frame.panes.get(index))
                        .and_then(|p| p.row_data.get(usize::from(span.row)))
                        .ok_or(GridError::WrongBase)?;
                    slot.insert(old.clone())
                }
            };
            let row_base = usize::from(span.row) * usize::from(pane.cols);
            if coverage.seen[row_base + start..row_base + end]
                .iter()
                .any(|seen| *seen)
            {
                return Err(GridError::OverlappingSpan);
            }
            if !coverage.replacement
                && !span.cells.is_empty()
                && (row.cells[start].width == 0 || row.cells[end - 1].width == 2)
            {
                return Err(GridError::InvalidWidePair);
            }
            let wrap = &mut coverage.wraps[usize::from(span.row)];
            if wrap.is_some_and(|value| value != span.wrapped) {
                return Err(GridError::OverlappingSpan);
            }
            *wrap = Some(span.wrapped);
            row.wrapped = span.wrapped;
            stage.cells += span.cells.len() as u64;
            row.cells[start..end].clone_from_slice(&span.cells);
            coverage.seen[row_base + start..row_base + end].fill(true);
        }
        stage.next_chunk = stage
            .next_chunk
            .checked_add(1)
            .ok_or(GridError::LimitExceeded)?;
        Ok(None)
    }

    fn end(
        &mut self,
        end: SnapshotEnd,
        incoming_bytes: usize,
    ) -> Result<Option<AppliedTransaction>, GridError> {
        let stage = self.staged.take().ok_or(GridError::UnexpectedMessage)?;
        if stage
            .bytes
            .checked_add(incoming_bytes)
            .is_none_or(|bytes| bytes > self.limits.staging_bytes as usize)
        {
            return Err(GridError::LimitExceeded);
        }
        if end.stream_id != stage.begin.stream_id || end.seq != stage.begin.seq {
            return Err(GridError::WrongSequence);
        }
        if end.chunks != stage.next_chunk
            || end.cells != stage.cells
            || usize::from(end.panes) != stage.frame.panes.len()
        {
            return Err(GridError::MissingChunk);
        }
        for coverage in &stage.coverage {
            if coverage.replacement
                && (coverage.seen.iter().any(|seen| !seen)
                    || coverage.wraps.iter().any(Option::is_none))
            {
                return Err(GridError::MissingChunk);
            }
        }
        for (pane, coverage) in stage.frame.panes.iter().zip(&stage.coverage) {
            validate_staged_pane(pane, coverage, &self.limits)?;
        }
        // Measure only what changed, before touching the applied frame, so every
        // fallible step happens while the previous frame is still intact.
        let skeleton = encoded_size(&stage.frame, usize::MAX)?;
        let mut written = Vec::with_capacity(stage.coverage.len());
        for coverage in &stage.coverage {
            if let Some(index) = coverage.old_index
                && (self.current_row_wire.get(index).map(Vec::len) != Some(coverage.rows.len())
                    || self
                        .current
                        .as_ref()
                        .and_then(|f| f.frame.panes.get(index))
                        .map(|p| p.row_data.len())
                        != Some(coverage.rows.len()))
            {
                return Err(GridError::WrongBase);
            }
            written.push(
                coverage
                    .rows
                    .iter()
                    .map(|row| row.as_ref().map(size::row_len))
                    .collect::<Vec<_>>(),
            );
        }
        // Infallible from here: move untouched rows out of the applied frame.
        let mut old = self.current.take();
        let mut old_row_wire = std::mem::take(&mut self.current_row_wire);
        let mut frame = stage.frame;
        let mut total = skeleton;
        let mut row_wire = Vec::with_capacity(frame.panes.len());
        for ((pane, coverage), written) in frame.panes.iter_mut().zip(stage.coverage).zip(written) {
            let (old_rows, old_sizes) = match (coverage.old_index, old.as_mut()) {
                (Some(index), Some(f)) => (
                    std::mem::take(&mut f.frame.panes[index].row_data),
                    std::mem::take(&mut old_row_wire[index]),
                ),
                _ => (Vec::new(), Vec::new()),
            };
            let mut old_rows = old_rows.into_iter();
            let mut old_sizes = old_sizes.into_iter();
            let mut sizes = Vec::with_capacity(coverage.rows.len());
            pane.row_data.reserve_exact(coverage.rows.len());
            for (slot, size) in coverage.rows.into_iter().zip(written) {
                let (old_row, old_size) = (old_rows.next(), old_sizes.next());
                if let (Some(row), Some(size)) = (slot.or(old_row), size.or(old_size)) {
                    pane.row_data.push(row);
                    sizes.push(size);
                }
            }
            // `"row_data":[]` grows by each row plus the commas between rows.
            total += sizes.iter().sum::<usize>() + sizes.len().saturating_sub(1);
            row_wire.push(sizes);
        }
        let applied = AppliedTransaction {
            stream_id: end.stream_id,
            seq: end.seq,
        };
        self.current = Some(AppliedFrame {
            stream_id: end.stream_id,
            seq: end.seq,
            frame,
        });
        self.current_wire = total;
        self.current_row_wire = row_wire;
        self.stale = false;
        Ok(Some(applied))
    }
}

#[cfg(test)]
#[path = "transaction_tests.rs"]
mod tests;
