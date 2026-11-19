use super::*;
use std::time::Instant;

/// One in-flight display transaction. Dirty marks coalesce while waiting; no diff chain.
/// Keep the acknowledged frame outside this helper; advance it only after a valid ACK.
pub struct DisplayOutbox {
    limits: GridLimits,
    pending: Option<(DisplayTransaction, Instant)>,
    dirty: bool,
}

impl DisplayOutbox {
    pub fn new(limits: GridLimits) -> Result<Self, GridError> {
        limits.validate()?;
        Ok(Self {
            limits,
            pending: None,
            dirty: false,
        })
    }
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
    pub fn offer(
        &mut self,
        transaction: DisplayTransaction,
        now: Instant,
    ) -> Result<bool, GridError> {
        if self.pending.is_some() {
            self.dirty = true;
            return Ok(false);
        }
        if transaction.wire_bytes > self.limits.pending_bytes as usize {
            return Err(GridError::LimitExceeded);
        }
        self.pending = Some((transaction, now));
        self.dirty = false;
        Ok(true)
    }
    pub fn pending(&self) -> Option<&DisplayTransaction> {
        self.pending.as_ref().map(|(tx, _)| tx)
    }
    pub fn timed_out(&self, now: Instant) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, sent)| now.saturating_duration_since(*sent) >= ACK_TIMEOUT)
    }
    /// Returns whether a newer capture is needed. Invalid ACKs leave the pending frame intact.
    pub fn acknowledge(&mut self, stream_id: u64, seq: u64) -> Result<bool, GridError> {
        let (tx, _) = self.pending.as_ref().ok_or(GridError::WrongSequence)?;
        if tx.stream_id != stream_id || tx.seq != seq {
            return Err(GridError::WrongSequence);
        }
        self.pending = None;
        Ok(std::mem::take(&mut self.dirty))
    }
    pub fn discard_for_resync(&mut self) {
        self.pending = None;
        self.dirty = true;
    }
}
