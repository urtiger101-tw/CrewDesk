//! Hub-owned protocol agent sessions (`crewdesk-hub agent-session ...`).
//!
//! A session is an agent process the hub drives through `crewdesk-agent-protocol` (Claude
//! stream-json, Codex app-server, ACP), not a PTY pane. Each session has one pump thread that
//! calls `Session::step` without the hub lock and applies the decoded events under it. The
//! store is daemon memory only: a hub restart ends every session. See
//! `docs/design/agent-protocol-adapters.md` rounds 3 and 4.
//!
//! CONTRACT (shared by the hub API, the CLI and the desktop): `Request`, `Approval`,
//! `RespondDecision`, `Store::{revision, snapshot, pane_removed, stop_all}` and the
//! `crewdesk_proto::agent_session` DTOs. Change them only through the integrator.
//!
//! Files: `store` (one session's record and the event reducer), `pump` (the thread that owns
//! the agent), `handlers` (API requests), `snapshot` (bounded viewer frames), `text`
//! (sanitizing), `cli` (argv parsing), `tests` and `pump_tests`.
use crate::api::ApiResult;
use crate::server::{Shared, State};
pub use crewdesk_proto::agent_session::RespondDecision;
use crewdesk_proto::agent_session::{SessionState, Snapshot};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod cli;
mod handlers;
mod pump;
#[cfg(test)]
mod pump_tests;
mod snapshot;
mod store;
#[cfg(test)]
mod tests;
mod text;

pub const HELP: &str = "Agent sessions (structured protocol agents owned by the hub):
  crewdesk-hub agent-session start claude|codex|agy|gemini [--cwd DIR] [--model NAME]
                                   [--approval read-only|ask] [--allow-unenforced]
                                   [--pane pN] [--prompt TEXT]
  crewdesk-hub agent-session list
  crewdesk-hub agent-session read sN
  crewdesk-hub agent-session prompt sN TEXT
  crewdesk-hub agent-session steer sN TEXT
  crewdesk-hub agent-session respond sN REQUEST_ID (--option ID | --answer [ID=]VALUE ... | --deny [--message TEXT] | --cancel)
  crewdesk-hub agent-session interrupt sN
  crewdesk-hub agent-session stop sN
  crewdesk-hub agent-session wait sN [--state STATE ...] [--timeout MS]

Session ids are never reused within one hub run. Actions take an optional --epoch E (the
daemon epoch from `list`); a stale epoch is refused with `stale_epoch`. ACP agents (agy,
gemini) cannot enforce read-only, so starting one needs --allow-unenforced. STATE is
starting, idle, working, blocked, exited or failed; wait defaults to idle, blocked, exited and
failed, and to a 300000 ms timeout.";

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    #[default]
    ReadOnly,
    Ask,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Start {
        /// claude / codex / agy / gemini.
        provider: String,
        /// Absolute working directory; the CLI sends its own cwd when none is given.
        cwd: String,
        model: Option<String>,
        approval: Approval,
        /// Pane the session belongs to (its card floats over it; closing the pane stops it).
        pane: Option<usize>,
        /// First prompt, sent once the handshake finishes.
        prompt: Option<String>,
        /// Start an agent that cannot enforce `ReadOnly` (ACP) anyway; without it such a
        /// start fails with `read_only_unenforced`.
        #[serde(default)]
        accept_unenforced: bool,
    },
    List,
    /// The full transcript (up to `MAX_ENTRIES`), not the snapshot tail.
    Read {
        session: String,
    },
    // Actions: `epoch`, when given, must equal the daemon epoch or the call fails with
    // `stale_epoch` (a GUI click must not land on a session of a restarted hub).
    Prompt {
        session: String,
        text: String,
        #[serde(default)]
        epoch: Option<String>,
    },
    Steer {
        session: String,
        text: String,
        #[serde(default)]
        epoch: Option<String>,
    },
    Respond {
        session: String,
        request_id: String,
        decision: RespondDecision,
        #[serde(default)]
        epoch: Option<String>,
    },
    /// CLI spelling; the hub resolves optional id prefixes against this epoch's pending request.
    RespondAnswers {
        session: String,
        request_id: String,
        values: Vec<String>,
        #[serde(default)]
        epoch: Option<String>,
    },
    Interrupt {
        session: String,
        #[serde(default)]
        epoch: Option<String>,
    },
    /// Stop a live session; on an exited/failed session, remove it from the store.
    Stop {
        session: String,
        #[serde(default)]
        epoch: Option<String>,
    },
    /// Wait until the session is in one of `states`.
    Wait {
        session: String,
        states: Vec<SessionState>,
        timeout_ms: u64,
    },
}

/// All sessions of this daemon, in start order (ids are monotonic).
#[derive(Default)]
pub struct Store {
    revision: u64,
    /// Revision viewers were last told about (`flush` invalidates the desktop past it).
    published: u64,
    /// Last id handed out; never reused within one hub run.
    last_id: u64,
    sessions: Vec<store::Record>,
}

impl Store {
    /// Bumped on every change a viewer can see.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Complete replacement for viewers: per session the newest `MAX_SNAPSHOT_ENTRIES`
    /// entries, trimmed (oldest entries first) to fit `min(frame_bytes, SNAPSHOT_BUDGET_BYTES)`.
    pub fn snapshot(&self, daemon_epoch: &str, frame_bytes: usize) -> Snapshot {
        snapshot::build(self, daemon_epoch, frame_bytes)
    }

    /// [`Store::snapshot`] in two steps, so a publisher can trim outside the hub lock: take
    /// this under the lock, then pass it to [`fit_snapshot`] after releasing it.
    pub(crate) fn snapshot_tail(&self, daemon_epoch: &str) -> Snapshot {
        snapshot::tail(self, daemon_epoch)
    }

    /// The pane a session belongs to closed: stop those sessions. Fires the killers and marks
    /// the sessions; never waits for an agent or a pump.
    pub fn pane_removed(&mut self, pane: usize) {
        let mut changed = false;
        for record in self
            .sessions
            .iter_mut()
            .filter(|r| r.pane == Some(pane) && !store::is_terminal(r.state))
        {
            record.end(SessionState::Exited);
            changed = true;
        }
        if changed {
            self.bump();
        }
    }

    /// Hub shutdown: stop every session's agent process. Never blocks.
    pub fn stop_all(&mut self) {
        let mut changed = false;
        for record in self
            .sessions
            .iter_mut()
            .filter(|r| !store::is_terminal(r.state))
        {
            record.end(SessionState::Exited);
            changed = true;
        }
        if changed {
            self.bump();
        }
    }

    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn get(&self, id: u64) -> Option<&store::Record> {
        self.sessions.iter().find(|r| r.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut store::Record> {
        self.sessions.iter_mut().find(|r| r.id == id)
    }

    /// Journal events every record queued since the last call, with their pane.
    fn take_journal(&mut self) -> Vec<(&'static str, Option<usize>, Value)> {
        let mut out = Vec::new();
        for record in &mut self.sessions {
            let pane = record.pane;
            out.extend(
                record
                    .journal
                    .drain(..)
                    .map(|(kind, data)| (kind, pane, data)),
            );
        }
        out
    }
}

/// Write queued journal events to the hub event log and wake desktop viewers
/// (`desktop.invalidate`) when the store revision moved. Call under the lock after every store
/// mutation, including `Store::pane_removed`.
pub(crate) fn flush(st: &mut State) {
    for (kind, pane, data) in st.agent_sessions.take_journal() {
        st.events.record(kind, pane, data);
    }
    if st.agent_sessions.published != st.agent_sessions.revision {
        st.agent_sessions.published = st.agent_sessions.revision;
        // Only the agent-session frame changed: wake viewers without re-preparing the grid.
        st.desktop.wake();
    }
}

/// Trim a [`Store::snapshot_tail`] to `frame_bytes` (and the snapshot budget). Pure; call it
/// without the hub lock.
pub(crate) fn fit_snapshot(snapshot: &mut Snapshot, frame_bytes: usize) {
    snapshot::fit(
        snapshot,
        frame_bytes.min(crewdesk_proto::agent_session::SNAPSHOT_BUDGET_BYTES),
    );
}

/// Hub exit: [`Store::stop_all`] plus [`flush`], under the caller's lock. Never blocks.
pub(crate) fn stop_all(st: &mut State) {
    st.agent_sessions.stop_all();
    flush(st);
}

pub fn handle(shared: &Shared, request: Request) -> ApiResult {
    handlers::handle(shared, request, &handlers::launch_agent)
}
