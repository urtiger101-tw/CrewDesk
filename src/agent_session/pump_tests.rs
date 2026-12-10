//! Pump and handler tests against a scripted in-process agent (no agent binary is started,
//! except one real `rustc` spawn that exercises the transport's failure path).
use super::handlers::{self, Launcher};
use super::pump::{self, Agent, Launch};
use super::tests::{permission, turn_completed};
use super::*;
use crate::api::{ApiError, Reply, lock};
use crate::guard::Hold;
use crewdesk_agent_protocol::transport::Step;
use crewdesk_agent_protocol::{
    Capabilities, Codec, CodecError, Decision, Decoded, Event, LaunchOptions, Provider,
};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the test controls and observes of the fake agent.
#[derive(Default)]
struct Script {
    ready: bool,
    turn: bool,
    steps: VecDeque<Vec<Event>>,
    eof: bool,
    sent: Vec<String>,
    panic: bool,
    /// Make `step` block this long once (to starve command handling).
    stall: Option<Duration>,
    /// Make the next `send` block this long first (a full stdin pipe).
    send_stall: Option<Duration>,
}

type ScriptRef = Arc<Mutex<Script>>;

struct FakeCodec(ScriptRef);

impl Codec for FakeCodec {
    fn provider(&self) -> Provider {
        Provider::Claude
    }
    fn capabilities(&self) -> Capabilities {
        crewdesk_agent_protocol::codec(Provider::Claude).capabilities()
    }
    fn launch_args(&self, _: &LaunchOptions) -> Vec<String> {
        Vec::new()
    }
    fn start(&mut self, _: &LaunchOptions) -> Vec<String> {
        Vec::new()
    }
    fn decode(&mut self, _: &str) -> Decoded {
        Decoded::default()
    }
    fn on_eof(&mut self) -> Vec<Event> {
        Vec::new()
    }
    fn ready(&self) -> bool {
        self.0.lock().unwrap().ready
    }
    fn turn_running(&self) -> bool {
        self.0.lock().unwrap().turn
    }
    fn prompt(&mut self, text: &str) -> Result<Vec<String>, CodecError> {
        let mut s = self.0.lock().unwrap();
        if !s.ready {
            return Err(CodecError::NotReady);
        }
        if s.turn {
            return Err(CodecError::Busy);
        }
        s.turn = true;
        Ok(vec![format!("prompt:{text}")])
    }
    fn steer(&mut self, text: &str) -> Result<Vec<String>, CodecError> {
        if !self.0.lock().unwrap().turn {
            return Err(CodecError::NotReady);
        }
        Ok(vec![format!("steer:{text}")])
    }
    fn respond_permission(&mut self, id: &str, d: &Decision) -> Result<Vec<String>, CodecError> {
        let tag = match d {
            Decision::Select { option_id } => format!("select={option_id}"),
            Decision::Answer { answers } => format!("answer={}", json!(answers)),
            Decision::Deny { .. } => "deny".into(),
            Decision::Cancel => "cancel".into(),
        };
        Ok(vec![format!("respond:{id}:{tag}")])
    }
    fn interrupt(&mut self) -> Result<Vec<String>, CodecError> {
        Ok(if self.0.lock().unwrap().turn {
            vec!["interrupt".into()]
        } else {
            Vec::new()
        })
    }
}

struct FakeAgent {
    script: ScriptRef,
    codec: FakeCodec,
}

impl Agent for FakeAgent {
    fn codec(&mut self) -> &mut dyn Codec {
        &mut self.codec
    }
    fn step(&mut self, timeout: Duration) -> Step {
        let (batch, eof, stall) = {
            let mut s = self.script.lock().unwrap();
            assert!(!s.panic, "scripted pump panic");
            let batch = s.steps.pop_front();
            if let Some(events) = &batch {
                for e in events {
                    match e {
                        Event::TurnStarted { .. } => s.turn = true,
                        Event::TurnCompleted { .. } => s.turn = false,
                        _ => {}
                    }
                }
            }
            (batch, s.eof, s.stall.take())
        };
        if let Some(stall) = stall {
            std::thread::sleep(stall);
        }
        match batch {
            Some(events) => Step::Events(events),
            None if eof => Step::Exited(Vec::new()),
            None => {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                Step::Timeout
            }
        }
    }
    fn send(&mut self, lines: Vec<String>) -> std::io::Result<()> {
        let stall = self.script.lock().unwrap().send_stall.take();
        if let Some(stall) = stall {
            std::thread::sleep(stall);
        }
        self.script.lock().unwrap().sent.extend(lines);
        Ok(())
    }
    fn stderr_tail(&self) -> String {
        "fake stderr line".into()
    }
}

struct Hub {
    shared: crate::server::Shared,
    script: ScriptRef,
    launcher: Box<Launcher>,
}

impl Hub {
    fn new() -> Self {
        let (state, _, _) = crate::server::mock_pane_state();
        let script: ScriptRef = Arc::default();
        let for_launch = Arc::clone(&script);
        let launcher: Box<Launcher> = Box::new(move |_provider, _opts| {
            let script = Arc::clone(&for_launch);
            let launch: Launch = Box::new(move || {
                let agent = FakeAgent {
                    codec: FakeCodec(Arc::clone(&script)),
                    script,
                };
                Ok((Box::new(agent) as Box<dyn Agent>, None))
            });
            Ok(launch)
        });
        Self {
            shared: Arc::new(Mutex::new(state)),
            script,
            launcher,
        }
    }

    fn call(&self, request: Request) -> Result<Value, ApiError> {
        handlers::handle(&self.shared, request, &*self.launcher).map(|reply| match reply {
            Reply::Json(v) => v,
            Reply::Text(t) => panic!("unexpected text reply {t}"),
        })
    }

    fn start(&self, provider: &str, prompt: Option<&str>) -> Result<String, ApiError> {
        self.call(start_request(provider, prompt))
            .map(|v| v["session"].as_str().unwrap().to_owned())
    }

    fn script(&self) -> std::sync::MutexGuard<'_, Script> {
        self.script.lock().unwrap()
    }

    fn push(&self, events: Vec<Event>) {
        self.script().steps.push_back(events);
    }

    fn wait(&self, session: &str, states: &[SessionState]) -> Result<Value, ApiError> {
        self.call(Request::Wait {
            session: session.into(),
            states: states.to_vec(),
            timeout_ms: 5000,
        })
    }

    fn read(&self, session: &str) -> Result<Value, ApiError> {
        self.call(Request::Read {
            session: session.into(),
        })
    }

    fn prompt(&self, session: &str, text: &str) -> Result<Value, ApiError> {
        self.call(Request::Prompt {
            session: session.into(),
            text: text.into(),
            epoch: None,
        })
    }

    fn respond(
        &self,
        session: &str,
        request_id: &str,
        d: RespondDecision,
    ) -> Result<Value, ApiError> {
        self.call(Request::Respond {
            session: session.into(),
            request_id: request_id.into(),
            decision: d,
            epoch: None,
        })
    }

    fn epoch(&self) -> String {
        lock(&self.shared).events.epoch().to_owned()
    }

    fn journal(&self, kind: &str) -> Vec<Value> {
        let Reply::Json(v) = crate::events::handle(
            &self.shared,
            crate::events::Request::Read {
                after: 0,
                limit: 512,
                epoch: None,
                timeout_ms: 0,
                kinds: vec![kind.into()],
                pane: None,
            },
        )
        .unwrap() else {
            panic!("events");
        };
        v["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["data"].clone())
            .collect()
    }

    fn ready_idle(&self, session: &str) {
        self.script().ready = true;
        self.wait(session, &[SessionState::Idle]).unwrap();
    }
}

fn start_request(provider: &str, prompt: Option<&str>) -> Request {
    Request::Start {
        provider: provider.into(),
        cwd: std::env::temp_dir().display().to_string(),
        model: None,
        approval: Approval::ReadOnly,
        pane: Some(9),
        prompt: prompt.map(str::to_owned),
        accept_unenforced: false,
    }
}

fn select(option: &str) -> RespondDecision {
    RespondDecision::Select {
        option_id: option.into(),
    }
}

fn hold() -> Hold {
    Hold {
        reason: None,
        since_ms: 0,
    }
}

#[test]
fn start_returns_at_once_and_state_comes_from_the_protocol() {
    let hub = Hub::new();
    let before = lock(&hub.shared).agent_sessions.revision();
    let s = hub.start("claude", None).unwrap();
    assert_eq!(s, "s1");
    {
        let st = lock(&hub.shared);
        assert!(
            st.agent_sessions.revision() > before,
            "start bumps the revision"
        );
        assert_eq!(
            st.agent_sessions.published,
            st.agent_sessions.revision(),
            "viewers were woken (desktop invalidated)"
        );
    }
    let view = hub.read(&s).unwrap();
    assert_eq!(view["state"], "starting");
    assert_eq!(view["pane_id"], 9);
    // Silence never changes the state.
    assert_eq!(
        hub.call(Request::Wait {
            session: s.clone(),
            states: vec![SessionState::Idle],
            timeout_ms: 200,
        })
        .unwrap_err()
        .code,
        "timeout"
    );
    hub.ready_idle(&s);
    let r1 = lock(&hub.shared).agent_sessions.revision();
    let reply = hub.prompt(&s, "hello").unwrap();
    // Ordering: the reply comes after the session is marked working.
    assert_eq!(reply["state"], "working");
    assert_eq!(hub.read(&s).unwrap()["state"], "working");
    assert!(lock(&hub.shared).agent_sessions.revision() > r1);
    assert_eq!(hub.script().sent, vec!["prompt:hello".to_owned()]);
    hub.push(vec![
        Event::AssistantText {
            item_id: None,
            text: "hi".into(),
            delta: false,
        },
        turn_completed(),
    ]);
    let idle = hub.wait(&s, &[SessionState::Idle]).unwrap();
    let kinds: Vec<&str> = idle["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["user", "assistant", "turn_end"]);
    assert_eq!(hub.journal("agent_session.started").len(), 1);
    assert_eq!(hub.journal("agent_session.turn")[0]["outcome"], "completed");
    let listed = hub.call(Request::List).unwrap();
    assert_eq!(listed["daemon_epoch"], hub.epoch());
    assert_eq!(listed["sessions"][0]["id"], "s1");
}

#[test]
fn start_prompt_is_sent_after_the_handshake_without_an_idle_gap() {
    let hub = Hub::new();
    let s = hub.start("codex", Some("first")).unwrap();
    hub.script().ready = true;
    let view = hub
        .wait(&s, &[SessionState::Idle, SessionState::Working])
        .unwrap();
    assert_eq!(view["state"], "working");
    assert_eq!(hub.script().sent, vec!["prompt:first".to_owned()]);
    let states: Vec<Value> = hub
        .journal("agent_session.state")
        .into_iter()
        .map(|d| d["state"].clone())
        .collect();
    assert_eq!(states, [json!("working")]);
}

#[test]
fn permission_answers_are_validated_guarded_and_journalled() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    hub.prompt(&s, "go").unwrap();
    hub.push(vec![permission("r1")]);
    let blocked = hub.wait(&s, &[SessionState::Blocked]).unwrap();
    assert_eq!(blocked["pending"][0]["request_id"], "r1");
    assert!(
        blocked["pending"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("rm -rf")
    );
    assert_eq!(hub.journal("agent_session.permission")[0]["tool"], "Bash");
    assert_eq!(
        hub.respond(&s, "r1", select("allow_always"))
            .unwrap_err()
            .code,
        "unknown_option"
    );
    assert_eq!(
        hub.respond(&s, "nope", RespondDecision::Cancel)
            .unwrap_err()
            .code,
        "unknown_request"
    );
    lock(&hub.shared).guard.held.insert(9, hold());
    assert_eq!(
        hub.respond(&s, "r1", select("allow_once"))
            .unwrap_err()
            .code,
        "pane_held"
    );
    // Deny is always allowed, even while held.
    let reply = hub
        .respond(
            &s,
            "r1",
            RespondDecision::Deny {
                message: Some("no".into()),
            },
        )
        .unwrap();
    assert_eq!(reply["decision"], "deny");
    assert_eq!(hub.read(&s).unwrap()["state"], "working");
    lock(&hub.shared).guard.held.clear();
    hub.push(vec![permission("r2")]);
    hub.wait(&s, &[SessionState::Blocked]).unwrap();
    let reply = hub.respond(&s, "r2", select("allow_once")).unwrap();
    assert_eq!(reply["decision"], "allow_once");
    let sent = hub.script().sent.clone();
    assert!(sent.contains(&"respond:r1:deny".to_owned()), "{sent:?}");
    assert!(sent.contains(&"respond:r2:select=allow_once".to_owned()));
    let answers = hub.journal("agent_session.permission_answered");
    assert_eq!(
        answers,
        [
            json!({"session": "s1", "request_id": "r1", "decision": "deny"}),
            json!({"session": "s1", "request_id": "r2", "decision": "allow_once"}),
        ]
    );
    // An answered request is no longer pending.
    assert_eq!(
        hub.respond(&s, "r2", RespondDecision::Cancel)
            .unwrap_err()
            .code,
        "unknown_request"
    );
}

#[test]
fn question_answer_retry_is_guarded_and_secret_values_stay_out_of_history() {
    let hub = Hub::new();
    let s = hub.start("codex", None).unwrap();
    hub.ready_idle(&s);
    hub.prompt(&s, "go").unwrap();
    let wire = json!({"id":"rpc-3","method":"item/tool/requestUserInput","params":{
        "threadId":"t","turnId":"u","itemId":"i","isBlocking":true,
        "questions":[{"id":"color","header":"Color","question":"Which color?","options":[{"label":"Blue","description":"Cool"}]},
        {"id":"token","header":"Token","question":"Enter token","isSecret":true}]
    }});
    let mut provider = crewdesk_agent_protocol::codec(Provider::Codex);
    hub.push(provider.decode(&wire.to_string()).events);
    let view = hub.wait(&s, &[SessionState::Blocked]).unwrap();
    let pending = &view["pending"][0];
    let id = pending["request_id"].as_str().unwrap();
    let qs = &pending["questions"];
    assert_eq!(qs[0]["id"], "color");
    assert_eq!(qs[0]["question"], "Which color?");
    assert_eq!(qs[0]["options"][0]["description"], "Cool");
    assert_eq!(qs[1]["secret"], true);
    assert_eq!(hub.read(&s).unwrap()["pending"][0]["questions"], *qs);
    assert_eq!(
        hub.call(Request::List).unwrap()["sessions"][0]["pending"][0]["questions"],
        *qs
    );
    let answer = |map| RespondDecision::Answer {
        answers: serde_json::from_value(map).unwrap(),
    };
    for (map, issue) in [
        (
            json!({"unknown":["x"]}),
            "missing ids: [color, token]; unknown ids: [unknown]",
        ),
        (
            json!({"color":["Red"],"token":["sensitive-fixture-value"]}),
            "offered label",
        ),
        (
            json!({"color":["Blue"],"token":["a","b"]}),
            "number of answers",
        ),
    ] {
        let err = hub.respond(&s, id, answer(map)).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        assert!(
            err.message.contains(issue)
                && err
                    .message
                    .contains("expected question ids: [color, token]")
        );
        assert!(!err.message.contains("sensitive-fixture-value"));
    }
    assert_eq!(
        hub.respond(&s, id, select("decline")).unwrap_err().code,
        "invalid_argument"
    );
    let from_cli = |epoch: &str| {
        super::cli::parse(
            "respond",
            &[
                s.clone(),
                id.into(),
                "--answer=color=Blue".into(),
                "--answer".into(),
                "token=sensitive-fixture-value".into(),
                "--epoch".into(),
                epoch.into(),
            ],
            "",
        )
        .unwrap()
    };
    assert_eq!(
        hub.call(from_cli("old-epoch")).unwrap_err().code,
        "stale_epoch"
    );
    lock(&hub.shared).guard.held.insert(9, hold());
    assert_eq!(
        hub.call(from_cli(&hub.epoch())).unwrap_err().code,
        "pane_held"
    );
    assert!(hub.journal("agent_session.permission_answered").is_empty());
    assert_eq!(&hub.read(&s).unwrap()["pending"][0], pending);
    lock(&hub.shared).guard.held.clear();
    let ack = hub.call(from_cli(&hub.epoch())).unwrap();
    assert_eq!(ack["decision"], "answer");
    let sent = hub.script().sent.last().unwrap().clone();
    assert_eq!(
        sent,
        format!(
            "respond:{id}:answer={}",
            json!({"color":["Blue"],"token":["sensitive-fixture-value"]})
        )
    );
    let read = hub.read(&s).unwrap();
    let snapshot = hub.call(Request::List).unwrap();
    let journal = hub.journal("agent_session.permission_answered");
    assert_eq!(journal[0]["text"], "Color: Blue\nToken: (hidden)");
    assert!(read["pending"].as_array().unwrap().is_empty());
    assert!(
        read["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["status"] == "answer" && e["text"] == journal[0]["text"])
    );
    for output in [ack, read, snapshot, json!(journal)] {
        assert!(!output.to_string().contains("sensitive-fixture-value"));
    }
}

#[test]
fn guard_refuses_input_but_always_allows_interrupt_and_stop() {
    let hub = Hub::new();
    let s = hub.start("codex", None).unwrap();
    hub.ready_idle(&s);
    lock(&hub.shared).guard.held.insert(9, hold());
    assert_eq!(hub.prompt(&s, "x").unwrap_err().code, "pane_held");
    assert_eq!(
        hub.call(Request::Steer {
            session: s.clone(),
            text: "x".into(),
            epoch: None,
        })
        .unwrap_err()
        .code,
        "pane_held"
    );
    assert!(hub.script().sent.is_empty(), "nothing reached the agent");
    let interrupted = hub
        .call(Request::Interrupt {
            session: s.clone(),
            epoch: None,
        })
        .unwrap();
    assert_eq!(interrupted["interrupted"], false, "no turn was running");
    lock(&hub.shared).guard.held.clear();
    lock(&hub.shared).guard.paused_all = Some(hold());
    assert_eq!(hub.prompt(&s, "x").unwrap_err().code, "guard_paused");
    assert_eq!(
        hub.start("codex", Some("go")).unwrap_err().code,
        "guard_paused"
    );
    let other = hub.start("codex", None).unwrap();
    assert_eq!(other, "s2", "a start without a prompt writes nothing");
    let stopped = hub
        .call(Request::Stop {
            session: s.clone(),
            epoch: None,
        })
        .unwrap();
    assert_eq!(stopped["stopped"], true);
    assert_eq!(hub.read(&s).unwrap()["state"], "exited");
}

#[test]
fn stale_epoch_is_refused_and_the_current_one_accepted() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    let stale = |request: Request| hub.call(request).unwrap_err().code;
    let epoch = Some("not-this-hub".to_owned());
    assert_eq!(
        stale(Request::Prompt {
            session: s.clone(),
            text: "x".into(),
            epoch: epoch.clone(),
        }),
        "stale_epoch"
    );
    assert_eq!(
        stale(Request::Steer {
            session: s.clone(),
            text: "x".into(),
            epoch: epoch.clone(),
        }),
        "stale_epoch"
    );
    assert_eq!(
        stale(Request::Respond {
            session: s.clone(),
            request_id: "r".into(),
            decision: RespondDecision::Cancel,
            epoch: epoch.clone(),
        }),
        "stale_epoch"
    );
    assert_eq!(
        stale(Request::Interrupt {
            session: s.clone(),
            epoch: epoch.clone(),
        }),
        "stale_epoch"
    );
    assert_eq!(
        stale(Request::Stop {
            session: s.clone(),
            epoch,
        }),
        "stale_epoch"
    );
    hub.call(Request::Prompt {
        session: s.clone(),
        text: "x".into(),
        epoch: Some(hub.epoch()),
    })
    .unwrap();
}

#[test]
fn stop_ends_a_live_session_then_removes_it_and_ids_are_never_reused() {
    let hub = Hub::new();
    let s1 = hub.start("claude", None).unwrap();
    let stop = |s: &str| {
        hub.call(Request::Stop {
            session: s.into(),
            epoch: None,
        })
    };
    let r0 = lock(&hub.shared).agent_sessions.revision();
    assert_eq!(stop(&s1).unwrap()["stopped"], true);
    assert!(lock(&hub.shared).agent_sessions.revision() > r0);
    let ended = hub.wait(&s1, &[SessionState::Exited]).unwrap();
    assert_eq!(ended["state"], "exited");
    assert_eq!(hub.prompt(&s1, "x").unwrap_err().code, "session_ended");
    assert_eq!(hub.journal("agent_session.ended").len(), 1);
    assert_eq!(stop(&s1).unwrap()["removed"], true);
    assert_eq!(hub.read(&s1).unwrap_err().code, "session_not_found");
    assert_eq!(stop(&s1).unwrap_err().code, "session_not_found");
    assert_eq!(hub.start("claude", None).unwrap(), "s2");
}

#[test]
fn a_full_store_evicts_the_oldest_ended_session_or_refuses() {
    let hub = Hub::new();
    let ids: Vec<String> = (0..crewdesk_proto::agent_session::MAX_SESSIONS)
        .map(|_| hub.start("claude", None).unwrap())
        .collect();
    assert_eq!(
        hub.start("claude", None).unwrap_err().code,
        "too_many_sessions"
    );
    for s in [&ids[3], &ids[5]] {
        hub.call(Request::Stop {
            session: s.clone(),
            epoch: None,
        })
        .unwrap();
    }
    let next = hub.start("claude", None).unwrap();
    assert_eq!(next, "s17");
    assert_eq!(hub.read(&ids[3]).unwrap_err().code, "session_not_found");
    assert_eq!(hub.read(&ids[5]).unwrap()["state"], "exited");
    lock(&hub.shared).agent_sessions.stop_all();
}

#[test]
fn closing_the_pane_stops_its_sessions() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    {
        let mut st = lock(&hub.shared);
        st.agent_sessions.pane_removed(9);
        flush(&mut st);
        assert_eq!(st.agent_sessions.published, st.agent_sessions.revision());
    }
    assert_eq!(hub.read(&s).unwrap()["state"], "exited");
    // The pump notices and lets go of the session.
    let deadline = Instant::now() + Duration::from_secs(5);
    while lock(&hub.shared)
        .agent_sessions
        .get(1)
        .unwrap()
        .control
        .commands
        .is_some()
    {
        assert!(Instant::now() < deadline, "pump did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(hub.journal("agent_session.ended").len(), 1);
}

#[test]
fn a_pump_panic_fails_the_session_not_the_hub() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.script().panic = true;
    let failed = hub.wait(&s, &[SessionState::Failed]).unwrap();
    assert!(
        failed["last_error"]
            .as_str()
            .unwrap()
            .contains("scripted pump panic"),
        "{failed}"
    );
    assert_eq!(hub.start("claude", None).unwrap(), "s2");
}

#[test]
fn agent_exit_ends_the_session_and_a_failed_handshake_fails_it() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    hub.script().eof = true;
    assert_eq!(
        hub.wait(&s, &[SessionState::Exited]).unwrap()["state"],
        "exited"
    );

    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.script().eof = true;
    let failed = hub.wait(&s, &[SessionState::Failed]).unwrap();
    assert_eq!(failed["last_error"], "fake stderr line");
    // A waiter for a state the session can no longer reach is told so.
    assert_eq!(
        hub.wait(&s, &[SessionState::Idle]).unwrap_err().code,
        "session_ended"
    );
}

#[test]
fn too_many_pending_requests_are_denied_by_the_pump() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    hub.prompt(&s, "go").unwrap();
    let max = crewdesk_proto::agent_session::MAX_PENDING;
    hub.push((0..=max).map(|n| permission(&format!("r{n}"))).collect());
    hub.wait(&s, &[SessionState::Blocked]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let denial = format!("respond:r{max}:deny");
    while !hub.script().sent.contains(&denial) {
        assert!(Instant::now() < deadline, "extra request was not denied");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        hub.read(&s).unwrap()["pending"].as_array().unwrap().len(),
        max
    );
}

#[test]
fn a_stalled_pump_makes_commands_fail_as_unresponsive() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    hub.script().stall = Some(handlers::REPLY_TIMEOUT + Duration::from_secs(1));
    // Let the pump enter the stalled step before the command is queued.
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    assert_eq!(hub.prompt(&s, "x").unwrap_err().code, "agent_unresponsive");
    assert!(started.elapsed() < handlers::REPLY_TIMEOUT + Duration::from_secs(1));
    // The hub lock was free the whole time.
    assert_eq!(hub.read(&s).unwrap()["state"], "idle");
    // The agent unblocks: the withdrawn prompt is never sent, and nothing changes for it.
    let revision = lock(&hub.shared).agent_sessions.revision();
    std::thread::sleep(Duration::from_millis(1500));
    hub.push(vec![Event::Notice {
        message: "agent is back".into(),
    }]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while lock(&hub.shared).agent_sessions.revision() == revision {
        assert!(Instant::now() < deadline, "pump did not resume");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(hub.script().sent.is_empty(), "{:?}", hub.script().sent);
    let view = hub.read(&s).unwrap();
    assert_eq!(view["state"], "idle");
    assert!(
        view["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] != "user"),
        "{view}"
    );
    let states: Vec<Value> = hub
        .journal("agent_session.state")
        .into_iter()
        .map(|d| d["state"].clone())
        .collect();
    assert_eq!(states, [json!("idle")], "no working state was journalled");
    // A fresh prompt after the agent is back goes through once.
    hub.prompt(&s, "y").unwrap();
    assert_eq!(hub.script().sent, vec!["prompt:y".to_owned()]);
}

#[test]
fn a_command_the_pump_already_took_is_awaited_not_reported_withdrawn() {
    let hub = Hub::new();
    let s = hub.start("claude", None).unwrap();
    hub.ready_idle(&s);
    // The pump takes the prompt and then blocks writing it past the first deadline.
    hub.script().send_stall = Some(handlers::REPLY_TIMEOUT + Duration::from_secs(1));
    let started = Instant::now();
    let reply = hub.prompt(&s, "slow").unwrap();
    assert!(started.elapsed() >= handlers::REPLY_TIMEOUT);
    assert_eq!(reply["state"], "working");
    assert_eq!(hub.script().sent, vec!["prompt:slow".to_owned()]);
}

#[test]
fn claims_go_to_exactly_one_side() {
    let taken = pump::Claim::default();
    assert!(taken.take());
    assert!(!taken.abandon(), "a taken command cannot be withdrawn");
    assert!(!taken.take());
    let abandoned = pump::Claim::default();
    assert!(abandoned.abandon());
    assert!(!abandoned.take(), "an abandoned command is never acted on");
}

#[test]
fn start_validates_provider_cwd_pane_and_read_only() {
    let hub = Hub::new();
    let code = |request: Request| hub.call(request).unwrap_err().code;
    assert_eq!(code(start_request("vim", None)), "invalid_argument");
    let mut bad_cwd = start_request("codex", None);
    if let Request::Start { cwd, .. } = &mut bad_cwd {
        *cwd = "relative/dir".into();
    }
    assert_eq!(code(bad_cwd), "invalid_argument");
    let mut missing_cwd = start_request("codex", None);
    if let Request::Start { cwd, .. } = &mut missing_cwd {
        *cwd = std::env::temp_dir()
            .join("crewdesk-no-such-dir-agent-session")
            .display()
            .to_string();
    }
    assert_eq!(code(missing_cwd), "invalid_argument");
    let mut bad_pane = start_request("codex", None);
    if let Request::Start { pane, .. } = &mut bad_pane {
        *pane = Some(404);
    }
    assert_eq!(code(bad_pane), "pane_not_found");
    for acp in ["agy", "gemini"] {
        assert_eq!(code(start_request(acp, None)), "read_only_unenforced");
    }
    let mut accepted = start_request("agy", None);
    if let Request::Start {
        accept_unenforced, ..
    } = &mut accepted
    {
        *accept_unenforced = true;
    }
    let s = hub.call(accepted).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(hub.read(&s).unwrap()["enforces_read_only"], false);
    let mut ask = start_request("gemini", None);
    if let Request::Start { approval, .. } = &mut ask {
        *approval = Approval::Ask;
    }
    hub.call(ask).unwrap();
    assert_eq!(
        code(Request::Read {
            session: "p1".into()
        }),
        "invalid_argument"
    );
    assert_eq!(
        code(Request::Read {
            session: "s99".into()
        }),
        "session_not_found"
    );
}

/// The real launch path with a real process: `rustc` given Claude's protocol flags exits at
/// once, so the handshake fails and the session fails with the agent's stderr.
#[test]
fn a_real_agent_that_exits_during_the_handshake_fails_the_session() {
    let (state, _, _) = crate::server::mock_pane_state();
    let shared = Arc::new(Mutex::new(state));
    let launcher = |provider: Provider, opts: LaunchOptions| -> Result<Launch, ApiError> {
        let codec = crewdesk_agent_protocol::codec(provider);
        Ok(Box::new(move || {
            let session = crewdesk_agent_protocol::transport::Session::start(
                codec,
                std::path::Path::new("rustc"),
                &opts,
                false,
            )?;
            let killer = session.transport.killer();
            Ok((Box::new(session) as Box<dyn Agent>, Some(killer)))
        }))
    };
    let Reply::Json(v) =
        handlers::handle(&shared, start_request("claude", None), &launcher).unwrap()
    else {
        panic!("json");
    };
    let s = v["session"].as_str().unwrap().to_owned();
    let Reply::Json(failed) = handlers::handle(
        &shared,
        Request::Wait {
            session: s,
            states: vec![SessionState::Failed, SessionState::Exited],
            timeout_ms: 60_000,
        },
        &launcher,
    )
    .unwrap() else {
        panic!("json");
    };
    assert_eq!(failed["state"], "failed", "{failed}");
    assert!(failed["last_error"].is_string(), "{failed}");
}
