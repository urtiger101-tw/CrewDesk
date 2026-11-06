//! Daemon glue: resolve the caller, run the pure core under the store gate, run a
//! scheduler tick, deliver offers through the Inbox and journal the events.
use super::policy::Caller;
use super::schema::SCHEMA_VERSION;
use super::state::{CollabState, Outcome};
use super::{Request, adapters, lease, store};
use crate::api::{ApiError, ApiResult, Reply, lock};
use crate::server::Shared;
use serde_json::json;
use std::path::Path;

fn store_path() -> Result<std::path::PathBuf, ApiError> {
    Ok(crate::brand::paths()?.collab.clone())
}

/// Same rule as `msg send`: the pane's live reported agent name is the identity.
fn resolve(shared: &Shared, pane: Option<usize>) -> Caller {
    let Some(pane) = pane else {
        return Caller::Human;
    };
    let st = lock(shared);
    st.panes
        .get(&pane)
        .and_then(|p| p.agent.as_ref())
        .filter(|a| a.instance != 0)
        .and_then(|a| a.name.clone())
        .map_or(Caller::Pane, Caller::Agent)
}

/// Pure dispatch, shared by the daemon and tests.
pub(super) fn apply(
    state: &mut CollabState,
    caller: &Caller,
    req: Request,
    now: u64,
) -> Result<Outcome, ApiError> {
    Ok(match req {
        Request::Schema => Outcome::new(json!({"schema_version": SCHEMA_VERSION})),
        Request::Agents => Outcome::new(state.agents_json(now)),
        Request::Register {
            provider,
            role,
            capabilities,
            max_parallel,
            caller: pane,
        } => {
            let reg = super::registry::Registration {
                provider,
                role,
                capabilities,
                max_parallel_tasks: max_parallel,
                pane_id: pane.map(crate::api::pane_id_str),
            };
            state.register(caller, reg, now)?
        }
        Request::Heartbeat { instance_id, .. } => state.heartbeat(caller, &instance_id, now)?,
        Request::Create { spec, .. } => state.create(caller, spec, now)?,
        Request::List { status } => {
            let tasks: Vec<_> = state
                .tasks
                .values()
                .filter(|t| status.is_none_or(|s| t.status == s))
                .map(|t| t.public())
                .collect();
            Outcome::new(json!({"tasks": tasks}))
        }
        Request::Get { task_id } => {
            Outcome::new(json!({"task": state.task_mut(&task_id)?.public()}))
        }
        Request::Claim { task_id, .. } => state.claim(caller, &task_id, now)?,
        Request::Accept { task_id, .. } => state.accept(caller, &task_id, now)?,
        Request::Progress {
            task_id,
            lease,
            blocked,
            note,
            ..
        } => state.progress(caller, &task_id, &lease, blocked, note, now)?,
        Request::Finish {
            task_id,
            lease,
            ok,
            review,
            note,
            ..
        } => state.finish(
            caller,
            &task_id,
            &lease,
            super::tasks::FinishReport { ok, review, note },
            now,
        )?,
        Request::Review {
            task_id,
            approve,
            note,
            ..
        } => state.review(caller, &task_id, approve, note, now)?,
        Request::Human { task_id, op, .. } => state.human(caller, &task_id, op, now)?,
    })
}

fn caller_pane(req: &Request) -> Option<usize> {
    match req {
        Request::Register { caller, .. }
        | Request::Heartbeat { caller, .. }
        | Request::Create { caller, .. }
        | Request::Claim { caller, .. }
        | Request::Accept { caller, .. }
        | Request::Progress { caller, .. }
        | Request::Finish { caller, .. }
        | Request::Review { caller, .. }
        | Request::Human { caller, .. } => *caller,
        _ => None,
    }
}

/// Deliver pending offers through `send`. A failed send leaves the offer pending so the
/// next tick retries with the same Inbox key, which the Inbox deduplicates.
pub(super) fn deliver(
    state: &mut CollabState,
    mut send: impl FnMut(&str, &str, String) -> Result<String, ApiError>,
) -> Vec<(String, String)> {
    let mut delivered = Vec::new();
    for (task_id, agent_id) in state.undelivered() {
        let Some(provider) = state.agents.get(&agent_id).map(|a| a.provider) else {
            continue;
        };
        let Some(task) = state.tasks.get(&task_id) else {
            continue;
        };
        let adapter = adapters::for_provider(provider);
        debug_assert_eq!(adapter.provider(), provider);
        let envelope = adapter.envelope(task);
        let key = task.offer_key();
        if let Ok(id) = send(&key, &agent_id, envelope)
            && let Some(task) = state.tasks.get_mut(&task_id)
        {
            task.offer_message_id = Some(id.clone());
            delivered.push((task_id, id));
        }
    }
    delivered
}

fn run(path: &Path, caller: &Caller, req: Option<Request>, now: u64) -> Result<Outcome, ApiError> {
    store::with_state(path, |state| {
        let mut out = match req {
            Some(req) => apply(state, caller, req, now)?,
            None => Outcome::default(),
        };
        let tick = state.tick(now, None);
        out.events.extend(tick.events);
        for (task_id, message_id) in deliver(state, crate::inbox::deliver_system) {
            out.events.push((
                super::schema::EventKind::TaskOffered,
                json!({"task_id": task_id, "message_id": message_id, "delivered": true}),
            ));
        }
        Ok(out)
    })
}

fn journal(shared: &Shared, out: &Outcome) {
    if out.events.is_empty() {
        return;
    }
    let mut st = lock(shared);
    for (kind, data) in &out.events {
        st.events.record(kind.as_str(), None, data.clone());
    }
}

pub fn handle(shared: &Shared, req: Request) -> ApiResult {
    let caller = resolve(shared, caller_pane(&req));
    let out = run(&store_path()?, &caller, Some(req), lease::now_ms())?;
    journal(shared, &out);
    Ok(Reply::Json(out.value))
}

/// Housekeeping tick from the daemon thread. Skips work when no store exists yet.
pub fn tick(shared: &Shared) {
    let Ok(path) = store_path() else { return };
    if !path.exists() {
        return;
    }
    match run(&path, &Caller::Human, None, lease::now_ms()) {
        Ok(out) => journal(shared, &out),
        Err(e) => crate::log!("collab tick failed: {}", e.message),
    }
}
