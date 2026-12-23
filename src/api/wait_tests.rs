//! `agent prompt --wait` and `agent wait` against reports that arrive faster than a poll, and
//! against a parent whose subagents are still running.
use super::*;
use crate::server::input_writer::QueuedWriter;
use serde_json::Value;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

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
