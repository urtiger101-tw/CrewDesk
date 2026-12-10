//! API handlers. They validate under the hub lock, then hand agent writes to the session's
//! pump and wait for its reply with the lock released.
use super::pump::{self, Agent, Claim, Command, Launch, Pump, Queued};
use super::store::{NewRecord, Record, is_terminal, session_name, state_name};
use super::{Approval, Request, RespondDecision, flush};
use crate::api::{ApiError, ApiResult, POLL_INTERVAL, Reply, lock};
use crate::server::{Shared, State};
use crewdesk_agent_protocol::transport::Session;
use crewdesk_agent_protocol::{ApprovalMode, Decision, LaunchOptions, Provider, Question};
use crewdesk_proto::agent_session::{
    MAX_FIELD_BYTES, MAX_SESSIONS, MAX_SNAPSHOT_ENTRIES, SNAPSHOT_BUDGET_BYTES, SessionState,
    is_session_id,
};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Longest wait for the pump to answer a command it has not started on; the command is then
/// abandoned (the pump drops it unseen) and the call fails with `agent_unresponsive`.
pub(super) const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Further wait once the pump has taken the command (it is writing to the agent, e.g. blocked
/// on a full stdin pipe). It can no longer be withdrawn, so past this bound the call fails with
/// `outcome_unknown`: the command may still be applied, so do not resend it blindly; `read`
/// the session first.
pub(super) const TAKEN_GRACE: Duration = Duration::from_secs(25);
/// Largest prompt or steer text accepted.
pub(super) const MAX_PROMPT_BYTES: usize = 256 * 1024;
/// Largest deny message accepted.
const MAX_MESSAGE_BYTES: usize = 4 * 1024;
/// Longest `wait`.
pub(super) const MAX_WAIT_MS: u64 = 24 * 60 * 60 * 1000;

/// Builds the pump's launch for a validated start: resolves the program and prepares the
/// spawn. Tests substitute a fake agent here.
pub(super) type Launcher = dyn Fn(Provider, LaunchOptions) -> Result<Launch, ApiError>;

/// The real agent: the provider's executable on `PATH` outside `crewdesk-shim` directories,
/// started in protocol mode by its codec.
pub(super) fn launch_agent(provider: Provider, opts: LaunchOptions) -> Result<Launch, ApiError> {
    let program =
        crate::agent_protocol_cli::resolve_program(provider.program()).ok_or_else(|| {
            ApiError::new(
                "program_not_found",
                format!(
                    "{} is not on PATH (outside crewdesk-shim directories)",
                    provider.program()
                ),
            )
        })?;
    let codec = crewdesk_agent_protocol::codec(provider);
    Ok(Box::new(move || {
        let session = Session::start(codec, &program, &opts, false)?;
        let killer = session.transport.killer();
        Ok((Box::new(session) as Box<dyn Agent>, Some(killer)))
    }))
}

pub(super) fn handle(shared: &Shared, request: Request, launcher: &Launcher) -> ApiResult {
    match request {
        Request::Start {
            provider,
            cwd,
            model,
            approval,
            pane,
            prompt,
            accept_unenforced,
        } => start(
            shared,
            Start {
                provider,
                cwd,
                model,
                approval,
                pane,
                prompt,
                accept_unenforced,
            },
            launcher,
        ),
        Request::List => {
            let mut st = lock(shared);
            flush(&mut st);
            let epoch = st.events.epoch().to_owned();
            Ok(Reply::Json(json!(
                st.agent_sessions.snapshot(&epoch, SNAPSHOT_BUDGET_BYTES)
            )))
        }
        Request::Read { session } => {
            let id = parse_id(&session)?;
            let st = lock(shared);
            let record = find(&st, id)?;
            Ok(Reply::Json(json!(record.view(usize::MAX))))
        }
        Request::Prompt {
            session,
            text,
            epoch,
        } => {
            check_text(&text)?;
            command(shared, &session, epoch, guarded, |(), reply| {
                Command::Prompt { text, reply }
            })
        }
        Request::Steer {
            session,
            text,
            epoch,
        } => {
            check_text(&text)?;
            command(shared, &session, epoch, guarded, |(), reply| {
                Command::Steer { text, reply }
            })
        }
        Request::Respond {
            session,
            request_id,
            decision,
            epoch,
        } => respond(shared, &session, &request_id, epoch, |_| Ok(decision)),
        Request::RespondAnswers {
            session,
            request_id,
            values,
            epoch,
        } => respond(shared, &session, &request_id, epoch, |questions| {
            super::cli::resolve_answers(&session, &request_id, questions, values)
        }),
        Request::Interrupt { session, epoch } => {
            command(shared, &session, epoch, unguarded, |(), reply| {
                Command::Interrupt { reply }
            })
        }
        Request::Stop { session, epoch } => stop(shared, &session, epoch),
        Request::Wait {
            session,
            states,
            timeout_ms,
        } => wait(shared, &session, states, timeout_ms),
    }
}

pub(super) struct Start {
    pub(super) provider: String,
    pub(super) cwd: String,
    pub(super) model: Option<String>,
    pub(super) approval: Approval,
    pub(super) pane: Option<usize>,
    pub(super) prompt: Option<String>,
    pub(super) accept_unenforced: bool,
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::invalid(message)
}

fn start(shared: &Shared, req: Start, launcher: &Launcher) -> ApiResult {
    let provider = crate::agent_protocol_cli::parse_provider(&req.provider).ok_or_else(|| {
        invalid(format!(
            "unknown provider {:?}; expected claude, codex, agy or gemini",
            req.provider
        ))
    })?;
    let cwd = Path::new(&req.cwd);
    if req.cwd.is_empty() || !cwd.is_absolute() {
        return Err(invalid(format!(
            "--cwd must be an absolute directory, got {:?}",
            req.cwd
        )));
    }
    if !cwd.is_dir() {
        return Err(invalid(format!("--cwd {} is not a directory", req.cwd)));
    }
    if req.cwd.len() > MAX_FIELD_BYTES {
        return Err(invalid("--cwd is too long"));
    }
    if let Some(model) = &req.model
        && (model.trim().is_empty()
            || model.len() > MAX_FIELD_BYTES
            || model.chars().any(char::is_control))
    {
        return Err(invalid("--model must be one non-empty line"));
    }
    if let Some(prompt) = &req.prompt {
        check_text(prompt)?;
    }
    let caps = crewdesk_agent_protocol::codec(provider).capabilities();
    if req.approval == Approval::ReadOnly && !caps.enforces_read_only && !req.accept_unenforced {
        return Err(ApiError::new(
            "read_only_unenforced",
            format!(
                "{} (ACP) cannot be held read-only: it may edit files without asking. Pass \
                 --allow-unenforced to start it anyway",
                provider.name()
            ),
        ));
    }
    let opts = LaunchOptions {
        cwd: cwd.to_path_buf(),
        model: req.model.clone(),
        resume: None,
        approval: match req.approval {
            Approval::ReadOnly => ApprovalMode::ReadOnly,
            Approval::Ask => ApprovalMode::Ask,
        },
    };
    // Resolving the program reads PATH directories: done before taking the lock.
    let launch = launcher(provider, opts)?;
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let id = {
        let mut st = lock(shared);
        if let Some(pane) = req.pane
            && !st.panes.contains_key(&pane)
        {
            return Err(ApiError::pane_not_found(pane));
        }
        if req.prompt.is_some() {
            st.guard.refuse_for(req.pane)?;
        }
        flush(&mut st);
        let store = &mut st.agent_sessions;
        if store.sessions.len() >= MAX_SESSIONS {
            let oldest_ended = store
                .sessions
                .iter()
                .position(|r| is_terminal(r.state))
                .ok_or_else(|| {
                    ApiError::new(
                        "too_many_sessions",
                        format!(
                            "{MAX_SESSIONS} agent sessions are live; stop one first \
                             (agent-session stop sN)"
                        ),
                    )
                })?;
            store.sessions.remove(oldest_ended);
        }
        store.last_id += 1;
        let id = store.last_id;
        store.sessions.push(Record::new(NewRecord {
            id,
            provider,
            pane: req.pane,
            cwd: req.cwd.clone(),
            approval: req.approval,
            model: req.model.clone(),
            enforces_read_only: caps.enforces_read_only,
            steer_supported: caps.steer_mid_turn,
            interrupt_supported: caps.interrupt,
            commands: Some(tx),
            stop: Arc::clone(&stop),
        }));
        store.bump();
        flush(&mut st);
        id
    };
    let started = pump::spawn(Pump {
        shared: Arc::clone(shared),
        id,
        commands: rx,
        stop,
        launch,
        first_prompt: req.prompt,
    });
    if let Err(e) = started {
        let mut st = lock(shared);
        if let Some(record) = st.agent_sessions.get_mut(id) {
            record.last_error = Some(super::text::field(&format!("pump thread: {e}")));
            record.set_state(SessionState::Failed);
            st.agent_sessions.bump();
        }
        flush(&mut st);
    }
    Ok(Reply::Json(json!({"session": session_name(id)})))
}

pub(super) fn parse_id(session: &str) -> Result<u64, ApiError> {
    if !is_session_id(session) {
        return Err(invalid(format!(
            "invalid agent session id {session:?} (expected s<N>)"
        )));
    }
    session[1..]
        .parse()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid(format!("invalid agent session id {session:?}")))
}

fn find(st: &State, id: u64) -> Result<&Record, ApiError> {
    st.agent_sessions.get(id).ok_or_else(|| not_found(id))
}

fn not_found(id: u64) -> ApiError {
    ApiError::new(
        "session_not_found",
        format!("no agent session {}", session_name(id)),
    )
}

fn ended(record: &Record) -> ApiError {
    ApiError::new(
        "session_ended",
        format!(
            "agent session {} has {}",
            record.name(),
            state_name(record.state)
        ),
    )
}

fn check_epoch(st: &State, epoch: Option<&str>) -> Result<(), ApiError> {
    match epoch {
        Some(epoch) if epoch != st.events.epoch() => Err(ApiError::new(
            "stale_epoch",
            "the hub restarted since this session was listed (daemon epoch changed)",
        )),
        _ => Ok(()),
    }
}

fn check_text(text: &str) -> Result<(), ApiError> {
    if text.trim().is_empty() {
        return Err(invalid("prompt text must not be empty"));
    }
    if text.len() > MAX_PROMPT_BYTES {
        return Err(invalid(format!(
            "prompt text is over {MAX_PROMPT_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Prompt, steer and Select: refused while pause-all or a hold on the session's pane applies.
fn guarded(st: &State, record: &Record) -> Result<(), ApiError> {
    st.guard.refuse_for(record.pane)
}

/// Deny, cancel and interrupt are always allowed.
fn unguarded(_: &State, _: &Record) -> Result<(), ApiError> {
    Ok(())
}

/// Validate under the lock, send the command, wait for the pump without the lock.
fn command<T>(
    shared: &Shared,
    session: &str,
    epoch: Option<String>,
    check: impl FnOnce(&State, &Record) -> Result<T, ApiError>,
    make: impl FnOnce(T, pump::ReplyTx) -> Command,
) -> ApiResult {
    let id = parse_id(session)?;
    let (sender, checked) = {
        let st = lock(shared);
        check_epoch(&st, epoch.as_deref())?;
        let record = find(&st, id)?;
        if is_terminal(record.state) {
            return Err(ended(record));
        }
        let checked = check(&st, record)?;
        let sender = record
            .control
            .commands
            .clone()
            .ok_or_else(|| ended(record))?;
        (sender, checked)
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let ended_now = || {
        ApiError::new(
            "session_ended",
            format!("agent session {} has ended", session_name(id)),
        )
    };
    let claim = Arc::new(Claim::default());
    let queued = Queued {
        claim: Arc::clone(&claim),
        command: make(checked, tx),
    };
    sender.send(queued).map_err(|_| ended_now())?;
    drop(sender);
    let outcome =
        |result: Result<Result<serde_json::Value, ApiError>, RecvTimeoutError>| match result {
            Ok(result) => Some(result.map(Reply::Json)),
            Err(RecvTimeoutError::Disconnected) => Some(Err(ended_now())),
            Err(RecvTimeoutError::Timeout) => None,
        };
    if let Some(done) = outcome(rx.recv_timeout(REPLY_TIMEOUT)) {
        return done;
    }
    if claim.abandon() {
        return Err(ApiError::new(
            "agent_unresponsive",
            format!(
                "agent session {} did not take the command within {} s; it was withdrawn                  and will not be applied",
                session_name(id),
                REPLY_TIMEOUT.as_secs()
            ),
        ));
    }
    // The pump took it just before the deadline (or is blocked writing it): it cannot be
    // withdrawn any more, so wait for its reply, bounded.
    outcome(rx.recv_timeout(TAKEN_GRACE)).unwrap_or_else(|| {
        Err(ApiError::new(
            "outcome_unknown",
            format!(
                "agent session {} took the command but did not finish it within {} s; it may                  still be applied, so read the session before retrying",
                session_name(id),
                (REPLY_TIMEOUT + TAKEN_GRACE).as_secs()
            ),
        ))
    })
}

fn normalized_decision(decision: RespondDecision) -> Result<Decision, ApiError> {
    Ok(match decision {
        RespondDecision::Answer { answers } => Decision::Answer { answers },
        RespondDecision::Select { option_id } => Decision::Select { option_id },
        RespondDecision::Deny { message } => {
            if message
                .as_ref()
                .is_some_and(|m| m.len() > MAX_MESSAGE_BYTES)
            {
                return Err(invalid(format!(
                    "--message is over {MAX_MESSAGE_BYTES} bytes"
                )));
            }
            Decision::Deny {
                message: message.filter(|m| !m.trim().is_empty()),
            }
        }
        RespondDecision::Cancel => Decision::Cancel,
    })
}

fn respond(
    shared: &Shared,
    session: &str,
    request_id: &str,
    epoch: Option<String>,
    resolve: impl FnOnce(&[Question]) -> Result<RespondDecision, ApiError>,
) -> ApiResult {
    let check = |st: &State, record: &Record| {
        let pending = record
            .pending
            .iter()
            .find(|p| p.request_id == request_id)
            .ok_or_else(|| {
                ApiError::new(
                    "unknown_request",
                    format!(
                        "{} has no pending permission request {request_id:?}",
                        record.name()
                    ),
                )
            })?;
        let decision = normalized_decision(resolve(&pending.questions)?)?;
        decision
            .validate_questions(&pending.questions)
            .map_err(|e| invalid(e.to_string()))?;
        if let Decision::Select { option_id } = &decision
            && !pending.options.iter().any(|o| o.id == *option_id)
        {
            let offered: Vec<&str> = pending.options.iter().map(|o| o.id.as_str()).collect();
            return Err(ApiError::new(
                "unknown_option",
                format!(
                    "request {request_id:?} offers no option {option_id:?}; offered: {}",
                    offered.join(", ")
                ),
            ));
        }
        if matches!(decision, Decision::Select { .. } | Decision::Answer { .. }) {
            st.guard.refuse_for(record.pane)?;
        }
        Ok(decision)
    };
    command(shared, session, epoch, check, |decision, reply| {
        Command::Respond {
            request_id: request_id.into(),
            decision,
            reply,
        }
    })
}

fn stop(shared: &Shared, session: &str, epoch: Option<String>) -> ApiResult {
    let id = parse_id(session)?;
    let mut st = lock(shared);
    check_epoch(&st, epoch.as_deref())?;
    flush(&mut st);
    let store = &mut st.agent_sessions;
    let index = store
        .sessions
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| not_found(id))?;
    let reply = if is_terminal(store.sessions[index].state) {
        store.sessions.remove(index);
        json!({"session": session_name(id), "removed": true})
    } else {
        store.sessions[index].end(SessionState::Exited);
        json!({"session": session_name(id), "stopped": true})
    };
    store.bump();
    flush(&mut st);
    Ok(Reply::Json(reply))
}

fn wait(shared: &Shared, session: &str, states: Vec<SessionState>, timeout_ms: u64) -> ApiResult {
    let id = parse_id(session)?;
    if timeout_ms > MAX_WAIT_MS {
        return Err(invalid(format!(
            "--timeout must be at most {MAX_WAIT_MS} ms"
        )));
    }
    let states = if states.is_empty() {
        vec![
            SessionState::Idle,
            SessionState::Blocked,
            SessionState::Exited,
            SessionState::Failed,
        ]
    } else {
        states
    };
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        {
            let st = lock(shared);
            let record = find(&st, id)?;
            if states.contains(&record.state) {
                return Ok(Reply::Json(json!(record.view(MAX_SNAPSHOT_ENTRIES))));
            }
            if is_terminal(record.state) {
                return Err(ended(record));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            let names: Vec<&str> = states.iter().map(|s| state_name(*s)).collect();
            return Err(ApiError::new(
                "timeout",
                format!(
                    "agent session {} did not reach {} within {timeout_ms} ms",
                    session_name(id),
                    names.join(" or ")
                ),
            ));
        }
        std::thread::sleep(POLL_INTERVAL.min(deadline - now));
    }
}
