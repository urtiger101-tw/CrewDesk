//! Agent state model, reports, waits and prompts. OWNER: worker H3.
//!
//! Status precedence: a reported agent state wins (a reported idle with unseen output reads as
//! `Done`); next comes the root program's status, then output heuristics. Handlers lock `Shared` for each
//! check. Waits poll every [`POLL_INTERVAL`] and never sleep while holding the lock.
use super::pane as pane_api;
use super::{
    AgentInfo, ApiError, ApiResult, LABEL_MAX, POLL_INTERVAL, RESTORE_SOURCE, ReadSource, Reply,
    Request, Status, Target, WaitSpec, clean_text, is_agent_name, lock, pane_id_str, pane_json,
};
use crate::config::Config;
use crate::integrations::claude_status::{self, HookEvent, Update};
use crate::server::{Pane, Shared, State};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Delay between the prompt text and Enter, so TUI agents accept the text as input.
const SUBMIT_ENTER_DELAY_MS: u64 = 150;
/// A waited prompt must start the agent (Working or Blocked) within this window.
const PROMPT_START_LIMIT: Duration = Duration::from_millis(5000);
/// Default wait set when a request names no statuses.
const DEFAULT_UNTIL: [Status; 3] = [Status::Idle, Status::Done, Status::Blocked];

/// Work reports a pane has received. A turn can start and end between two polls, so a waited
/// prompt compares these counts instead of only sampling the state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turns {
    working: u64,
    blocked: u64,
}

impl Turns {
    fn count(&mut self, reported: Status) {
        match reported {
            Status::Working => self.working = self.working.saturating_add(1),
            Status::Blocked => self.blocked = self.blocked.saturating_add(1),
            _ => {}
        }
    }
}

/// Zero is reserved for a restored, not-yet-reported occupant. Tokens are local to one
/// server process: no request or wait survives a server restart.
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug)]
struct Occupant {
    pane: usize,
    instance: u64,
}

impl Occupant {
    fn resolve(st: &State, target: &Target) -> Result<Self, ApiError> {
        let pane = resolve_target(st, target)?;
        let agent = st.panes[&pane]
            .agent
            .as_ref()
            .ok_or_else(|| missing_agent(pane))?;
        Ok(Self {
            pane,
            instance: agent.instance,
        })
    }

    fn check(self, st: &State) -> Result<Status, ApiError> {
        let pane = st
            .panes
            .get(&self.pane)
            .ok_or_else(|| ApiError::pane_not_found(self.pane))?;
        let agent = pane
            .agent
            .as_ref()
            .ok_or_else(|| missing_agent(self.pane))?;
        if agent.instance != self.instance {
            return Err(ApiError::new(
                "agent_replaced",
                format!(
                    "{} now hosts a different agent instance",
                    pane_id_str(self.pane)
                ),
            ));
        }
        Ok(status(pane, &st.cfg))
    }
}

fn missing_agent(pane: usize) -> ApiError {
    ApiError::new(
        "agent_not_found",
        format!(
            "{} has no reported agent; use pane commands for an ordinary terminal",
            pane_id_str(pane)
        ),
    )
}

/// A running subagent silent for this long no longer holds its parent in `working`: its
/// completion report was probably lost, and a wait must not hang on it.
pub(crate) const SUBAGENT_SILENCE_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Effective status of a pane. A finished agent whose subagents still run is still working.
pub fn status(p: &Pane, cfg: &Config) -> Status {
    match own_status(p, cfg) {
        Status::Idle | Status::Done
            if p.subagent_hold.is_some_and(|until| Instant::now() < until)
                && p.effective_agent_kind().is_some() =>
        {
            Status::Working
        }
        state => state,
    }
}

/// The agent's own state, from its reports or the terminal, without its subagents.
fn own_status(p: &Pane, cfg: &Config) -> Status {
    if p.agent.is_none()
        && let Some(program) = p.program_status()
    {
        return program.state;
    }
    derive_status(
        p.agent.as_ref().map(|a| a.state),
        p.busy(cfg),
        p.attention,
        p.active_prompt_hint(cfg).is_some(),
    )
}

impl State {
    /// Refresh what a pane's subagents mean for its status. Call after they changed.
    pub(crate) fn sync_subagent_hold(&mut self, pid: usize) {
        let until = self
            .subagents
            .running_activity(pid)
            .and_then(|at| at.checked_add(SUBAGENT_SILENCE_LIMIT));
        let Some(p) = self.panes.get_mut(&pid) else {
            return;
        };
        let held = p.subagent_hold.is_some();
        p.subagent_hold = until;
        if held != until.is_some() {
            self.mark_dirty();
            self.autofocus_update(Instant::now());
        }
    }
}

/// Pure decision table behind [`status`].
pub fn derive_status(
    reported: Option<Status>,
    busy: bool,
    attention: bool,
    prompt: bool,
) -> Status {
    match reported {
        Some(Status::Idle) if attention => Status::Done,
        Some(state) => state,
        None if busy => Status::Working,
        None if prompt => Status::Blocked,
        None if attention => Status::Done,
        None => Status::Idle,
    }
}

pub(crate) fn record_program_change(
    p: &Pane,
    cfg: &Config,
    events: &mut crate::events::Journal,
    pid: usize,
    before: Status,
) {
    let state = status(p, cfg);
    if state != before {
        events.record(
            "agent.status",
            Some(pid),
            json!({
                "source": "osc7501", "state": state.as_str(),
                "agent": p.effective_agent_kind().map(|(kind, _)| kind)
            }),
        );
    }
}

/// Fields of a `pane report-agent` request, after the handler has validated them.
struct Report {
    source: String,
    agent: String,
    state: Status,
    message: Option<String>,
    seq: Option<u64>,
    resume: Vec<String>,
}

/// [`handle_for`] for a caller that cannot disconnect.
#[cfg(test)]
pub fn handle(shared: &Shared, req: Request) -> ApiResult {
    handle_for(shared, req, &|| false)
}

/// Dispatch for agent requests. Other requests are routed by `api::handle`.
pub(super) fn handle_for(shared: &Shared, req: Request, gone: &dyn Fn() -> bool) -> ApiResult {
    let start = Instant::now();
    let value = match req {
        Request::PaneReportAgent {
            pane,
            source,
            agent,
            state,
            message,
            seq,
            resume,
        } => report_agent(
            shared,
            pane,
            Report {
                source,
                agent,
                state,
                message,
                seq,
                resume,
            },
        ),
        Request::PaneReleaseAgent {
            pane,
            source,
            agent,
            seq,
        } => release_agent(shared, pane, &source, &agent, seq),
        Request::PaneClaudeHook { pane, event } => claude_hook(shared, pane, &event),
        Request::AgentList => Ok(agent_list(&lock(shared))),
        Request::AgentGet { target } => {
            let st = lock(shared);
            let pid = resolve_target(&st, &target)?;
            Ok(json!({"agent": pane_obj(&st, pid)?}))
        }
        Request::AgentRead {
            target,
            source,
            lines,
        } => return read_agent(shared, &target, source, lines),
        Request::AgentSendKeys { target, keys } => send_keys_to(shared, &target, &keys),
        Request::AgentPrompt { target, text, wait } => {
            agent_prompt(shared, &target, &text, wait.as_ref(), start, gone)
        }
        Request::AgentWait { target, wait } => agent_wait(shared, &target, &wait, start, gone),
        Request::AgentRename { target, name } => rename_agent(shared, &target, name),
        Request::AgentFocus { target } => focus_agent(shared, &target),
        other => {
            return Err(ApiError::new(
                "internal",
                format!("agent::handle got a non-agent request: {other:?}"),
            ));
        }
    };
    value.map(Reply::Json)
}

fn pane_obj(st: &State, pid: usize) -> Result<Value, ApiError> {
    pane_json(st, pid).ok_or_else(|| ApiError::pane_not_found(pid))
}

/// Pane ids whose reported agent carries `name`.
fn owners_of(st: &State, name: &str) -> Vec<usize> {
    st.panes
        .iter()
        .filter(|(_, p)| p.agent.as_ref().and_then(|a| a.name.as_deref()) == Some(name))
        .map(|(pid, _)| *pid)
        .collect()
}

/// The single owner of a name, if exactly one pane holds it.
fn unique_owner(owners: &[usize]) -> Option<usize> {
    match owners {
        [one] => Some(*one),
        _ => None,
    }
}

/// True when a live agent other than `me` already holds the name.
fn name_conflict(owners: &[usize], me: usize) -> bool {
    owners.iter().any(|&owner| owner != me)
}

/// Resolve an agent target to a pane id. A name must match exactly one live agent.
pub fn resolve_target(st: &State, t: &Target) -> Result<usize, ApiError> {
    match t {
        Target::Pane(pid) if st.panes.contains_key(pid) => Ok(*pid),
        Target::Pane(pid) => Err(ApiError::pane_not_found(*pid)),
        Target::Name(name) => unique_owner(&owners_of(st, name)).ok_or_else(|| {
            ApiError::new("agent_not_found", format!("no unique agent named {name:?}"))
        }),
    }
}

/// Trim, drop control characters, cap at [`LABEL_MAX`]. Empty text becomes `None`.
pub fn normalize_message(raw: Option<&str>) -> Option<String> {
    clean_text(raw?, LABEL_MAX)
}

/// Agent label as stored and compared: cleaned display text, never empty.
fn normalize_label(raw: &str) -> Result<String, ApiError> {
    clean_text(raw, LABEL_MAX).ok_or_else(|| ApiError::invalid("agent label must not be empty"))
}

/// Agent name for `agent rename`. `None` clears the name. Otherwise the name must pass
/// [`is_agent_name`], which also rejects pane-id shaped names such as `p1`.
fn normalize_name(raw: Option<String>) -> Result<Option<String>, ApiError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let name = raw.trim();
    if !is_agent_name(name) {
        return Err(ApiError::invalid(
            "agent name must start with a letter, use only a-z 0-9 _ -, be at most 32 \
             characters, and not look like a pane id",
        ));
    }
    Ok(Some(name.to_string()))
}

/// True when a report or release must be ignored: the same reporter already sent an equal or
/// newer seq. Reports without a seq are never stale.
pub fn is_stale(existing: Option<&AgentInfo>, source: &str, seq: Option<u64>) -> bool {
    match (existing, seq) {
        (Some(old), Some(new)) => old.source == source && old.seq.is_some_and(|prev| prev >= new),
        _ => false,
    }
}

/// True when a release may act on the stored agent: the same reporter and label, or an agent
/// restored after a server restart (source [`RESTORE_SOURCE`]) with the same label, so the
/// hook that owns the agent can take it over.
fn may_release(existing: Option<&AgentInfo>, source: &str, agent: &str) -> bool {
    existing.is_some_and(|a| a.agent == agent && (a.source == source || a.source == RESTORE_SOURCE))
}

/// Seq to keep when a report omits `--seq`: the stored seq, but only while the same source
/// owns the agent. Another source's numbering must not gate this reporter's reports.
fn kept_seq(existing: Option<&AgentInfo>, source: &str) -> Option<u64> {
    existing
        .filter(|old| old.source == source)
        .and_then(|old| old.seq)
}

/// An accepted report retains its instance only while source and kind both match. An
/// explicit release removes the old instance, so even identical re-reports allocate anew.
fn instance_for(existing: Option<&AgentInfo>, r: &Report) -> Result<u64, ApiError> {
    if let Some(old) =
        existing.filter(|old| old.source == r.source && old.agent == r.agent && old.instance != 0)
    {
        return Ok(old.instance);
    }
    NEXT_INSTANCE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| ApiError::new("internal", "agent instance counter exhausted"))
}

/// Names and resume commands belong to one occupant. Restored metadata may be claimed by
/// the first live reporter of the same kind, but an unrelated source cannot inherit it.
fn merge_info(existing: Option<&AgentInfo>, r: Report) -> Result<AgentInfo, ApiError> {
    let instance = instance_for(existing, &r)?;
    let keep_metadata = existing.is_some_and(|old| {
        old.agent == r.agent && (old.source == r.source || old.source == RESTORE_SOURCE)
    });
    let name = if keep_metadata {
        existing.and_then(|old| old.name.clone())
    } else {
        None
    };
    let resume = match existing {
        Some(old) if keep_metadata && r.resume.is_empty() => old.resume.clone(),
        _ => r.resume,
    };
    let seq = r.seq.or_else(|| kept_seq(existing, &r.source));
    Ok(AgentInfo {
        instance,
        source: r.source,
        agent: r.agent,
        state: r.state,
        message: normalize_message(r.message.as_deref()),
        seq,
        name,
        resume,
    })
}

fn validate_report(r: &Report) -> Result<(), ApiError> {
    if !matches!(
        r.state,
        Status::Idle | Status::Working | Status::Blocked | Status::Unknown
    ) {
        return Err(ApiError::invalid(format!(
            "state must be idle|working|blocked|unknown, got {}",
            r.state.as_str()
        )));
    }
    if r.source.trim().is_empty() {
        return Err(ApiError::invalid("source must not be empty"));
    }
    Ok(())
}

fn report_agent(shared: &Shared, pid: usize, mut r: Report) -> Result<Value, ApiError> {
    validate_report(&r)?;
    r.agent = normalize_label(&r.agent)?;
    let mut st = lock(shared);
    let applied = apply_report(&mut st, pid, r)?;
    Ok(json!({"applied": applied, "pane": pane_obj(&st, pid)?}))
}

/// Store a validated report unless it is stale.
fn apply_report(st: &mut State, pid: usize, r: Report) -> Result<bool, ApiError> {
    let p = st
        .panes
        .get_mut(&pid)
        .ok_or_else(|| ApiError::pane_not_found(pid))?;
    if is_stale(p.agent.as_ref(), &r.source, r.seq) {
        return Ok(false);
    }
    let turned_blocked =
        r.state == Status::Blocked && !p.agent.as_ref().is_some_and(|a| a.state == Status::Blocked);
    let agent = merge_info(p.agent.as_ref(), r)?;
    if agent.state == Status::Idle && p.attention {
        if p.agent.as_ref().is_none_or(|old| old.state != Status::Idle) {
            p.done_since = Some(Instant::now());
        }
    } else {
        p.done_since = None;
    }
    let event = json!({"instance": agent.instance, "source": agent.source, "agent": agent.agent, "state": agent.state.as_str()});
    p.turns.count(agent.state);
    p.agent = Some(agent);
    st.events.record("agent.status", Some(pid), event);
    st.relayout_pane(pid);
    st.autofocus_update(Instant::now());
    if turned_blocked {
        crate::commands::notify_blocked(st, pid);
    }
    Ok(true)
}

/// Fold one injected Claude hook event into the pane's tracker and agent record.
fn claude_hook(shared: &Shared, pid: usize, event: &HookEvent) -> Result<Value, ApiError> {
    let mut st = lock(shared);
    let p = st
        .panes
        .get_mut(&pid)
        .ok_or_else(|| ApiError::pane_not_found(pid))?;
    // A Claude that another agent started in this pane is not the pane's agent.
    if p.detected_agent
        .as_ref()
        .is_some_and(|d| d.agent != claude_status::AGENT)
    {
        return Ok(json!({"applied": false}));
    }
    let applied = match p.claude_hooks.apply(event) {
        None => false,
        Some(Update::Release) => release_claude_hooks(&mut st, pid),
        Some(Update::Report { state, session }) => {
            let resume = vec![claude_status::AGENT.into(), "--resume".into(), session];
            // Every tool call reports; only a change is an event, a redraw or a notice.
            let unchanged = p.agent.as_ref().is_some_and(|a| {
                a.source == claude_status::SOURCE && a.state == state && a.resume == resume
            });
            let taken = p
                .agent
                .as_ref()
                .is_some_and(|a| claude_status::yields_to(&a.source, &a.agent));
            if taken {
                false
            } else if unchanged {
                true
            } else {
                apply_report(
                    &mut st,
                    pid,
                    Report {
                        source: claude_status::SOURCE.into(),
                        agent: claude_status::AGENT.into(),
                        state,
                        message: None,
                        seq: None,
                        resume,
                    },
                )?
            }
        }
    };
    Ok(json!({"applied": applied}))
}

/// Drop the record the Claude hooks own; any other reporter's record stays.
pub(crate) fn release_claude_hooks(st: &mut State, pid: usize) -> bool {
    let owned = st.panes.get(&pid).is_some_and(|p| {
        p.agent
            .as_ref()
            .is_some_and(|a| a.source == claude_status::SOURCE)
    });
    if owned {
        remove_record(st, pid);
    }
    owned
}

fn remove_record(st: &mut State, pid: usize) {
    let Some(p) = st.panes.get_mut(&pid) else {
        return;
    };
    let event = p
        .agent
        .as_ref()
        .map(|a| json!({"instance": a.instance, "source": a.source, "agent": a.agent}))
        .unwrap_or_default();
    let before = status(p, &st.cfg);
    p.agent = None;
    p.done_since = None;
    st.events.record("agent.released", Some(pid), event);
    if p.program_status().is_some() {
        record_program_change(p, &st.cfg, &mut st.events, pid, before);
    }
    st.relayout_pane(pid);
    st.autofocus_update(Instant::now());
}

fn release_agent(
    shared: &Shared,
    pid: usize,
    source: &str,
    agent: &str,
    seq: Option<u64>,
) -> Result<Value, ApiError> {
    let agent = normalize_label(agent)?;
    let mut st = lock(shared);
    let p = st
        .panes
        .get(&pid)
        .ok_or_else(|| ApiError::pane_not_found(pid))?;
    if !may_release(p.agent.as_ref(), source, &agent) {
        return Err(ApiError::new(
            "agent_not_found",
            format!("no agent {agent:?} from {source:?} on {}", pane_id_str(pid)),
        ));
    }
    if is_stale(p.agent.as_ref(), source, seq) {
        return Ok(json!({"released": false}));
    }
    if st.subagents.parent_ended(pid) {
        st.desktop.invalidate();
        st.sync_subagent_hold(pid);
    }
    // Relayouts after the pane's subagent views are gone.
    remove_record(&mut st, pid);
    Ok(json!({"released": true}))
}

pub(super) fn agent_list(st: &State) -> Value {
    let mut agents = Vec::new();
    for pid in st
        .sessions
        .iter()
        .flat_map(|s| s.windows.iter())
        .flat_map(|w| w.panes())
    {
        if st
            .panes
            .get(&pid)
            .is_some_and(|p| p.agent.is_some() || p.detected_agent.is_some())
        {
            agents.extend(pane_json(st, pid));
        }
    }
    json!({"agents": agents})
}

fn read_agent(
    shared: &Shared,
    target: &Target,
    source: ReadSource,
    lines: Option<usize>,
) -> ApiResult {
    let mut st = lock(shared);
    let pid = resolve_target(&st, target)?;
    let text = pane_api::read_text(&mut st, pid, source, lines)?;
    Ok(Reply::Text(text))
}

fn send_keys_to(shared: &Shared, target: &Target, keys: &[String]) -> Result<Value, ApiError> {
    let pending = {
        let mut st = lock(shared);
        let pid = resolve_target(&st, target)?;
        pane_api::send_keys(&mut st, pid, keys)?
    };
    pending.confirm()?;
    Ok(json!({"sent": true}))
}

fn focus_agent(shared: &Shared, target: &Target) -> Result<Value, ApiError> {
    let mut st = lock(shared);
    let pid = resolve_target(&st, target)?;
    if !st.focus_pane_following(pid) {
        return Err(ApiError::pane_not_found(pid));
    }
    st.mark_dirty();
    Ok(json!({"agent": pane_obj(&st, pid)?}))
}

fn rename_agent(shared: &Shared, target: &Target, name: Option<String>) -> Result<Value, ApiError> {
    let name = normalize_name(name)?;
    let mut st = lock(shared);
    let pid = resolve_target(&st, target)?;
    if st.panes.get(&pid).is_none_or(|p| p.agent.is_none()) {
        return Err(ApiError::new(
            "agent_not_found",
            format!("{} has no reported agent", pane_id_str(pid)),
        ));
    }
    let taken = name
        .as_deref()
        .is_some_and(|n| name_conflict(&owners_of(&st, n), pid));
    if taken {
        let n = name.as_deref().unwrap_or_default();
        return Err(ApiError::new(
            "name_taken",
            format!("agent name {n:?} is in use"),
        ));
    }
    if let Some(a) = st.panes.get_mut(&pid).and_then(|p| p.agent.as_mut()) {
        a.name = name;
    }
    st.mark_dirty();
    Ok(json!({"agent": pane_obj(&st, pid)?}))
}

/// Statuses that end a wait. An empty request means the default set.
fn until_set(requested: &[Status]) -> Vec<Status> {
    if requested.is_empty() {
        DEFAULT_UNTIL.to_vec()
    } else {
        requested.to_vec()
    }
}

/// `Idle` in the set also matches `Done`: a finished agent is idle, just not yet seen.
pub fn matches_until(until: &[Status], s: Status) -> bool {
    until.contains(&s) || (s == Status::Done && until.contains(&Status::Idle))
}

/// Absolute deadline for a caller timeout measured from `start`. `None` waits forever.
fn deadline(start: Instant, timeout_ms: Option<u64>) -> Option<Instant> {
    timeout_ms.and_then(|ms| start.checked_add(Duration::from_millis(ms)))
}

/// Sleep until the next poll, but never past the deadline.
fn next_sleep(now: Instant, deadline: Option<Instant>) -> Duration {
    deadline.map_or(POLL_INTERVAL, |d| {
        POLL_INTERVAL.min(d.saturating_duration_since(now))
    })
}

enum Outcome {
    Matched(Status, Value),
    Expired,
}

/// Poll one occupant, not merely a pane. A release or replacement cannot satisfy a wait.
/// The matched status and agent snapshot are captured under one lock, so a replacement
/// between the match and reply cannot accidentally put the new agent in the old reply.
fn poll_until(
    shared: &Shared,
    occupant: Occupant,
    deadline: Option<Instant>,
    gone: &dyn Fn() -> bool,
    hit: impl Fn(Status, &State) -> bool,
) -> Result<Outcome, ApiError> {
    loop {
        super::still_connected(gone)?;
        {
            let st = lock(shared);
            let status = occupant.check(&st)?;
            if hit(status, &st) {
                return Ok(Outcome::Matched(status, pane_obj(&st, occupant.pane)?));
            }
        }
        let now = Instant::now();
        if deadline.is_some_and(|d| now >= d) {
            return Ok(Outcome::Expired);
        }
        std::thread::sleep(next_sleep(now, deadline));
    }
}

fn timeout_error(pid: usize, what: &str) -> ApiError {
    ApiError::new("timeout", format!("{}: {what}", pane_id_str(pid)))
}

/// Wait until the pane reaches one of `until`, or `passed` says a wanted state already came and
/// went; fail with `timeout` otherwise.
fn wait_for(
    shared: &Shared,
    occupant: Occupant,
    deadline: Option<Instant>,
    gone: &dyn Fn() -> bool,
    until: &[Status],
    passed: impl Fn(&State) -> bool,
) -> Result<(Status, Value), ApiError> {
    let hit = |s, st: &State| matches_until(until, s) || passed(st);
    match poll_until(shared, occupant, deadline, gone, hit)? {
        Outcome::Matched(s, agent) => Ok((s, agent)),
        Outcome::Expired => Err(timeout_error(
            occupant.pane,
            "no waited status before timeout",
        )),
    }
}

fn agent_wait(
    shared: &Shared,
    target: &Target,
    wait: &WaitSpec,
    start: Instant,
    gone: &dyn Fn() -> bool,
) -> Result<Value, ApiError> {
    let occupant = Occupant::resolve(&lock(shared), target)?;
    let until = until_set(&wait.until);
    let end = deadline(start, wait.timeout_ms);
    let (status, agent) = wait_for(shared, occupant, end, gone, &until, |_| false)?;
    Ok(json!({"agent": agent, "status": status.as_str()}))
}

/// Phase 1 of a waited prompt: the agent must start working (or block) in time. A report since
/// `sent` counts even when the turn is already over. The caller's timeout, when shorter than the
/// start limit, takes the `timeout` code instead.
fn await_start(
    shared: &Shared,
    occupant: Occupant,
    caller: Option<Instant>,
    sent: Turns,
    gone: &dyn Fn() -> bool,
) -> Result<(), ApiError> {
    let stall = Instant::now() + PROMPT_START_LIMIT;
    let caller_first = caller.is_some_and(|c| c <= stall);
    let deadline = if caller_first { caller } else { Some(stall) };
    // Only the agent's own work: a running subagent does not mean the prompt started.
    let started = |_: Status, st: &State| {
        let pane = &st.panes[&occupant.pane];
        matches!(own_status(pane, &st.cfg), Status::Working | Status::Blocked) || pane.turns != sent
    };
    match poll_until(shared, occupant, deadline, gone, started)? {
        Outcome::Matched(..) => Ok(()),
        Outcome::Expired if caller_first => {
            Err(timeout_error(occupant.pane, "prompt not started in time"))
        }
        Outcome::Expired => Err(ApiError::new(
            "agent_prompt_stalled",
            format!(
                "{} did not start after the prompt",
                pane_id_str(occupant.pane)
            ),
        )),
    }
}

fn agent_prompt(
    shared: &Shared,
    target: &Target,
    text: &str,
    wait: Option<&WaitSpec>,
    start: Instant,
    gone: &dyn Fn() -> bool,
) -> Result<Value, ApiError> {
    let caller = wait.and_then(|wait| deadline(start, wait.timeout_ms));
    let (occupant, was_working, turns, pasted) = {
        let mut st = lock(shared);
        let occupant = Occupant::resolve(&st, target)?;
        if occupant.check(&st)? == Status::Blocked {
            return Err(ApiError::new(
                "agent_blocked",
                format!(
                    "{} is blocked; nothing was sent",
                    pane_id_str(occupant.pane)
                ),
            ));
        }
        if caller.is_some_and(|end| Instant::now() >= end) {
            return Err(timeout_error(
                occupant.pane,
                "prompt timeout before submission; nothing was sent",
            ));
        }
        // Write-time guard check under the same lock as the paste, so a hold that returned
        // before this point never receives the prompt text.
        st.guard.refuse(occupant.pane)?;
        // The identity check and text write share a lock. Do not delegate to pane::submit,
        // which is intentionally identity-agnostic for ordinary shell commands.
        let pane = &st.panes[&occupant.pane];
        let was_working = own_status(pane, &st.cfg) == Status::Working;
        let turns = pane.turns;
        let pasted = pane_api::PendingInput::paste(&mut st, occupant.pane, text)?;
        st.mark_dirty();
        (occupant, was_working, turns, pasted)
    };
    // Enter follows only a paste the pane accepted.
    pasted.confirm()?;
    let delay = Duration::from_millis(SUBMIT_ENTER_DELAY_MS);
    std::thread::sleep(caller.map_or(delay, |end| {
        delay.min(end.saturating_duration_since(Instant::now()))
    }));
    let (entered, agent) = {
        let mut st = lock(shared);
        if occupant.check(&st)? == Status::Blocked {
            return Err(ApiError::new(
                "agent_blocked",
                format!(
                    "{} became blocked after text was pasted; Enter was not sent",
                    pane_id_str(occupant.pane)
                ),
            ));
        }
        if caller.is_some_and(|end| Instant::now() >= end) {
            return Err(timeout_error(
                occupant.pane,
                "text was pasted but prompt timed out before Enter",
            ));
        }
        // A hold or pause that arrived while the lock was released must stop the delayed Enter:
        // the pasted text stays in the composer, unsent.
        st.guard.refuse(occupant.pane)?;
        // A replacement after paste must never receive the delayed Enter.
        let entered = pane_api::PendingInput::write(&mut st, occupant.pane, b"\r")?;
        st.mark_dirty();
        (entered, pane_obj(&st, occupant.pane)?)
    };
    entered.confirm()?;
    let Some(wait) = wait else {
        return Ok(json!({"sent": true, "agent": agent}));
    };
    if !was_working {
        await_start(shared, occupant, caller, turns, gone)?;
    }
    let until = until_set(&wait.until);
    // `working` can be over before the first poll: the report is the evidence.
    let worked = |st: &State| {
        until.contains(&Status::Working) && st.panes[&occupant.pane].turns.working > turns.working
    };
    let (status, agent) = wait_for(shared, occupant, caller, gone, &until, worked)?;
    Ok(json!({"sent": true, "agent": agent, "status": status.as_str()}))
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
