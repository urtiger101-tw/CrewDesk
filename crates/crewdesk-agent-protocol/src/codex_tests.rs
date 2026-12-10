//! Codex codec tests.
//!
//! The fixtures under `tests/fixtures/codex/*.schema-derived.jsonl` are DERIVED from the
//! codex-cli 0.171.0 app-server JSON schema (`codex app-server generate-json-schema`), not
//! recorded from a live run. Round 2 of the plan replaces them with recordings.
use super::*;
use serde_json::{Value, json};
use std::path::PathBuf;

const HANDSHAKE: &str = include_str!("../tests/fixtures/codex/handshake.schema-derived.jsonl");
const TURN: &str = include_str!("../tests/fixtures/codex/turn.schema-derived.jsonl");
const APPROVALS: &str = include_str!("../tests/fixtures/codex/approvals.schema-derived.jsonl");
const CHILD: &str = include_str!("../tests/fixtures/codex/child-thread.schema-derived.jsonl");
const SERVER_REQUESTS: &str =
    include_str!("../tests/fixtures/codex/server-requests.schema-derived.jsonl");
const FAILURES: &str = include_str!("../tests/fixtures/codex/failures.schema-derived.jsonl");

const THREAD: &str = "thr_01parent";
const TURN_ID: &str = "turn_01";

fn lines(fixture: &str) -> Vec<&str> {
    fixture.lines().filter(|l| !l.trim().is_empty()).collect()
}

fn parse(line: &str) -> Value {
    serde_json::from_str(line).expect("codec wrote valid JSON")
}

fn opts(approval: ApprovalMode, model: Option<&str>) -> LaunchOptions {
    LaunchOptions {
        cwd: PathBuf::from("F:/work/demo"),
        model: model.map(str::to_owned),
        resume: None,
        approval,
    }
}

/// Decode every line, collecting events and replies.
fn feed(codec: &mut CodexCodec, input: &[&str]) -> (Vec<Event>, Vec<String>) {
    let mut events = Vec::new();
    let mut replies = Vec::new();
    for line in input {
        let d = codec.decode(line);
        events.extend(d.events);
        replies.extend(d.replies);
    }
    (events, replies)
}

/// A codec past the handshake (thread `THREAD` known).
fn ready_codec() -> CodexCodec {
    let mut c = CodexCodec::new();
    c.start(&opts(ApprovalMode::Ask, None));
    feed(&mut c, &lines(HANDSHAKE));
    assert!(c.ready());
    c
}

/// A codec with a running turn whose id (`TURN_ID`) is known from the turn/start response.
fn turn_codec() -> CodexCodec {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let (events, _) = feed(&mut c, &lines(TURN)[..2]);
    assert_eq!(
        events,
        vec![Event::TurnStarted {
            turn_id: Some(TURN_ID.into())
        }]
    );
    c
}

fn permission(event: &Event) -> &PermissionRequest {
    match event {
        Event::PermissionRequest(p) => p,
        other => panic!("expected a permission request, got {other:?}"),
    }
}

fn option_ids(p: &PermissionRequest) -> Vec<&str> {
    p.options.iter().map(|o| o.id.as_str()).collect()
}

fn input_request(id: Value, questions: Value) -> String {
    json!({"id": id, "method": "item/tool/requestUserInput", "params": {
        "threadId": THREAD, "turnId": TURN_ID, "itemId": "ask", "isBlocking": true, "questions": questions
    }}).to_string()
}

#[test]
fn question_answers_validate_before_consumption_and_round_trip_by_native_id() {
    let mut c = turn_codec();
    let d = c.decode(&input_request(json!("rpc-7"), json!([
        {"id":"color","header":"Color","question":"Which color?","options":[{"label":"Blue","description":"Cool"}]},
        {"id":"note","header":"","question":"Other notes?","isOther":true,"isSecret":true,
         "options":[{"label":"None","description":"Skip notes"}]}
    ])));
    let p = permission(&d.events[0]);
    assert_eq!((&*p.tool, &*p.summary), ("requestUserInput", "2 questions"));
    assert_eq!(p.options.len(), 1);
    assert_eq!(p.options[0].kind, PermissionKind::RejectOnce);
    assert_eq!(p.questions[0].options[0].description, "Cool");
    assert!(!p.questions[0].multi_select && !p.questions[0].allow_other && !p.questions[0].secret);
    assert!(p.questions[1].allow_other && p.questions[1].secret);
    let id = &p.request_id;
    for (values, diagnostic) in [
        (
            json!({"x":["bad"],"y":["bad"]}),
            "missing ids: [color, note]; unknown ids: [x, y]",
        ),
        (json!({"color":["Blue"]}), "missing ids: [note]"),
        (
            json!({"color":["Blue","Blue"],"note":["ok"]}),
            "number of answers",
        ),
        (json!({"color":["Red"],"note":["ok"]}), "offered label"),
        (json!({"color":["Blue"],"note":[]}), "number of answers"),
        (json!({"color":["Blue"],"note":["  "]}), "empty answer"),
        (json!({"color":["Blue"],"note":["é".repeat(8192)]}), "bytes"),
    ] {
        let decision = Decision::Answer {
            answers: serde_json::from_value(values).unwrap(),
        };
        let err = c.respond_permission(id, &decision).unwrap_err();
        assert!(
            matches!(&err, CodecError::InvalidAnswer(message) if message.contains(diagnostic)),
            "{err}"
        );
    }
    let values = json!({"color":["Blue"], "note":["custom = text"]});
    let decision = Decision::Answer {
        answers: serde_json::from_value(values).unwrap(),
    };
    let replies = c.respond_permission(id, &decision).unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        parse(&replies[0]),
        json!({"id":"rpc-7","result":{"answers":{
            "color":{"answers":["Blue"]}, "note":{"answers":["custom = text"]}
        }}})
    );
    assert!(matches!(
        c.respond_permission(id, &decision),
        Err(CodecError::UnknownRequest(_))
    ));
}

#[test]
fn question_deny_and_cancel_echo_the_rpc_id_and_cancel_interrupts_its_turn() {
    for (decision, count) in [(Decision::Deny { message: None }, 1), (Decision::Cancel, 2)] {
        let mut c = turn_codec();
        let d = c.decode(&input_request(
            json!(47),
            json!([{"id":"why","question":"Why?","header":"","options":null}]),
        ));
        let p = permission(&d.events[0]);
        assert_eq!(p.summary, "Why?");
        let replies = c.respond_permission(&p.request_id, &decision).unwrap();
        assert_eq!(replies.len(), count);
        let error = parse(&replies[0]);
        assert_eq!(error["id"], 47);
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("declined")
        );
        assert!(error.get("result").is_none());
        if count == 2 {
            let interrupt = parse(&replies[1]);
            assert_eq!(interrupt["method"], "turn/interrupt");
            assert_eq!(
                interrupt["params"],
                json!({"threadId":THREAD,"turnId":TURN_ID})
            );
        }
    }
}

#[test]
fn duplicate_and_oversized_question_sets_get_one_error_reply() {
    let q = json!({"id":"same","header":"","question":"Name?"});
    let mut c = turn_codec();
    let too_many: Vec<_> = (0..17)
        .map(|n| json!({"id":n.to_string(),"header":"","question":"Name?"}))
        .collect();
    for questions in [json!([]), json!([q, q]), json!(too_many)] {
        let decoded = c.decode(&input_request(json!(98), questions));
        assert!(matches!(
            decoded.events.as_slice(),
            [Event::Error { fatal: false, .. }]
        ));
        assert_eq!(parse(&decoded.replies[0])["error"]["code"], -32602);
    }
}

#[test]
fn capabilities_and_launch_args() {
    let c = CodexCodec::new();
    assert_eq!(c.provider(), Provider::Codex);
    assert_eq!(c.launch_args(&LaunchOptions::default()), vec!["app-server"]);
    let caps = c.capabilities();
    assert!(caps.streaming_text && caps.permission_requests && caps.steer_mid_turn);
    assert!(caps.interrupt && caps.resume && caps.enforces_read_only);
    assert_eq!(
        caps.notes,
        vec!["codex app-server is experimental in 0.171"]
    );
}

#[test]
fn full_handshake_writes_exact_lines() {
    let mut c = CodexCodec::new();
    let first = c.start(&opts(ApprovalMode::Ask, Some("gpt-6.1-sol")));
    assert_eq!(first.len(), 1);
    assert!(!first[0].contains("jsonrpc"));
    assert_eq!(
        parse(&first[0]),
        json!({
            "id": 1,
            "method": "initialize",
            "params": {"clientInfo": {"name": "crewdesk", "version": env!("CARGO_PKG_VERSION")}},
        })
    );
    assert!(!c.ready());
    assert_eq!(c.prompt("x"), Err(CodecError::NotReady));

    let input = lines(HANDSHAKE);
    let d = c.decode(input[0]);
    assert!(d.events.is_empty());
    assert_eq!(d.replies.len(), 2);
    assert_eq!(parse(&d.replies[0]), json!({"method": "initialized"}));
    assert_eq!(
        parse(&d.replies[1]),
        json!({
            "id": 2,
            "method": "thread/start",
            "params": {"cwd": "F:/work/demo", "model": "gpt-6.1-sol"},
        })
    );
    assert!(!c.ready());

    // thread/started before the response: the thread is not known as ours yet.
    assert_eq!(
        c.decode(input[1]).events,
        vec![Event::Unknown {
            raw_type: "thread/started".into()
        }]
    );
    let d = c.decode(input[2]);
    assert_eq!(
        d.events,
        vec![Event::SessionStarted {
            session_id: THREAD.into(),
            model: Some("gpt-6.1-sol".into()),
        }]
    );
    assert!(d.replies.is_empty());
    assert!(c.ready());
    assert!(!c.turn_running());
    // Startup meters carry nothing for the caller.
    assert!(c.decode(input[3]).events.is_empty());
    // Our own thread/started after the response adds nothing.
    assert!(c.decode(input[1]).events.is_empty());
}

#[test]
fn read_only_thread_start_params() {
    let mut c = CodexCodec::new();
    c.start(&opts(ApprovalMode::ReadOnly, None));
    let d = c.decode(lines(HANDSHAKE)[0]);
    assert_eq!(
        parse(&d.replies[1])["params"],
        json!({"cwd": "F:/work/demo", "sandbox": "read-only", "approvalPolicy": "untrusted"})
    );
}

#[test]
fn resume_uses_thread_resume() {
    let mut c = CodexCodec::new();
    let mut o = opts(ApprovalMode::ReadOnly, Some("m1"));
    o.resume = Some("thr_old".into());
    c.start(&o);
    // Inbound frames may carry `jsonrpc`.
    let d = c.decode(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
    let open = parse(&d.replies[1]);
    assert_eq!(open["method"], "thread/resume");
    assert_eq!(
        open["params"],
        json!({
            "threadId": "thr_old",
            "excludeTurns": true,
            "cwd": "F:/work/demo",
            "model": "m1",
            "sandbox": "read-only",
            "approvalPolicy": "untrusted",
        })
    );
    let d = c.decode(
        r#"{"jsonrpc":"2.0","id":2,"result":{"model":"m1","thread":{"id":"thr_old","model":null}}}"#,
    );
    assert_eq!(
        d.events,
        vec![Event::SessionStarted {
            session_id: "thr_old".into(),
            model: Some("m1".into())
        }]
    );
    assert!(c.ready());
}

#[test]
fn handshake_error_responses_are_fatal() {
    let mut c = CodexCodec::new();
    c.start(&opts(ApprovalMode::Ask, None));
    let d = c.decode(r#"{"id":1,"error":{"code":-32600,"message":"bad client"}}"#);
    assert!(d.replies.is_empty());
    assert!(matches!(
        &d.events[..],
        [Event::Error { fatal: true, message }] if message.contains("initialize") && message.contains("bad client")
    ));
    assert!(!c.ready());

    let mut c = CodexCodec::new();
    c.start(&opts(ApprovalMode::Ask, None));
    c.decode(lines(HANDSHAKE)[0]);
    let d = c.decode(r#"{"id":2,"error":{"code":-32603,"message":"no auth"}}"#);
    assert!(matches!(&d.events[..], [Event::Error { fatal: true, .. }]));
    assert!(!c.ready());
}

#[test]
fn not_ready_and_busy_errors() {
    let mut c = CodexCodec::new();
    assert_eq!(c.prompt("x"), Err(CodecError::NotReady));
    assert_eq!(c.steer("x"), Err(CodecError::NotReady));
    assert_eq!(c.interrupt(), Ok(Vec::new()));

    let mut c = ready_codec();
    assert_eq!(c.interrupt(), Ok(Vec::new()));
    // No running turn: NotReady (Unsupported is only for protocols without steering).
    assert_eq!(c.steer("x"), Err(CodecError::NotReady));
    let line = c.prompt("run tests").unwrap();
    assert_eq!(
        parse(&line[0]),
        json!({
            "id": 3,
            "method": "turn/start",
            "params": {"threadId": THREAD, "input": [{"type": "text", "text": "run tests"}]},
        })
    );
    assert!(c.turn_running());
    assert_eq!(c.prompt("again"), Err(CodecError::Busy));
    // Turn id not known yet.
    assert_eq!(c.steer("more"), Err(CodecError::Busy));
    assert_eq!(c.interrupt(), Err(CodecError::Busy));
}

#[test]
fn steer_and_interrupt_after_turn_id_known() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    // Turn id from the turn/start response alone (no turn/started yet).
    assert!(c.decode(lines(TURN)[0]).events.is_empty());
    let steer = c.steer("also lint").unwrap();
    assert_eq!(
        parse(&steer[0]),
        json!({
            "id": 4,
            "method": "turn/steer",
            "params": {
                "threadId": THREAD,
                "expectedTurnId": TURN_ID,
                "input": [{"type": "text", "text": "also lint"}],
            },
        })
    );
    assert!(
        c.decode(r#"{"id":4,"result":{"turnId":"turn_01"}}"#)
            .events
            .is_empty()
    );
    let interrupt = c.interrupt().unwrap();
    assert_eq!(
        parse(&interrupt[0]),
        json!({"id": 5, "method": "turn/interrupt", "params": {"threadId": THREAD, "turnId": TURN_ID}})
    );
    assert!(c.decode(r#"{"id":5,"result":{}}"#).events.is_empty());
    let d = c.decode(&format!(
        r#"{{"method":"turn/completed","params":{{"threadId":"{THREAD}","turn":{{"id":"{TURN_ID}","items":[],"status":"interrupted"}}}}}}"#
    ));
    assert_eq!(
        d.events,
        vec![Event::TurnCompleted {
            turn_id: Some(TURN_ID.into()),
            outcome: TurnOutcome::Interrupted,
            usage: None,
        }]
    );
    assert!(!c.turn_running());
}

#[test]
fn steer_error_response_is_not_fatal() {
    let mut c = turn_codec();
    c.steer("x").unwrap();
    let d = c.decode(r#"{"id":4,"error":{"code":-32600,"message":"turn mismatch"}}"#);
    assert!(matches!(&d.events[..], [Event::Error { fatal: false, .. }]));
    assert!(c.turn_running());
}

#[test]
fn prompt_deltas_items_usage_and_completion() {
    let mut c = ready_codec();
    c.prompt("run tests").unwrap();
    let (events, replies) = feed(&mut c, &lines(TURN));
    assert!(replies.is_empty());
    let cmd_input = parse(lines(TURN)[6])["params"]["item"].clone();
    assert_eq!(
        events,
        vec![
            Event::TurnStarted {
                turn_id: Some(TURN_ID.into())
            },
            Event::Reasoning {
                item_id: Some("item_r1".into()),
                text: "Checking tests".into(),
                delta: true
            },
            Event::Reasoning {
                item_id: Some("item_r1".into()),
                text: "raw thought".into(),
                delta: true
            },
            Event::Reasoning {
                item_id: Some("item_r1".into()),
                text: "Checking tests".into(),
                delta: false
            },
            Event::ToolCall {
                call_id: "item_cmd1".into(),
                name: "commandExecution".into(),
                summary: "cargo test".into(),
                input: cmd_input,
            },
            Event::ToolResult {
                call_id: "item_cmd1".into(),
                status: ToolStatus::Completed,
                output: Some("test result: ok".into()),
            },
            Event::AssistantText {
                item_id: Some("item_m1".into()),
                text: "All ".into(),
                delta: true
            },
            Event::AssistantText {
                item_id: Some("item_m1".into()),
                text: "tests pass.".into(),
                delta: true
            },
            Event::AssistantText {
                item_id: Some("item_m1".into()),
                text: "All tests pass.".into(),
                delta: false
            },
            Event::TurnCompleted {
                turn_id: Some(TURN_ID.into()),
                outcome: TurnOutcome::Completed,
                // No earlier total: the first turn reports `total` as-is (not `last`).
                usage: Some(Usage {
                    input_tokens: Some(5000),
                    output_tokens: Some(300),
                    cost_usd: None,
                }),
            },
        ]
    );
    assert!(!c.turn_running());
    // A second prompt is accepted once the turn ended, with a fresh id.
    assert_eq!(parse(&c.prompt("next").unwrap()[0])["id"], 4);
}

#[test]
fn command_and_file_approvals() {
    let mut c = turn_codec();
    let input = lines(APPROVALS);
    let (events, replies) = feed(&mut c, &input[..5]);
    assert!(
        replies.is_empty(),
        "approvals are never answered by the codec"
    );
    assert!(matches!(&events[0], Event::ToolCall { call_id, .. } if call_id == "item_cmd2"));

    let cmd = permission(&events[1]);
    assert_eq!(cmd.tool, "commandExecution");
    // `command` is null in the request: the cached item supplies it.
    assert_eq!(cmd.summary, "rm -rf target");
    assert_eq!(
        option_ids(cmd),
        vec!["accept", "acceptForSession", "decline", "cancel"]
    );
    assert_eq!(cmd.input, parse(input[1])["params"]);

    assert!(matches!(&events[2], Event::ToolCall { call_id, .. } if call_id == "item_fc1"));
    let file = permission(&events[3]);
    assert_eq!(file.tool, "fileChange");
    assert_eq!(file.summary, "src/lib.rs, src/new.rs (edit two files)");
    assert_eq!(
        option_ids(file),
        vec!["accept", "acceptForSession", "decline", "cancel"]
    );

    let perms = permission(&events[4]);
    assert_eq!(perms.tool, "permissions");
    assert_eq!(
        perms.summary,
        "write F:/work/demo/target; network access (fetch crates)"
    );
    assert_eq!(
        option_ids(perms),
        vec!["accept", "acceptForSession", "decline"]
    );
    for p in [cmd, file, perms] {
        assert!(
            p.options
                .iter()
                .any(|o| o.kind == PermissionKind::AllowOnce)
        );
        assert!(
            p.options
                .iter()
                .any(|o| o.kind == PermissionKind::RejectOnce)
        );
    }
    let keys: Vec<String> = [cmd, file, perms]
        .iter()
        .map(|p| p.request_id.clone())
        .collect();
    assert_eq!(keys.len(), 3);
    assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);

    // serverRequest/resolved withdraws the permissions request (inbound id 11).
    assert_eq!(
        c.decode(input[5]).events,
        vec![Event::PermissionResolved {
            request_id: keys[2].clone()
        }]
    );
    assert_eq!(
        c.respond_permission(&keys[2], &Decision::Cancel),
        Err(CodecError::UnknownRequest(keys[2].clone()))
    );

    // Integer id echoed as an integer, string id as a string.
    let reply = c
        .respond_permission(
            &keys[0],
            &Decision::Select {
                option_id: "accept".into(),
            },
        )
        .unwrap();
    assert_eq!(
        reply.iter().map(|l| parse(l)).collect::<Vec<_>>(),
        vec![json!({"id": 10, "result": {"decision": "accept"}})]
    );
    let reply = c
        .respond_permission(&keys[1], &Decision::Deny { message: None })
        .unwrap();
    assert_eq!(
        parse(&reply[0]),
        json!({"id": "req-7", "result": {"decision": "decline"}})
    );
    assert_eq!(
        c.respond_permission(&keys[1], &Decision::Cancel),
        Err(CodecError::UnknownRequest(keys[1].clone()))
    );

    // The declined command item ends as Declined.
    assert_eq!(
        c.decode(input[6]).events,
        vec![Event::ToolResult {
            call_id: "item_cmd2".into(),
            status: ToolStatus::Declined,
            output: None,
        }]
    );
}

/// Fresh codec with only the request on line `index` of the approvals fixture pending.
fn single_request(index: usize) -> (CodexCodec, PermissionRequest) {
    let mut c = turn_codec();
    let input = lines(APPROVALS);
    // Cache the items so summaries resolve.
    feed(&mut c, &[input[0], input[2]]);
    let events = c.decode(input[index]).events;
    let p = permission(&events[0]).clone();
    (c, p)
}

#[test]
fn every_decision_for_command_and_file_requests() {
    let cases: Vec<(Decision, &str)> = vec![
        (
            Decision::Select {
                option_id: "accept".into(),
            },
            "accept",
        ),
        (
            Decision::Select {
                option_id: "acceptForSession".into(),
            },
            "acceptForSession",
        ),
        (
            Decision::Select {
                option_id: "decline".into(),
            },
            "decline",
        ),
        (
            Decision::Select {
                option_id: "cancel".into(),
            },
            "cancel",
        ),
        (
            Decision::Deny {
                message: Some("no".into()),
            },
            "decline",
        ),
        (Decision::Cancel, "cancel"),
    ];
    for (index, id) in [(1usize, json!(10)), (3, json!("req-7"))] {
        for (decision, wire) in &cases {
            let (mut c, p) = single_request(index);
            let reply = c.respond_permission(&p.request_id, decision).unwrap();
            assert_eq!(reply.len(), 1, "{decision:?}");
            assert_eq!(
                parse(&reply[0]),
                json!({"id": id, "result": {"decision": wire}}),
                "{decision:?}"
            );
            assert!(c.turn_running());
        }
        // An option the request did not offer leaves it pending.
        let (mut c, p) = single_request(index);
        let bad = Decision::Select {
            option_id: "allow_everything".into(),
        };
        assert_eq!(
            c.respond_permission(&p.request_id, &bad),
            Err(CodecError::UnknownRequest("allow_everything".into()))
        );
        assert!(
            c.respond_permission(&p.request_id, &Decision::Cancel)
                .is_ok()
        );
    }
}

#[test]
fn every_decision_for_permissions_request() {
    let requested = parse(lines(APPROVALS)[4])["params"]["permissions"].clone();
    let select = |id: &str| Decision::Select {
        option_id: id.into(),
    };
    let cases = vec![
        (
            select("accept"),
            json!({"permissions": requested, "scope": "turn"}),
        ),
        (
            select("acceptForSession"),
            json!({"permissions": requested, "scope": "session"}),
        ),
        (select("decline"), json!({"permissions": {}})),
        (Decision::Deny { message: None }, json!({"permissions": {}})),
    ];
    for (decision, result) in cases {
        let (mut c, p) = single_request(4);
        let reply = c.respond_permission(&p.request_id, &decision).unwrap();
        assert_eq!(reply.len(), 1);
        assert_eq!(parse(&reply[0]), json!({"id": 11, "result": result}));
    }
    // The schema has no cancel decision: grant nothing and interrupt the turn.
    let (mut c, p) = single_request(4);
    let reply = c
        .respond_permission(&p.request_id, &Decision::Cancel)
        .unwrap();
    assert_eq!(
        reply.iter().map(|l| parse(l)).collect::<Vec<_>>(),
        vec![
            json!({"id": 11, "result": {"permissions": {}}}),
            json!({"id": 4, "method": "turn/interrupt", "params": {"threadId": THREAD, "turnId": TURN_ID}}),
        ]
    );
    let (mut c, p) = single_request(4);
    assert_eq!(
        c.respond_permission(&p.request_id, &select("cancel")),
        Err(CodecError::UnknownRequest("cancel".into()))
    );
}

#[test]
fn pending_requests_resolve_before_turn_completed() {
    let mut c = turn_codec();
    let input = lines(APPROVALS);
    let (events, _) = feed(&mut c, &input[..4]);
    let keys: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            Event::PermissionRequest(p) => Some(p.request_id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(keys.len(), 2);
    let completed = lines(TURN)[13];
    let events = c.decode(completed).events;
    assert_eq!(
        events,
        vec![
            Event::PermissionResolved {
                request_id: keys[0].clone()
            },
            Event::PermissionResolved {
                request_id: keys[1].clone()
            },
            Event::TurnCompleted {
                turn_id: Some(TURN_ID.into()),
                outcome: TurnOutcome::Completed,
                usage: None,
            },
        ]
    );
    for key in &keys {
        assert_eq!(
            c.respond_permission(key, &Decision::Cancel),
            Err(CodecError::UnknownRequest(key.clone()))
        );
    }
}

#[test]
fn child_thread_events_never_touch_our_turn() {
    let mut c = turn_codec();
    let (events, replies) = feed(&mut c, &lines(CHILD));
    assert!(replies.is_empty());
    assert_eq!(
        events,
        [
            "thread/started",
            "turn/started",
            "item/agentMessage/delta",
            "turn/completed"
        ]
        .iter()
        .map(|m| Event::Unknown {
            raw_type: (*m).into()
        })
        .collect::<Vec<_>>()
    );
    assert!(c.turn_running());
    assert_eq!(c.prompt("x"), Err(CodecError::Busy));
    // Child usage is not attached to our turn.
    let events = c.decode(lines(TURN)[13]).events;
    assert!(matches!(
        &events[..],
        [Event::TurnCompleted {
            usage: None,
            outcome: TurnOutcome::Completed,
            ..
        }]
    ));
}

#[test]
fn unsupported_server_requests_get_method_not_found() {
    let mut c = turn_codec();
    let input = lines(SERVER_REQUESTS);
    for (line, id, method) in [
        (input[0], json!(20), "item/tool/call"),
        (input[1], json!("legacy-1"), "execCommandApproval"),
        (input[2], json!(21), "account/chatgptAuthTokens/refresh"),
    ] {
        let d = c.decode(line);
        assert_eq!(
            d.events,
            vec![Event::Unknown {
                raw_type: method.into()
            }]
        );
        assert_eq!(d.replies.len(), 1);
        let reply = parse(&d.replies[0]);
        assert_eq!(reply["id"], id);
        assert_eq!(reply["error"]["code"], -32601);
        assert!(reply.get("result").is_none());
        assert!(reply.get("jsonrpc").is_none());
    }
    assert!(
        c.decode(r#"{"id":"x9","method":"applyPatchApproval","params":{}}"#)
            .replies[0]
            .contains("-32601")
    );
}

#[test]
fn elicitation_is_declined_immediately() {
    let mut c = turn_codec();
    let d = c.decode(lines(SERVER_REQUESTS)[3]);
    assert_eq!(
        d.events,
        vec![Event::Unknown {
            raw_type: "mcpServer/elicitation/request".into()
        }]
    );
    assert_eq!(
        d.replies.iter().map(|l| parse(l)).collect::<Vec<_>>(),
        vec![json!({"id": 22, "result": {"action": "decline"}})]
    );
    assert!(c.turn_running());
}

#[test]
fn turn_start_error_response_fails_the_turn() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let input = lines(FAILURES);
    let d = c.decode(input[0]);
    assert!(matches!(
        &d.events[..],
        [Event::TurnCompleted { turn_id: None, outcome: TurnOutcome::Failed { message }, usage: None }]
            if message.contains("turn/start") && message.contains("thread is busy")
    ));
    assert!(!c.turn_running());
    assert!(c.prompt("retry").is_ok());
}

#[test]
fn error_notification_and_failed_turn() {
    let mut c = turn_codec();
    let input = lines(FAILURES);
    let d = c.decode(input[1]);
    assert!(matches!(
        &d.events[..],
        [Event::Error { fatal: false, message }] if message.contains("stream disconnected") && message.contains("retry")
    ));
    assert!(
        c.turn_running(),
        "an error notification does not end the turn"
    );
    assert_eq!(
        c.decode(input[2]).events,
        vec![Event::TurnCompleted {
            turn_id: Some(TURN_ID.into()),
            outcome: TurnOutcome::Failed {
                message: "usage limit reached".into()
            },
            usage: None,
        }]
    );
}

#[test]
fn stray_stdout_preserves_pending_thread_start() {
    let mut c = CodexCodec::new();
    c.start(&opts(ApprovalMode::Ask, None));
    let handshake = lines(HANDSHAKE);
    assert_eq!(c.decode(handshake[0]).replies.len(), 2);
    for stray in [
        "agent banner",
        "{",
        r#"{"id":2}"#,
        r#"{"id":2,"error":null}"#,
        r#"{"id":2,"method":7,"result":{}}"#,
        r#"{"id":2,"result":{},"error":{}}"#,
    ] {
        let d = c.decode(stray);
        assert!(
            matches!(&d.events[..], [Event::Error { fatal: false, .. }]),
            "{stray}: {d:?}"
        );
        assert!(d.replies.is_empty());
    }
    assert!(matches!(&c.decode(handshake[2]).events[..],
        [Event::SessionStarted { session_id, .. }] if session_id == THREAD));
    assert!(c.ready());
}

#[test]
fn phaseless_repeated_text_streams_by_item_id() {
    let mut c = turn_codec();
    for id in ["msg-a", "msg-b"] {
        let params = json!({"threadId": THREAD, "turnId": TURN_ID, "itemId": id, "delta": "same"});
        let delta =
            c.decode(&json!({"method": "item/agentMessage/delta", "params": params}).to_string());
        let item = json!({"type": "agentMessage", "id": id, "text": "same"});
        let full = c.decode(
            &json!({"method": "item/completed", "params": {
                "threadId": THREAD, "turnId": TURN_ID, "item": item
            }})
            .to_string(),
        );
        for (decoded, is_delta) in [(delta, true), (full, false)] {
            assert_eq!(
                decoded,
                Decoded::event(Event::AssistantText {
                    item_id: Some(id.into()),
                    text: "same".into(),
                    delta: is_delta,
                })
            );
        }
    }
    assert!(c.turn_running());
}

#[test]
fn malformed_lines_are_non_fatal_errors() {
    let mut c = turn_codec();
    for line in [
        "not json",
        "{\"id\":",
        "[1,2,3]",
        "42",
        "{}",
        r#"{"id":null,"result":{}}"#,
        r#"{"method":"turn/completed","params":{"threadId":"thr_01parent"}}"#,
        r#"{"method":"item/agentMessage/delta","params":{"threadId":"thr_01parent","delta":7}}"#,
        r#"{"method":"item/started","params":{"threadId":"thr_01parent","item":"x"}}"#,
        r#"{"method":"item/started","params":{"threadId":"thr_01parent","item":{"type":"commandExecution"}}}"#,
    ] {
        let d = c.decode(line);
        assert!(
            matches!(&d.events[..], [Event::Error { fatal: false, .. }]),
            "{line}: {:?}",
            d.events
        );
        assert!(d.replies.is_empty());
    }
    // Unexpected but well-formed shapes never panic.
    for line in [
        r#"{"id":999,"result":{}}"#,
        r#"{"method":"turn/started","params":null}"#,
        r#"{"method":"serverRequest/resolved","params":{"threadId":"t","requestId":5}}"#,
        r#"{"method":"item/completed","params":{"threadId":"thr_01parent","item":{"type":"plan","id":"p","text":"x"}}}"#,
        "{\"method\":\"\u{1F600}\"}",
    ] {
        let _ = c.decode(line);
    }
    assert_eq!(
        c.decode(r#"{"id":999,"result":{}}"#).events,
        vec![Event::Unknown {
            raw_type: "response".into()
        }]
    );
    assert!(c.turn_running());
}

#[test]
fn on_eof_ends_turn_and_resolves_pending() {
    let mut c = turn_codec();
    let events = c.decode(lines(APPROVALS)[1]).events;
    let key = permission(&events[0]).request_id.clone();
    let events = c.on_eof();
    assert!(matches!(&events[0], Event::Error { fatal: true, .. }));
    assert_eq!(
        events[1],
        Event::PermissionResolved {
            request_id: key.clone()
        }
    );
    assert!(matches!(
        &events[2],
        Event::TurnCompleted { turn_id: Some(t), outcome: TurnOutcome::Failed { .. }, .. } if t == TURN_ID
    ));
    assert_eq!(events.len(), 3);
    assert!(!c.turn_running());
    assert!(!c.ready());
    assert_eq!(
        c.respond_permission(&key, &Decision::Cancel),
        Err(CodecError::UnknownRequest(key))
    );

    let mut idle = ready_codec();
    let events = idle.on_eof();
    assert!(matches!(&events[..], [Event::Error { fatal: true, .. }]));
}

fn token_usage(turn: &str, input: u64, output: u64) -> String {
    json!({
        "method": "thread/tokenUsage/updated",
        "params": {"threadId": THREAD, "turnId": turn, "tokenUsage": {
            "last": {"cachedInputTokens": 0, "inputTokens": 1, "outputTokens": 1,
                     "reasoningOutputTokens": 0, "totalTokens": 2},
            "total": {"cachedInputTokens": 0, "inputTokens": input, "outputTokens": output,
                      "reasoningOutputTokens": 0, "totalTokens": input + output},
        }},
    })
    .to_string()
}

fn completed(turn: &str) -> String {
    json!({"method": "turn/completed", "params": {"threadId": THREAD,
        "turn": {"id": turn, "items": [], "status": "completed"}}})
    .to_string()
}

#[test]
fn available_decisions_build_options_and_echo_the_amendment_object() {
    let mut c = turn_codec();
    let amendment = json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["pwsh"]}});
    let request = json!({"id": 9, "method": "item/commandExecution/requestApproval", "params": {
        "threadId": THREAD, "turnId": TURN_ID, "itemId": "item_9", "command": "ls",
        "availableDecisions": ["accept", amendment, "cancel"]}});
    let (events, _) = feed(&mut c, &[&request.to_string()]);
    let p = permission(&events[0]).clone();
    let options: Vec<(&str, PermissionKind)> =
        p.options.iter().map(|o| (o.id.as_str(), o.kind)).collect();
    assert_eq!(
        options,
        vec![
            ("accept", PermissionKind::AllowOnce),
            ("acceptWithExecpolicyAmendment", PermissionKind::AllowAlways),
            ("cancel", PermissionKind::RejectOnce),
        ]
    );
    let replies = c
        .respond_permission(
            &p.request_id,
            &Decision::Select {
                option_id: "acceptWithExecpolicyAmendment".into(),
            },
        )
        .unwrap();
    assert_eq!(parse(&replies[0])["result"]["decision"], amendment);
}

#[test]
fn deny_sends_decline_even_when_only_cancel_is_offered() {
    let mut c = turn_codec();
    let request = json!({"id": 10, "method": "item/fileChange/requestApproval", "params": {
        "threadId": THREAD, "turnId": TURN_ID, "itemId": "item_10",
        "availableDecisions": ["accept", "cancel"]}});
    let (events, _) = feed(&mut c, &[&request.to_string()]);
    let key = permission(&events[0]).request_id.clone();
    let replies = c
        .respond_permission(&key, &Decision::Deny { message: None })
        .unwrap();
    assert_eq!(parse(&replies[0])["result"]["decision"], "decline");
}

#[test]
fn warnings_become_notices_and_thread_name_becomes_session_info() {
    let mut c = turn_codec();
    let input = [
        r#"{"method":"configWarning","params":{"summary":"ignoring a setting"}}"#.to_owned(),
        r#"{"method":"deprecationNotice","params":{"message":"old flag"}}"#.to_owned(),
        r#"{"method":"warning","params":{"message":"careful"}}"#.to_owned(),
        format!(
            r#"{{"method":"thread/name/updated","params":{{"threadId":"{THREAD}","threadName":"Probe"}}}}"#
        ),
        r#"{"method":"account/updated","params":{"planType":"pro"}}"#.to_owned(),
        format!(
            r#"{{"method":"item/completed","params":{{"threadId":"{THREAD}","turnId":"{TURN_ID}","item":{{"id":"u1","type":"userMessage"}}}}}}"#
        ),
    ];
    let refs: Vec<&str> = input.iter().map(String::as_str).collect();
    let (events, _) = feed(&mut c, &refs);
    assert_eq!(
        events,
        vec![
            Event::Notice {
                message: "ignoring a setting".into()
            },
            Event::Notice {
                message: "old flag".into()
            },
            Event::Notice {
                message: "careful".into()
            },
            Event::SessionInfo {
                title: Some("Probe".into())
            },
        ]
    );
}

#[test]
fn usage_is_whole_turn_total_difference() {
    let mut c = turn_codec();
    // Two model calls in one turn: only the cumulative total counts.
    c.decode(&token_usage(TURN_ID, 1000, 50));
    c.decode(&token_usage(TURN_ID, 2500, 120));
    let events = c.decode(&completed(TURN_ID)).events;
    let expect = |input, output| Event::TurnCompleted {
        turn_id: Some(TURN_ID.into()),
        outcome: TurnOutcome::Completed,
        usage: Some(Usage {
            input_tokens: Some(input),
            output_tokens: Some(output),
            cost_usd: None,
        }),
    };
    assert_eq!(events, vec![expect(2500, 120)]);

    // Second turn: total at its end minus total at its start.
    c.prompt("again").unwrap();
    c.decode(r#"{"id":4,"result":{"turn":{"id":"turn_02","items":[],"status":"inProgress"}}}"#);
    c.decode(&token_usage("turn_02", 4000, 200));
    let events = c.decode(&completed("turn_02")).events;
    assert!(
        matches!(
            &events[..],
            [Event::TurnCompleted {
                usage: Some(Usage {
                    input_tokens: Some(1500),
                    output_tokens: Some(80),
                    ..
                }),
                ..
            }]
        ),
        "{events:?}"
    );

    // A turn with no usage report has no usage.
    c.prompt("third").unwrap();
    let events = c.decode(&completed("turn_03")).events;
    assert!(matches!(
        &events[..],
        [Event::TurnCompleted { usage: None, .. }]
    ));
}

#[test]
fn child_thread_approvals_survive_our_turn_end() {
    let mut c = turn_codec();
    let input = lines(APPROVALS);
    let ours = permission(&c.decode(input[1]).events[0]).request_id.clone();
    let child = permission(&c.decode(input[7]).events[0]).clone();
    assert_eq!(child.summary, "cargo build");

    let events = c.decode(lines(TURN)[13]).events;
    assert_eq!(
        events,
        vec![
            Event::PermissionResolved { request_id: ours },
            Event::TurnCompleted {
                turn_id: Some(TURN_ID.into()),
                outcome: TurnOutcome::Completed,
                usage: None,
            },
        ]
    );
    // Still pending and answerable, with its id echoed verbatim.
    let reply = c
        .respond_permission(&child.request_id, &Decision::Deny { message: None })
        .unwrap();
    assert_eq!(
        parse(&reply[0]),
        json!({"id": 30, "result": {"decision": "decline"}})
    );

    // EOF resolves every pending request, child ones included.
    let mut c = turn_codec();
    let child = permission(&c.decode(input[7]).events[0]).request_id.clone();
    let events = c.on_eof();
    assert!(events.contains(&Event::PermissionResolved { request_id: child }));
}
