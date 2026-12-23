//! `agent prompt --wait` and `agent wait` against reports that arrive faster than a poll, and
//! against a parent whose subagents are still running.
use super::*;
use crate::server::input_writer::QueuedWriter;
use crate::subagent::{ChildKey, Event, Outcome};
use serde_json::Value;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// On the pane's Enter, reports `states` in one burst shortly after it: the hooks of a turn
/// that is over before the next poll.
struct Hooks {
    hub: Arc<Mutex<Weak<Mutex<State>>>>,
    states: Vec<Status>,
}

impl Write for Hooks {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes == b"\r"
            && let Some(shared) = self.hub.lock().unwrap().upgrade()
        {
            std::thread::sleep(Duration::from_millis(30));
            for &state in &self.states {
                report(&shared, state);
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn report(shared: &Shared, state: Status) {
    handle(
        shared,
        Request::PaneReportAgent {
            pane: 9,
            source: "test".into(),
            agent: "claude".into(),
            state,
            message: None,
            seq: None,
            resume: Vec::new(),
        },
    )
    .unwrap();
}

/// A hub whose pane 9 hosts an idle agent that answers Enter with `states`.
fn hub(states: Vec<Status>) -> Shared {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let back = Arc::new(Mutex::new(Weak::new()));
    state.panes.get_mut(&9).unwrap().writer = QueuedWriter::new(Box::new(Hooks {
        hub: back.clone(),
        states,
    }))
    .unwrap();
    let shared = Arc::new(Mutex::new(state));
    *back.lock().unwrap() = Arc::downgrade(&shared);
    report(&shared, Status::Idle);
    shared
}

fn prompt(shared: &Shared, until: &[Status]) -> Result<Value, ApiError> {
    let request = Request::AgentPrompt {
        target: Target::Pane(9),
        text: "hello".into(),
        wait: Some(WaitSpec {
            until: until.to_vec(),
            timeout_ms: Some(20_000),
        }),
    };
    handle(shared, request).map(json_of)
}

fn json_of(reply: Reply) -> Value {
    match reply {
        Reply::Json(value) => value,
        other => panic!("expected JSON, got {other:?}"),
    }
}

#[test]
fn a_turn_shorter_than_a_poll_completes_a_waited_prompt() {
    let shared = hub(vec![Status::Working, Status::Idle]);
    let reply = prompt(&shared, &[]).expect("the prompt ran, so it must not report a stall");
    assert_eq!(reply["sent"], true);
    assert_eq!(reply["agent"]["agent"]["state"], "idle");
}

#[test]
fn waiting_until_working_accepts_a_turn_that_already_finished() {
    let shared = hub(vec![Status::Working, Status::Idle]);
    let reply = prompt(&shared, &[Status::Working]).expect("the agent did work on the prompt");
    assert_eq!(reply["sent"], true);
}

#[test]
fn reports_from_before_the_prompt_do_not_count_as_a_start() {
    let shared = hub(Vec::new());
    report(&shared, Status::Working);
    report(&shared, Status::Idle);
    assert_eq!(
        prompt(&shared, &[]).unwrap_err().code,
        "agent_prompt_stalled"
    );
}

fn subagent(shared: &Shared, child: &str, event: Event) {
    let key = ChildKey {
        pane: 9,
        source: "test".into(),
        child: child.into(),
    };
    handle(
        shared,
        Request::Subagent(crate::subagent::Request::Event { key, event }),
    )
    .unwrap();
}

fn start() -> Event {
    Event::Start {
        agent: Some("claude".into()),
        label: None,
    }
}

fn status_of(shared: &Shared) -> Value {
    let reply = handle(shared, Request::PaneGet { pane: 9 }).unwrap();
    json_of(reply)["pane"]["status"].clone()
}

#[test]
fn a_parent_with_a_running_subagent_is_working_until_the_child_completes() {
    let shared = hub(Vec::new());
    subagent(&shared, "a", start());
    assert_eq!(status_of(&shared), "working");
    let wait = |timeout_ms| {
        let request = Request::AgentWait {
            target: Target::Pane(9),
            wait: WaitSpec {
                until: vec![Status::Done, Status::Idle],
                timeout_ms: Some(timeout_ms),
            },
        };
        handle(&shared, request)
    };
    assert_eq!(wait(300).unwrap_err().code, "timeout");
    let outcome = Outcome::Completed;
    subagent(&shared, "a", Event::Complete { outcome });
    assert!(wait(2000).is_ok());
    assert_eq!(status_of(&shared), "idle");
}

#[test]
fn a_running_subagent_does_not_count_as_the_prompt_starting() {
    let shared = hub(Vec::new());
    subagent(&shared, "a", start());
    assert_eq!(
        prompt(&shared, &[]).unwrap_err().code,
        "agent_prompt_stalled"
    );
}

#[test]
fn a_subagent_record_that_never_closes_stops_holding_its_parent() {
    let shared = hub(Vec::new());
    subagent(&shared, "a", start());
    let now = Instant::now();
    let until = lock(&shared).panes[&9].subagent_hold.expect("held");
    assert!(until > now && until <= now + agent::SUBAGENT_SILENCE_LIMIT);
    // The child's last event is now older than the limit.
    lock(&shared).panes.get_mut(&9).unwrap().subagent_hold = Some(now);
    assert_eq!(status_of(&shared), "idle");
}

#[test]
fn a_reported_stop_or_an_ended_parent_releases_the_hold() {
    let shared = hub(Vec::new());
    subagent(&shared, "a", start());
    subagent(&shared, "a", Event::StopReported);
    assert_eq!(status_of(&shared), "idle");
    subagent(&shared, "b", start());
    assert_eq!(status_of(&shared), "working");
    let release = Request::PaneReleaseAgent {
        pane: 9,
        source: "test".into(),
        agent: "claude".into(),
        seq: None,
    };
    handle(&shared, release).unwrap();
    assert!(lock(&shared).panes[&9].subagent_hold.is_none());
}
