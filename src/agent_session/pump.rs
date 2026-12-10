//! One pump thread per session. It owns the agent (`transport::Session`), calls `step`
//! without the hub lock and applies the decoded events under it. Handlers never write to the
//! agent: they send a [`Command`] and wait for the pump's reply, which is sent only after the
//! pump has written the lines and updated the record (so `prompt` replies after `working`).
use super::store::{Effects, Flags, Record, is_terminal, option_kind_name, session_name};
use crate::api::{ApiError, lock};
use crate::server::Shared;
use crewdesk_agent_protocol::transport::{Killer, Session, Step};
use crewdesk_agent_protocol::{Codec, CodecError, Decision, Event};
use crewdesk_proto::agent_session::{EntryKind, SessionState};
use serde_json::{Value, json};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::time::Duration;

/// Longest wait for agent output before the pump looks at commands and the stop flag again.
pub(super) const STEP: Duration = Duration::from_millis(50);

pub(super) type ReplyTx = SyncSender<Result<Value, ApiError>>;

/// A command waiting in the pump's queue, with the claim that decides who owns it: the pump
/// (it acts on it) or the handler that gave up waiting (the pump must drop it unseen).
pub(super) struct Queued {
    pub(super) claim: Arc<Claim>,
    pub(super) command: Command,
}

/// `pending` until exactly one side wins: the pump's [`Claim::take`] right before it acts,
/// or the handler's [`Claim::abandon`] when its wait runs out. Whichever loses sees `false`.
#[derive(Default)]
pub(super) struct Claim(AtomicU8);

const PENDING: u8 = 0;
const TAKEN: u8 = 1;
const ABANDONED: u8 = 2;

impl Claim {
    /// The pump acts on the command only when this returns true.
    pub(super) fn take(&self) -> bool {
        self.0
            .compare_exchange(PENDING, TAKEN, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// The handler gives up; false when the pump already took the command.
    pub(super) fn abandon(&self) -> bool {
        self.0
            .compare_exchange(PENDING, ABANDONED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

/// A request from a handler. The pump writes to the agent, updates the record, then replies.
pub(super) enum Command {
    Prompt {
        text: String,
        reply: ReplyTx,
    },
    Steer {
        text: String,
        reply: ReplyTx,
    },
    Respond {
        request_id: String,
        decision: Decision,
        reply: ReplyTx,
    },
    Interrupt {
        reply: ReplyTx,
    },
}

/// The agent as the pump sees it; `transport::Session` in the hub, a scripted fake in tests.
pub(super) trait Agent {
    fn codec(&mut self) -> &mut dyn Codec;
    fn step(&mut self, timeout: Duration) -> Step;
    fn send(&mut self, lines: Vec<String>) -> io::Result<()>;
    fn stderr_tail(&self) -> String;
}

impl Agent for Session {
    fn codec(&mut self) -> &mut dyn Codec {
        &mut *self.codec
    }
    fn step(&mut self, timeout: Duration) -> Step {
        Session::step(self, timeout)
    }
    fn send(&mut self, lines: Vec<String>) -> io::Result<()> {
        Session::send(self, lines)
    }
    fn stderr_tail(&self) -> String {
        self.transport.stderr_tail()
    }
}

/// Starts the agent inside the pump thread (so `start` returns at once).
pub(super) type Launch =
    Box<dyn FnOnce() -> io::Result<(Box<dyn Agent>, Option<Killer>)> + Send + 'static>;

pub(super) struct Pump {
    pub(super) shared: Shared,
    pub(super) id: u64,
    pub(super) commands: Receiver<Queued>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) launch: Launch,
    pub(super) first_prompt: Option<String>,
}

/// How the pump ended.
#[derive(Debug, PartialEq)]
enum End {
    /// Stopped from outside (stop, pane closed, hub shutdown) or the record is gone.
    Stopped,
    /// The agent closed its output.
    Exited {
        stderr: String,
    },
    Failed(String),
}

pub(super) fn spawn(pump: Pump) -> io::Result<()> {
    std::thread::Builder::new()
        .name(format!("agent-session-{}", session_name(pump.id)))
        .spawn(move || run(pump))
        .map(|_| ())
}

/// The whole pump, panic included: a panic fails the session, never the hub.
pub(super) fn run(pump: Pump) {
    let Pump {
        shared,
        id,
        commands,
        stop,
        launch,
        first_prompt,
    } = pump;
    let end = catch_unwind(AssertUnwindSafe(|| {
        body(&shared, id, &commands, &stop, launch, first_prompt)
    }))
    .unwrap_or_else(|panic| {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".into());
        End::Failed(format!("internal error in the session pump: {what}"))
    });
    finish(&shared, id, end);
}

fn finish(shared: &Shared, id: u64, end: End) {
    let mut st = lock(shared);
    if let Some(record) = st.agent_sessions.get_mut(id) {
        record.control.commands = None;
        record.control.killer = None;
        match end {
            End::Stopped => record.set_state(SessionState::Exited),
            End::Exited { stderr } => {
                if record.state == SessionState::Starting {
                    if record.last_error.is_none() {
                        record.last_error = last_line(&stderr);
                    }
                    record.set_state(SessionState::Failed);
                } else {
                    record.set_state(SessionState::Exited);
                }
            }
            End::Failed(message) => {
                if !is_terminal(record.state) {
                    record.notice(EntryKind::Error, &message);
                    record.last_error = Some(super::text::field(&message));
                }
                record.set_state(SessionState::Failed);
            }
        }
        st.agent_sessions.bump();
    }
    super::flush(&mut st);
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(super::text::field)
}

fn flags(agent: &mut dyn Agent, hold_idle: bool) -> Flags {
    let codec = agent.codec();
    Flags {
        ready: codec.ready(),
        running: codec.turn_running(),
        hold_idle,
    }
}

/// Run `f` on the live record under the lock, then publish. `None` when the record is gone.
fn with_record<T>(shared: &Shared, id: u64, f: impl FnOnce(&mut Record) -> T) -> Option<T> {
    let mut st = lock(shared);
    let out = st.agent_sessions.get_mut(id).map(f);
    if out.is_some() {
        st.agent_sessions.bump();
    }
    super::flush(&mut st);
    out
}

fn body(
    shared: &Shared,
    id: u64,
    commands: &Receiver<Queued>,
    stop: &AtomicBool,
    launch: Launch,
    mut first_prompt: Option<String>,
) -> End {
    let (mut agent, killer) = match launch() {
        Ok(started) => started,
        Err(e) => return End::Failed(format!("could not start the agent: {e}")),
    };
    {
        let mut st = lock(shared);
        let Some(record) = st.agent_sessions.get_mut(id) else {
            return End::Stopped;
        };
        if stop.load(Ordering::Acquire) {
            if let Some(killer) = &killer {
                killer.kill();
            }
            return End::Stopped;
        }
        record.control.killer = killer;
    }
    let mut last = Flags::default();
    loop {
        if stop.load(Ordering::Acquire) {
            return End::Stopped;
        }
        loop {
            match commands.try_recv() {
                // An abandoned command was already answered `agent_unresponsive`: drop it
                // without writing, changing state or journalling anything.
                Ok(queued) if !queued.claim.take() => {}
                Ok(queued) => {
                    if let Err(end) = run_command(shared, id, &mut *agent, queued.command) {
                        return end;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return End::Stopped,
            }
        }
        if first_prompt.is_some() && agent.codec().ready() {
            let text = first_prompt.take().unwrap_or_default();
            if let Err(end) = first_turn(shared, id, &mut *agent, &text) {
                return end;
            }
        }
        let (events, eof) = match agent.step(STEP) {
            Step::Timeout => {
                // Readiness can change without an event (a handshake reply): keep it current.
                let now = flags(&mut *agent, first_prompt.is_some());
                if now != last {
                    last = now;
                    if with_record(shared, id, |r| r.refresh(now)).is_none() {
                        return End::Stopped;
                    }
                }
                continue;
            }
            Step::Events(events) => (events, false),
            Step::Exited(events) => (events, true),
        };
        last = flags(&mut *agent, first_prompt.is_some());
        let Some((effects, failed)) = apply(shared, id, events, eof, last) else {
            return End::Stopped;
        };
        for request_id in effects.deny {
            let deny = Decision::Deny {
                message: Some("denied by CrewDesk: too many pending permission requests".into()),
            };
            if let Ok(lines) = agent.codec().respond_permission(&request_id, &deny)
                && let Err(e) = agent.send(lines)
            {
                return End::Failed(format!("write to agent failed: {e}"));
            }
        }
        if eof {
            return End::Exited {
                stderr: agent.stderr_tail(),
            };
        }
        if failed {
            return End::Failed(String::new());
        }
    }
}

/// Apply one batch of events under the lock. `None` when the record is gone; else the
/// effects to perform and whether the session failed.
fn apply(
    shared: &Shared,
    id: u64,
    events: Vec<Event>,
    eof: bool,
    flags: Flags,
) -> Option<(Effects, bool)> {
    let mut st = lock(shared);
    let mut effects = Effects::default();
    let record = st.agent_sessions.get_mut(id)?;
    let mut changed = false;
    for event in events {
        changed |= record.apply(event, eof, &mut effects);
    }
    changed |= record.refresh(flags);
    let failed = record.state == SessionState::Failed;
    if changed {
        st.agent_sessions.bump();
    }
    super::flush(&mut st);
    Some((effects, failed))
}

fn codec_error(error: CodecError) -> ApiError {
    match error {
        CodecError::NotReady => ApiError::new(
            "not_ready",
            "the agent is not ready for this (handshake not finished, or no turn is running)",
        ),
        CodecError::Busy => ApiError::new(
            "agent_busy",
            "a turn is running, or its id is not known yet; retry shortly",
        ),
        CodecError::UnknownRequest(id) => ApiError::new(
            "unknown_request",
            format!("no pending permission request {id}"),
        ),
        CodecError::InvalidAnswer(message) => ApiError::invalid(message),
        CodecError::Unsupported(what) => ApiError::new(
            "unsupported",
            format!("this agent's protocol does not support {what}"),
        ),
    }
}

fn reply(tx: &ReplyTx, result: Result<Value, ApiError>) {
    // The handler may have given up waiting (agent_unresponsive): nothing to do then.
    let _ = tx.try_send(result);
}

fn gone(id: u64) -> ApiError {
    ApiError::new(
        "session_not_found",
        format!("no agent session {}", session_name(id)),
    )
}

/// Guard check under the lock right before a write (a hold may have arrived since the
/// handler checked).
fn guard(shared: &Shared, id: u64) -> Result<(), ApiError> {
    let st = lock(shared);
    let record = st.agent_sessions.get(id).ok_or_else(|| gone(id))?;
    st.guard.refuse_for(record.pane)
}

fn write(agent: &mut dyn Agent, lines: Vec<String>) -> Result<(), End> {
    agent
        .send(lines)
        .map_err(|e| End::Failed(format!("write to agent failed: {e}")))
}

fn first_turn(shared: &Shared, id: u64, agent: &mut dyn Agent, text: &str) -> Result<(), End> {
    let refused = guard(shared, id)
        .err()
        .map(|e| format!("the start prompt was not sent: {}", e.message));
    let result = match refused {
        Some(message) => Err(message),
        None => agent
            .codec()
            .prompt(text)
            .map_err(|e| format!("the start prompt was not sent: {e}")),
    };
    match result {
        Ok(lines) => {
            write(agent, lines)?;
            let now = flags(agent, false);
            with_record(shared, id, |r| {
                r.user_prompt(text, false);
                r.refresh(now);
            });
        }
        Err(message) => {
            let now = flags(agent, false);
            with_record(shared, id, |r| {
                r.notice(EntryKind::Error, &message);
                r.refresh(now);
            });
        }
    }
    Ok(())
}

fn run_command(
    shared: &Shared,
    id: u64,
    agent: &mut dyn Agent,
    command: Command,
) -> Result<(), End> {
    let name = session_name(id);
    match command {
        Command::Prompt { text, reply: tx } => turn_input(shared, id, agent, &text, &tx, false)?,
        Command::Steer { text, reply: tx } => turn_input(shared, id, agent, &text, &tx, true)?,
        Command::Respond {
            request_id,
            decision,
            reply: tx,
        } => {
            if matches!(decision, Decision::Select { .. } | Decision::Answer { .. })
                && let Err(e) = guard(shared, id)
            {
                reply(&tx, Err(e));
                return Ok(());
            }
            // The journal names the option's kind, never agent text.
            let label = {
                let st = lock(shared);
                st.agent_sessions
                    .get(id)
                    .map(|r| decision_label(r, &request_id, &decision))
            };
            let Some(label) = label else {
                reply(&tx, Err(gone(id)));
                return Ok(());
            };
            match agent.codec().respond_permission(&request_id, &decision) {
                Err(e) => reply(&tx, Err(codec_error(e))),
                Ok(lines) => {
                    if let Err(end) = write(agent, lines) {
                        reply(&tx, Err(write_failed()));
                        return Err(end);
                    }
                    let now = flags(agent, false);
                    with_record(shared, id, |r| {
                        r.answered(&request_id, label, &decision);
                        r.refresh(now);
                    });
                    reply(
                        &tx,
                        Ok(json!({"session": name, "request_id": request_id, "decision": label})),
                    );
                }
            }
        }
        Command::Interrupt { reply: tx } => match agent.codec().interrupt() {
            Err(e) => reply(&tx, Err(codec_error(e))),
            Ok(lines) => {
                let sent = !lines.is_empty();
                if let Err(end) = write(agent, lines) {
                    reply(&tx, Err(write_failed()));
                    return Err(end);
                }
                if sent {
                    let now = flags(agent, false);
                    with_record(shared, id, |r| {
                        r.notice(EntryKind::Notice, "Interrupt requested");
                        r.refresh(now);
                    });
                }
                reply(&tx, Ok(json!({"session": name, "interrupted": sent})));
            }
        },
    }
    Ok(())
}

/// `prompt` or `steer`: guard, codec, write, record (`working` for a prompt), then reply.
fn turn_input(
    shared: &Shared,
    id: u64,
    agent: &mut dyn Agent,
    text: &str,
    tx: &ReplyTx,
    steer: bool,
) -> Result<(), End> {
    if let Err(e) = guard(shared, id) {
        reply(tx, Err(e));
        return Ok(());
    }
    let codec = agent.codec();
    let lines = match if steer {
        codec.steer(text)
    } else {
        codec.prompt(text)
    } {
        Ok(lines) => lines,
        Err(e) => {
            reply(tx, Err(codec_error(e)));
            return Ok(());
        }
    };
    if let Err(end) = write(agent, lines) {
        reply(tx, Err(write_failed()));
        return Err(end);
    }
    let now = flags(agent, false);
    let state = with_record(shared, id, |r| {
        r.user_prompt(text, steer);
        r.refresh(now);
        r.state
    });
    let name = session_name(id);
    reply(
        tx,
        state
            .map(|state| json!({"session": name, "state": state, "steer": steer}))
            .ok_or_else(|| gone(id)),
    );
    Ok(())
}

fn write_failed() -> ApiError {
    ApiError::new(
        "agent_write_failed",
        "writing to the agent failed; the session has ended",
    )
}

fn decision_label(record: &Record, request_id: &str, decision: &Decision) -> &'static str {
    match decision {
        Decision::Select { option_id } => record
            .pending
            .iter()
            .find(|p| p.request_id == request_id)
            .and_then(|p| p.options.iter().find(|o| o.id == *option_id))
            .map_or("select", |o| option_kind_name(o.kind)),
        Decision::Deny { .. } => "deny",
        Decision::Answer { .. } => "answer",
        Decision::Cancel => "cancel",
    }
}
