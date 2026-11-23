//! Publishing of the hub's protocol agent sessions (`GridServerMessage::AgentSessions`) to
//! the clients that negotiated the `agent_sessions` capability.
//!
//! The store bumps its revision on every change a viewer can see, which during streaming is
//! many times a second. A client gets at most one frame per [`MIN_INTERVAL`]; a change that
//! arrives inside the interval is published when it ends, so the latest state is always
//! delivered eventually.
use super::*;
use crewdesk_proto::agent_session::{MIN_FRAME_BYTES, Snapshot};

/// Least time between two frames to one client.
pub(super) const MIN_INTERVAL: Duration = Duration::from_millis(100);

/// Room left in the frame for the `ServerMsg::Grid` / `AgentSessions` wrapping around the
/// snapshot, so a snapshot trimmed to the budget still fits on the wire.
pub(super) const ENVELOPE_RESERVE: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// The client already has this revision.
    Idle,
    Publish,
    /// A newer revision exists but the interval has not ended: look again after this long.
    Wait(Duration),
}

/// One client's publishing state. Pure: the caller supplies the time.
#[derive(Debug, Default)]
pub(super) struct Throttle {
    published: Option<u64>,
    last: Option<Instant>,
}

impl Throttle {
    pub(super) fn step(&self, revision: u64, now: Instant) -> Step {
        if self.published == Some(revision) {
            return Step::Idle;
        }
        match self.last.map(|last| last + MIN_INTERVAL) {
            Some(due) if now < due => Step::Wait(due - now),
            _ => Step::Publish,
        }
    }

    pub(super) fn note(&mut self, revision: u64, now: Instant) {
        self.published = Some(revision);
        self.last = Some(now);
    }
}

#[derive(Debug, Default)]
pub(super) struct Update {
    pub snapshot: Option<Snapshot>,
    /// Wake the worker after this long even if nothing else happens.
    pub retry_in: Option<Duration>,
}

/// The snapshot to send now, if any. The throttle records it as published; the caller drops
/// the connection when the write fails, so there is no retry of one revision.
pub(super) fn agent_sessions_update(
    shared: &Shared,
    throttle: &mut Throttle,
    now: Instant,
    limits: &GridLimits,
) -> Update {
    let mut snapshot = {
        let state = shared.lock().unwrap_or_else(|e| e.into_inner());
        let revision = state.agent_sessions.revision();
        match throttle.step(revision, now) {
            Step::Idle => return Update::default(),
            Step::Wait(after) => {
                return Update {
                    snapshot: None,
                    retry_in: Some(after),
                };
            }
            Step::Publish => {}
        }
        state.agent_sessions.snapshot_tail(state.events.epoch())
    };
    // Trimming serializes the snapshot several times; do it with the hub lock released.
    crate::agent_session::fit_snapshot(
        &mut snapshot,
        (limits.frame_bytes as usize).saturating_sub(ENVELOPE_RESERVE),
    );
    let wire = |snapshot: &Snapshot| {
        ServerMsg::Grid(Box::new(GridServerMessage::AgentSessions(snapshot.clone())))
    };
    if !grid::fits_frame(&wire(&snapshot), limits.frame_bytes) {
        // The store trims to the budget; this is a second line of defence. Sessions stay
        // visible, their transcripts are left out.
        for session in &mut snapshot.sessions {
            session.entries.clear();
            session.truncated = true;
        }
        if !grid::fits_frame(&wire(&snapshot), limits.frame_bytes) {
            // Unreachable above MIN_FRAME_BYTES. A write error would drop the terminal
            // connection, so a view update is skipped instead.
            crate::log!("agent session snapshot does not fit the negotiated frame; skipped");
            throttle.note(snapshot.revision, now);
            return Update::default();
        }
    }
    throttle.note(snapshot.revision, now);
    Update {
        snapshot: Some(snapshot),
        retry_in: None,
    }
}

/// A client whose frames cannot hold a snapshot keeps a working terminal connection and is
/// told so in its welcome: no `agent_sessions` capability.
pub(super) fn withhold_unfit_agent_sessions(welcome: &mut grid::GridWelcome) {
    if (welcome.limits.frame_bytes as usize) < MIN_FRAME_BYTES {
        welcome
            .enabled_capabilities
            .retain(|c| c != "agent_sessions");
    }
}

#[cfg(test)]
#[path = "agent_sessions_tests.rs"]
mod tests;
