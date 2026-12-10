//! Codec tests. The `*.synthesized.jsonl` fixtures are SYNTHESIZED from the Agent SDK's known
//! behaviour, not recorded from a live `claude`; round 2 replaces them with recordings.
use super::*;
use serde_json::{Value, json};

const FULL_TURN: &str = include_str!("../tests/fixtures/claude/full_turn.synthesized.jsonl");
const SUBAGENT: &str =
    include_str!("../tests/fixtures/claude/subagent_max_turns.synthesized.jsonl");

/// Ask mode, so permission suggestions and ExitPlanMode behave normally; read-only tests build
/// their own options.
fn opts() -> LaunchOptions {
    LaunchOptions {
        approval: ApprovalMode::Ask,
        ..LaunchOptions::default()
    }
}

fn read_only_codec() -> ClaudeCodec {
    let mut c = ClaudeCodec::new();
    c.start(&LaunchOptions::default());
    c.decode(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"crewdesk-1"}}"#,
    );
    c.prompt("go").unwrap();
    c
}

fn v(line: &str) -> Value {
    serde_json::from_str(line).expect("codec wrote valid JSON")
}

fn ready_codec() -> ClaudeCodec {
    let mut c = ClaudeCodec::new();
    let start = c.start(&opts());
    assert_eq!(start.len(), 1);
    let ok = c.decode(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"crewdesk-1"}}"#,
    );
    assert_eq!(ok, Decoded::default());
    assert!(c.ready());
    c
}

/// Feed the fixture's handshake answer (its first line), send a prompt, then feed the rest.
fn run_fixture(c: &mut ClaudeCodec, fixture: &str) -> Vec<Event> {
    let (handshake, rest) = fixture.split_once('\n').unwrap();
    assert_eq!(c.decode(handshake), Decoded::default());
    assert!(c.ready());
    c.prompt("go").unwrap();
    feed(c, rest)
}

/// Feed fixture lines and collect their events.
fn feed(c: &mut ClaudeCodec, lines: &str) -> Vec<Event> {
    lines
        .lines()
        .filter(|l| !l.trim().is_empty())
        .flat_map(|l| c.decode(l).events)
        .collect()
}

fn text_of(events: &[Event]) -> Vec<(Option<String>, String, bool)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::AssistantText {
                item_id,
                text,
                delta,
            } => Some((item_id.clone(), text.clone(), *delta)),
            _ => None,
        })
        .collect()
}

fn permission_line(id: &str, suggestions: bool) -> String {
    let mut req = json!({"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "rm -rf build"}});
    if suggestions {
        req["permission_suggestions"] =
            json!([{"type": "addRules", "rules": [{"toolName": "Bash"}]}]);
    }
    json!({"type": "control_request", "request_id": id, "request": req}).to_string()
}

fn ask_line(input: &Value) -> String {
    json!({"type":"control_request","request_id":72,"request":{
        "subtype":"can_use_tool","tool_name":"AskUserQuestion","input":input
    }})
    .to_string()
}

#[test]
fn question_answers_preserve_input_and_use_question_text_as_provider_keys() {
    let mut c = ready_codec();
    let mut input = json!({"metadata":{"source":"plans"}, "questions":[
        {"question":"Which color?","header":"Color","options":[{"label":"Red","description":"Warm"}],"multiSelect":false},
        {"question":"Which sizes?","header":"Size","options":[],"multiSelect":true}
    ]});
    let d = c.decode(&ask_line(&input));
    let [Event::PermissionRequest(p)] = &d.events[..] else {
        panic!("missing question request");
    };
    assert_eq!(p.questions[0].id, "q1");
    assert_eq!(p.questions[1].id, "q2");
    assert!(p.questions[0].allow_other && p.questions[1].multi_select);
    assert!(matches!(
        c.respond_permission(
            &p.request_id,
            &Decision::Select {
                option_id: "allow_once".into()
            }
        ),
        Err(CodecError::InvalidAnswer(_))
    ));
    let decision = Decision::Answer {
        answers: serde_json::from_value(json!({"q1":["purple"],"q2":["S","M"]})).unwrap(),
    };
    let replies = c.respond_permission(&p.request_id, &decision).unwrap();
    input["answers"] = json!({"Which color?":"purple","Which sizes?":"S, M"});
    assert_eq!(
        v(&replies[0]),
        json!({"type":"control_response","response":{
            "subtype":"success","request_id":72,"response":{"behavior":"allow","updatedInput":input}
        }})
    );
}

#[test]
fn malformed_question_tool_stays_an_ordinary_permission() {
    let mut c = ready_codec();
    for input in [
        json!({"questions":[]}),
        json!({"questions":[{"question":"One?"},{"header":"missing text"}]}),
        json!({"questions":[{"question":"A?"},{"question":"A?"}]}),
    ] {
        let d = c.decode(&ask_line(&input));
        let [Event::PermissionRequest(p)] = &d.events[..] else {
            panic!("missing permission");
        };
        assert!(p.questions.is_empty());
        assert!(matches!(
            c.respond_permission(
                &p.request_id,
                &Decision::Answer {
                    answers: Default::default()
                }
            ),
            Err(CodecError::InvalidAnswer(_))
        ));
        let replies = c
            .respond_permission(
                &p.request_id,
                &Decision::Select {
                    option_id: "allow_once".into(),
                },
            )
            .unwrap();
        assert_eq!(
            v(&replies[0])["response"]["response"]["updatedInput"],
            input
        );
    }
}

fn running_with_permission(suggestions: bool) -> (ClaudeCodec, String) {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let d = c.decode(&permission_line("req-7", suggestions));
    let Event::PermissionRequest(p) = &d.events[1] else {
        panic!("expected permission request, got {:?}", d.events);
    };
    let id = p.request_id.clone();
    (c, id)
}

/// A codec that has sent `initialize` but not yet seen the answer (fixtures start with it).
fn started_codec() -> ClaudeCodec {
    let mut c = ClaudeCodec::new();
    c.start(&opts());
    c
}

#[test]
fn launch_args_default_is_read_only_plan() {
    let args = ClaudeCodec::new().launch_args(&LaunchOptions::default());
    assert_eq!(
        args,
        [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "plan"
        ]
    );
}

#[test]
fn launch_args_model_resume_and_ask_mode() {
    let o = LaunchOptions {
        model: Some("opus".into()),
        resume: Some("sess-9".into()),
        approval: ApprovalMode::Ask,
        ..LaunchOptions::default()
    };
    let args = ClaudeCodec::new().launch_args(&o);
    let tail: Vec<&str> = args[9..].iter().map(String::as_str).collect();
    assert_eq!(tail, ["--model", "opus", "--resume", "sess-9"]);
    assert!(!args.contains(&"--permission-mode".to_owned()));
}

#[test]
fn capabilities_match_protocol() {
    let c = ClaudeCodec::new().capabilities();
    assert!(c.streaming_text && c.permission_requests && c.interrupt && c.resume);
    assert!(c.enforces_read_only);
    assert!(!c.steer_mid_turn);
    assert_eq!(
        c.notes,
        ["control protocol follows the Agent SDK; not a published spec"]
    );
}

#[test]
fn initialize_handshake_exact_json_and_ready() {
    let mut c = ClaudeCodec::new();
    assert!(!c.ready());
    let start = c.start(&opts());
    assert_eq!(
        v(&start[0]),
        json!({"type":"control_request","request_id":"crewdesk-1","request":{"subtype":"initialize"}})
    );
    assert_eq!(c.prompt("x"), Err(CodecError::NotReady));
    c.decode(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"crewdesk-1"}}"#,
    );
    assert!(c.ready());
}

#[test]
fn initialize_error_is_fatal() {
    let mut c = ClaudeCodec::new();
    c.start(&opts());
    let d = c.decode(
        r#"{"type":"control_response","response":{"subtype":"error","request_id":"crewdesk-1","error":"nope"}}"#,
    );
    assert_eq!(
        d.events,
        vec![Event::Error {
            message: "initialize failed: nope".into(),
            fatal: true
        }]
    );
    assert!(!c.ready());
}

#[test]
fn prompt_exact_json_turn_started_and_busy() {
    let mut c = ready_codec();
    let lines = c.prompt("hi there").unwrap();
    assert_eq!(
        v(&lines[0]),
        json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":"hi there"}]},
            "parent_tool_use_id":null,"session_id":""})
    );
    assert!(c.turn_running());
    assert_eq!(c.prompt("again"), Err(CodecError::Busy));
    assert_eq!(
        c.steer("more"),
        Err(CodecError::Unsupported("steer_mid_turn"))
    );
    // TurnStarted is queued and delivered with the next decoded line.
    let d = c.decode(r#"{"type":"system","subtype":"init","session_id":"s1","model":"m"}"#);
    assert_eq!(
        d.events,
        vec![
            Event::TurnStarted { turn_id: None },
            Event::SessionStarted {
                session_id: "s1".into(),
                model: Some("m".into())
            }
        ]
    );
    // Once the session id is known, later prompts carry it.
    c.decode(r#"{"type":"result","subtype":"success","session_id":"s1"}"#);
    let again = c.prompt("next").unwrap();
    assert_eq!(v(&again[0])["session_id"], "s1");
}

#[test]
fn full_turn_from_fixture() {
    let mut c = started_codec();
    let events = run_fixture(&mut c, FULL_TURN);
    assert_eq!(events[0], Event::TurnStarted { turn_id: None });
    assert_eq!(
        events[1],
        Event::SessionStarted {
            session_id: "sess-1".into(),
            model: Some("claude-sonnet-5-5".into())
        }
    );
    assert_eq!(
        events[2],
        Event::Reasoning {
            item_id: Some("msg_1".into()),
            text: "Plan: list files.".into(),
            delta: true
        }
    );
    let texts = text_of(&events);
    let m1 = Some("msg_1".to_owned());
    let m2 = Some("msg_2".to_owned());
    assert_eq!(
        texts,
        vec![
            (m1.clone(), "Hel".into(), true),
            (m1.clone(), "lo".into(), true),
            (m1, "Hello".into(), false),
            (m2.clone(), "Done".into(), true),
            (m2, "Done".into(), false),
        ]
    );
    assert!(events.contains(&Event::ToolCall {
        call_id: "toolu_1".into(),
        name: "Bash".into(),
        summary: "ls -la".into(),
        input: json!({"command": "ls -la"}),
    }));
    assert!(events.contains(&Event::ToolResult {
        call_id: "toolu_1".into(),
        status: ToolStatus::Completed,
        output: Some("a.txt\nb.txt".into()),
    }));
    assert_eq!(
        events.last().unwrap(),
        &Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(120),
                output_tokens: Some(45),
                cost_usd: Some(0.0123)
            }),
        }
    );
    assert!(!c.turn_running());
}

#[test]
fn tool_result_error_is_failed_and_summaries() {
    let mut c = ready_codec();
    let d = c.decode(
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"boom","is_error":true}]}}"#,
    );
    assert_eq!(
        d.events,
        vec![Event::ToolResult {
            call_id: "t".into(),
            status: ToolStatus::Failed,
            output: Some("boom".into())
        }]
    );
    let d = c.decode(
        r#"{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"a","name":"Edit","input":{"file_path":"src/x.rs"}},{"type":"tool_use","id":"b","name":"Grep","input":{"pattern":"p"}}]}}"#,
    );
    let sums: Vec<&str> = d
        .events
        .iter()
        .filter_map(|e| match e {
            Event::ToolCall { summary, .. } => Some(summary.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(sums, ["src/x.rs", "Grep"]);
}

#[test]
fn subagent_traffic_is_skipped_and_max_turns_stops() {
    let mut c = started_codec();
    let events = run_fixture(&mut c, SUBAGENT);
    // Only the main agent's Task call, its tool_result, init, and the final completion.
    let kinds: Vec<&str> = events
        .iter()
        .map(|e| match e {
            Event::TurnStarted { .. } => "turn_started",
            Event::SessionStarted { .. } => "session",
            Event::ToolCall { .. } => "tool_call",
            Event::ToolResult { .. } => "tool_result",
            Event::TurnCompleted { .. } => "turn_completed",
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "turn_started",
            "session",
            "tool_call",
            "tool_result",
            "turn_completed"
        ]
    );
    assert!(events.contains(&Event::ToolResult {
        call_id: "toolu_task".into(),
        status: ToolStatus::Completed,
        output: Some("found\nit".into()),
    }));
    // The sub-agent `result` did not end the turn; the main one did, as Stopped.
    assert_eq!(
        events.last().unwrap(),
        &Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Stopped {
                reason: "error_max_turns".into()
            },
            usage: Some(Usage {
                input_tokens: Some(1),
                output_tokens: Some(2),
                cost_usd: Some(0.5)
            }),
        }
    );
}

#[test]
fn subagent_result_alone_keeps_turn_running() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let d = c.decode(r#"{"type":"result","subtype":"success","parent_tool_use_id":"t1"}"#);
    assert!(d.events.is_empty() || d.events == vec![Event::TurnStarted { turn_id: None }]);
    assert!(c.turn_running());
}

#[test]
fn result_failure_modes() {
    let mut c = ready_codec();
    c.prompt("a").unwrap();
    let d = c
        .decode(r#"{"type":"result","subtype":"error_during_execution","errors":["bad","worse"]}"#);
    assert!(matches!(
        d.events.last(),
        Some(Event::TurnCompleted { outcome: TurnOutcome::Failed { message }, usage: None, .. })
            if message == "bad; worse"
    ));
    c.prompt("b").unwrap();
    let d =
        c.decode(r#"{"type":"result","subtype":"success","is_error":true,"result":"API down"}"#);
    assert!(matches!(
        d.events.last(),
        Some(Event::TurnCompleted { outcome: TurnOutcome::Failed { message }, .. })
            if message == "API down"
    ));
}

#[test]
fn permission_request_options_and_allow_once() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let d = c.decode(&permission_line("req-7", true));
    let Event::PermissionRequest(p) = &d.events[1] else {
        panic!("{:?}", d.events)
    };
    assert_eq!(p.request_id, "req-7");
    assert_eq!(p.tool, "Bash");
    assert_eq!(p.summary, "rm -rf build");
    let opts: Vec<(&str, PermissionKind)> =
        p.options.iter().map(|o| (o.id.as_str(), o.kind)).collect();
    assert_eq!(
        opts,
        [
            ("allow_once", PermissionKind::AllowOnce),
            ("allow_always", PermissionKind::AllowAlways),
            ("deny", PermissionKind::RejectOnce)
        ]
    );
    assert!(d.replies.is_empty(), "never auto-approve");
    let lines = c
        .respond_permission(
            "req-7",
            &Decision::Select {
                option_id: "allow_once".into(),
            },
        )
        .unwrap();
    assert_eq!(
        v(&lines[0]),
        json!({"type":"control_response","response":{"subtype":"success","request_id":"req-7",
            "response":{"behavior":"allow","updatedInput":{"command":"rm -rf build"}}}})
    );
    assert_eq!(lines.len(), 1);
    // Answered: no longer pending, and not resolved again at turn end.
    assert_eq!(
        c.respond_permission("req-7", &Decision::Cancel),
        Err(CodecError::UnknownRequest("req-7".into()))
    );
    let d = c.decode(r#"{"type":"result","subtype":"success"}"#);
    assert_eq!(d.events.len(), 1);
}

#[test]
fn permission_allow_always_passes_suggestions() {
    let (mut c, id) = running_with_permission(true);
    let lines = c
        .respond_permission(
            &id,
            &Decision::Select {
                option_id: "allow_always".into(),
            },
        )
        .unwrap();
    assert_eq!(
        v(&lines[0])["response"]["response"],
        json!({"behavior":"allow","updatedInput":{"command":"rm -rf build"},
            "updatedPermissions":[{"type":"addRules","rules":[{"toolName":"Bash"}]}]})
    );
}

#[test]
fn permission_allow_always_without_suggestions_is_plain_allow() {
    let (mut c, id) = running_with_permission(false);
    let lines = c
        .respond_permission(
            &id,
            &Decision::Select {
                option_id: "allow_always".into(),
            },
        )
        .unwrap();
    assert_eq!(
        v(&lines[0])["response"]["response"],
        json!({"behavior":"allow","updatedInput":{"command":"rm -rf build"}})
    );
}

#[test]
fn permission_deny_variants_and_bad_option() {
    let (mut c, id) = running_with_permission(false);
    assert_eq!(
        c.respond_permission(
            &id,
            &Decision::Select {
                option_id: "bogus".into()
            }
        ),
        Err(CodecError::UnknownRequest("bogus".into()))
    );
    let lines = c
        .respond_permission(
            &id,
            &Decision::Deny {
                message: Some("not now".into()),
            },
        )
        .unwrap();
    assert_eq!(
        v(&lines[0]),
        json!({"type":"control_response","response":{"subtype":"success","request_id":"req-7",
            "response":{"behavior":"deny","message":"not now"}}})
    );
    let (mut c, id) = running_with_permission(false);
    let lines = c
        .respond_permission(
            &id,
            &Decision::Select {
                option_id: "deny".into(),
            },
        )
        .unwrap();
    assert_eq!(
        v(&lines[0])["response"]["response"],
        json!({"behavior":"deny","message":"denied"})
    );
}

#[test]
fn permission_cancel_denies_with_interrupt_and_ends_as_interrupted() {
    let (mut c, id) = running_with_permission(false);
    let lines = c.respond_permission(&id, &Decision::Cancel).unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        v(&lines[0]),
        json!({"type":"control_response","response":{"subtype":"success","request_id":"req-7",
            "response":{"behavior":"deny","message":"cancelled","interrupt":true}}})
    );
    assert_eq!(
        v(&lines[1]),
        json!({"type":"control_request","request_id":"crewdesk-2","request":{"subtype":"interrupt"}})
    );
    let d = c.decode(r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#);
    assert!(matches!(
        d.events.last(),
        Some(Event::TurnCompleted {
            outcome: TurnOutcome::Interrupted,
            ..
        })
    ));
}

#[test]
fn control_cancel_request_resolves_permission() {
    let (mut c, id) = running_with_permission(false);
    let d = c.decode(r#"{"type":"control_cancel_request","request_id":"req-7"}"#);
    assert_eq!(
        d.events,
        vec![Event::PermissionResolved {
            request_id: id.clone()
        }]
    );
    assert_eq!(
        c.respond_permission(&id, &Decision::Cancel),
        Err(CodecError::UnknownRequest(id))
    );
}

#[test]
fn turn_end_resolves_pending_before_completion() {
    let (mut c, _) = running_with_permission(false);
    let d = c.decode(r#"{"type":"result","subtype":"success"}"#);
    assert_eq!(
        d.events[0],
        Event::PermissionResolved {
            request_id: "req-7".into()
        }
    );
    assert!(matches!(d.events[1], Event::TurnCompleted { .. }));
}

#[test]
fn unknown_control_subtype_gets_error_response_with_original_id() {
    let mut c = ready_codec();
    let d = c.decode(
        r#"{"type":"control_request","request_id":42,"request":{"subtype":"hook_callback"}}"#,
    );
    assert_eq!(
        d.events,
        vec![Event::Unknown {
            raw_type: "control_request/hook_callback".into()
        }]
    );
    let reply = v(&d.replies[0]);
    assert_eq!(reply["type"], "control_response");
    assert_eq!(reply["response"]["subtype"], "error");
    assert_eq!(reply["response"]["request_id"], 42);
    assert!(
        reply["response"]["error"]
            .as_str()
            .unwrap()
            .contains("hook_callback")
    );
}

#[test]
fn interrupt_line_and_error_response() {
    let mut c = ready_codec();
    assert_eq!(c.interrupt(), Ok(Vec::new()), "no turn, nothing to do");
    c.prompt("go").unwrap();
    let lines = c.interrupt().unwrap();
    assert_eq!(
        v(&lines[0]),
        json!({"type":"control_request","request_id":"crewdesk-2","request":{"subtype":"interrupt"}})
    );
    let d = c.decode(
        r#"{"type":"control_response","response":{"subtype":"error","request_id":"crewdesk-2","error":"too late"}}"#,
    );
    assert_eq!(
        d.events.last().unwrap(),
        &Event::Error {
            message: "interrupt failed: too late".into(),
            fatal: false
        }
    );
}

#[test]
fn interrupt_denies_pending_permissions_once() {
    let (mut c, id) = running_with_permission(false);
    let lines = c.interrupt().unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(v(&lines[0])["response"]["response"]["interrupt"], true);
    // Already answered by interrupt: the caller cannot answer again.
    assert_eq!(
        c.respond_permission(&id, &Decision::Deny { message: None }),
        Err(CodecError::UnknownRequest(id.clone()))
    );
    let d = c.decode(r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#);
    assert_eq!(d.events[0], Event::PermissionResolved { request_id: id });
}

#[test]
fn stray_stdout_preserves_pending_initialize() {
    let mut c = started_codec();
    let init = r#"{"type":"system","subtype":"init","session_id":"s"}"#;
    assert!(matches!(
        &c.decode(init).events[..],
        [Event::SessionStarted { .. }]
    ));
    for stray in [
        "loading...",
        "",
        r#"{"unexpected":true}"#,
        r#"{"type":"control_response","response":{"request_id":"crewdesk-1"}}"#,
    ] {
        let d = c.decode(stray);
        assert!(
            matches!(&d.events[..], [Event::Error { fatal: false, .. }]),
            "{stray}: {d:?}"
        );
        assert!(d.replies.is_empty());
    }
    assert_eq!(
        c.decode(FULL_TURN.lines().next().unwrap()),
        Decoded::default()
    );
    assert!(c.ready());
}

#[test]
fn repeated_assistant_text_keeps_both_message_ids() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    for id in ["first", "second"] {
        let frame = json!({"type": "assistant", "message": {
            "id": id, "content": [{"type": "text", "text": "same"}]
        }});
        assert_eq!(
            text_of(&c.decode(&frame.to_string()).events),
            [(Some(id.into()), "same".into(), false)]
        );
        let stray = c.decode(r#"{"type":"result"}"#);
        assert!(matches!(
            &stray.events[..],
            [Event::Error { fatal: false, .. }]
        ));
        assert!(c.turn_running());
    }
}

#[test]
fn malformed_lines_and_unknown_types() {
    let mut c = ready_codec();
    for bad in ["not json", "[1,2]", r#"{"no_type":1}"#, ""] {
        let d = c.decode(bad);
        assert!(
            matches!(d.events.as_slice(), [Event::Error { fatal: false, .. }]),
            "{bad:?} -> {d:?}"
        );
        assert!(d.replies.is_empty());
    }
    // Rate-limit meters, progress messages and heartbeats carry nothing for the caller.
    for quiet in [
        r#"{"type":"rate_limit_event"}"#,
        r#"{"type":"system","subtype":"status","status":"requesting"}"#,
        r#"{"type":"system","subtype":"thinking_tokens","estimated_tokens":5}"#,
        r#"{"type":"system","subtype":"commands_changed","commands":[]}"#,
        r#"{"type":"keep_alive"}"#,
    ] {
        assert!(c.decode(quiet).events.is_empty(), "{quiet}");
    }
    let d = c.decode(r#"{"type":"system","subtype":"compact_boundary"}"#);
    assert_eq!(
        d.events,
        vec![Event::Unknown {
            raw_type: "system/compact_boundary".into()
        }]
    );
}

#[test]
fn eof_during_turn_with_pending_permission() {
    let (mut c, _) = running_with_permission(false);
    let events = c.on_eof();
    assert!(matches!(events[0], Event::Error { fatal: true, .. }));
    assert_eq!(
        events[1],
        Event::PermissionResolved {
            request_id: "req-7".into()
        }
    );
    assert!(matches!(
        events[2],
        Event::TurnCompleted {
            outcome: TurnOutcome::Failed { .. },
            ..
        }
    ));
    assert!(!c.turn_running() && !c.ready());
}

#[test]
fn eof_when_idle_is_only_fatal_error() {
    let mut c = ready_codec();
    let events = c.on_eof();
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], Event::Error { fatal: true, .. }));
}

#[test]
fn read_only_drops_suggestions_and_blocks_exit_plan_mode() {
    let mut c = read_only_codec();
    c.decode(&permission_line("r1", true));
    let lines = c
        .respond_permission(
            "r1",
            &Decision::Select {
                option_id: "allow_always".into(),
            },
        )
        .unwrap();
    assert_eq!(
        v(&lines[0])["response"]["response"],
        json!({"behavior":"allow","updatedInput":{"command":"rm -rf build"}})
    );
    let d = c.decode(
        r#"{"type":"control_request","request_id":"r2","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{"plan":"x"},"permission_suggestions":[{"type":"setMode","mode":"default"}]}}"#,
    );
    let Event::PermissionRequest(p) = &d.events[0] else {
        panic!("{:?}", d.events)
    };
    let ids: Vec<&str> = p.options.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["deny"]);
    assert_eq!(
        c.respond_permission(
            "r2",
            &Decision::Select {
                option_id: "allow_once".into()
            }
        ),
        Err(CodecError::UnknownRequest("allow_once".into()))
    );
    let lines = c
        .respond_permission("r2", &Decision::Deny { message: None })
        .unwrap();
    assert_eq!(v(&lines[0])["response"]["response"]["behavior"], "deny");
}

#[test]
fn ask_mode_allows_exit_plan_mode() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let d = c.decode(
        r#"{"type":"control_request","request_id":"r2","request":{"subtype":"can_use_tool","tool_name":"ExitPlanMode","input":{}}}"#,
    );
    let Event::PermissionRequest(p) = &d.events[1] else {
        panic!("{:?}", d.events)
    };
    assert_eq!(p.options.len(), 3);
}

#[test]
fn result_without_turn_is_unknown_and_state_stays_idle() {
    let mut c = ready_codec();
    let d = c.decode(r#"{"type":"result","subtype":"success"}"#);
    assert_eq!(
        d.events,
        vec![Event::Unknown {
            raw_type: "result/without_turn".into()
        }]
    );
    assert!(!c.turn_running());
    assert!(c.prompt("ok").is_ok());
    c.decode(r#"{"type":"result","subtype":"success"}"#);
    let d = c.decode(r#"{"type":"result","subtype":"success"}"#);
    assert!(matches!(d.events.as_slice(), [Event::Unknown { .. }]));
    assert!(c.prompt("again").is_ok());
}

#[test]
fn session_started_only_when_id_changes() {
    let mut c = ready_codec();
    let init = r#"{"type":"system","subtype":"init","session_id":"s1","model":"m"}"#;
    assert_eq!(c.decode(init).events.len(), 1);
    assert!(c.decode(init).events.is_empty());
    let d = c.decode(r#"{"type":"system","subtype":"init","session_id":"s2"}"#);
    assert!(
        matches!(d.events.as_slice(), [Event::SessionStarted { session_id, .. }] if session_id == "s2")
    );
}

#[test]
fn usage_counts_cache_reads_and_writes_as_input() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let d = c.decode(
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s1","usage":{"input_tokens":2,"cache_creation_input_tokens":10,"cache_read_input_tokens":5,"output_tokens":7}}"#,
    );
    assert_eq!(
        d.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(17),
                output_tokens: Some(7),
                cost_usd: None,
            }),
        })
    );
}

#[test]
fn usage_with_only_a_cache_field_still_reports_input() {
    let mut c = ready_codec();
    c.prompt("go").unwrap();
    let d = c.decode(
        r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s1","usage":{"cache_read_input_tokens":5}}"#,
    );
    assert!(matches!(
        d.events.last(),
        Some(Event::TurnCompleted {
            usage: Some(Usage {
                input_tokens: Some(5),
                output_tokens: None,
                cost_usd: None,
            }),
            ..
        })
    ));
}

#[test]
fn default_matches_new() {
    assert!(!ClaudeCodec::default().ready());
}
