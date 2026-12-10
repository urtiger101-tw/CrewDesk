//! Tests for the ACP codec.
//!
//! The fixtures under `tests/fixtures/acp/` are `*.synthesized.jsonl`: written by hand from the
//! ACP specification, not recorded from a live `agy acp` or `gemini --experimental-acp`. Round 2
//! replaces them with recordings. Ids in the fixtures assume this codec's id order: initialize
//! is 1, session/new (or session/load) is 2, the first prompt is 3.
use super::*;

use serde_json::{Value, json};
use std::path::PathBuf;

const TURN_FULL: &str = include_str!("../tests/fixtures/acp/turn_full.synthesized.jsonl");
const LOAD_REPLAY: &str = include_str!("../tests/fixtures/acp/load_replay.synthesized.jsonl");
const AUTH_ERROR: &str = include_str!("../tests/fixtures/acp/auth_error.synthesized.jsonl");

fn opts(resume: Option<&str>) -> LaunchOptions {
    LaunchOptions {
        cwd: PathBuf::from("F:/work/repo"),
        model: Some("ignored-model".into()),
        resume: resume.map(str::to_string),
        approval: ApprovalMode::ReadOnly,
    }
}

fn line(value: Value) -> String {
    value.to_string()
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("test line is JSON")
}

fn init_result(load_session: bool) -> String {
    line(json!({"jsonrpc": "2.0", "id": 1, "result": {
        "protocolVersion": 1,
        "agentCapabilities": {"loadSession": load_session}
    }}))
}

fn session_new_result(session: &str) -> String {
    line(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": session}}))
}

fn stop_response(id: i64, stop_reason: &str) -> String {
    line(json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": stop_reason}}))
}

/// A codec that finished the handshake with session `sess-1`.
fn ready_codec() -> AcpCodec {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    codec.start(&opts(None));
    codec.decode(&init_result(false));
    let decoded = codec.decode(&session_new_result("sess-1"));
    assert_eq!(
        decoded.events,
        vec![Event::SessionStarted {
            session_id: "sess-1".into(),
            model: None
        }]
    );
    assert!(codec.ready());
    codec
}

/// A ready codec with a prompt sent (request id 3) and its `TurnStarted` drained.
fn running_codec() -> AcpCodec {
    let mut codec = ready_codec();
    codec.prompt("hello").expect("prompt sent");
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "plan", "entries": []}}})));
    assert_eq!(decoded.events[0], Event::TurnStarted { turn_id: None });
    codec
}

fn permission_request(id: Value) -> String {
    line(
        json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {
            "sessionId": "sess-1",
            "toolCall": {"toolCallId": "call-7", "title": "Run ls", "kind": "execute",
                "rawInput": {"command": "ls"}},
            "options": [
                {"optionId": "allow_once", "name": "Allow once", "kind": "allow_once"},
                {"optionId": "allow_always", "name": "Always allow", "kind": "allow_always"},
                {"optionId": "reject_once", "name": "Reject", "kind": "reject_once"},
                {"optionId": "reject_always", "name": "Never", "kind": "reject_always"}
            ]
        }}),
    )
}

/// A running turn with one pending permission request. Returns the codec and its request key.
fn codec_with_permission(id: Value) -> (AcpCodec, String) {
    let mut codec = running_codec();
    let decoded = codec.decode(&permission_request(id));
    let Event::PermissionRequest(request) = &decoded.events[0] else {
        panic!("expected a permission request, got {:?}", decoded.events);
    };
    (codec, request.request_id.clone())
}

fn reply_of(lines: &[String]) -> Value {
    assert_eq!(lines.len(), 1, "one reply line: {lines:?}");
    parse(&lines[0])
}

#[test]
fn launch_args_per_flavor() {
    let agy = AcpCodec::new(AcpFlavor::Agy);
    assert_eq!(agy.launch_args(&opts(None)), vec!["acp".to_string()]);
    let gemini = AcpCodec::new(AcpFlavor::Gemini);
    assert_eq!(
        gemini.launch_args(&opts(None)),
        vec!["--experimental-acp".to_string()]
    );
    // Model and approval are not settable by flag, so they do not change argv.
    let mut with_model = opts(None);
    with_model.approval = ApprovalMode::Ask;
    assert_eq!(
        gemini.launch_args(&with_model),
        gemini.launch_args(&opts(None))
    );
}

#[test]
fn provider_and_capabilities_are_honest() {
    let codec = AcpCodec::new(AcpFlavor::Gemini);
    assert_eq!(codec.provider(), Provider::Acp(AcpFlavor::Gemini));
    let caps = codec.capabilities();
    assert!(caps.streaming_text && caps.permission_requests && caps.interrupt && caps.resume);
    assert!(!caps.steer_mid_turn);
    assert!(!caps.enforces_read_only);
    assert!(
        caps.notes
            .iter()
            .any(|note| note.contains("ACP has no client-enforced read-only mode"))
    );
}

#[test]
fn handshake_exact_json_initialize_then_session_new() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let lines = codec.start(&opts(None));
    assert_eq!(lines.len(), 1);
    assert!(!lines[0].contains('\n'), "one message per line");
    assert_eq!(
        parse(&lines[0]),
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false
            }
        }})
    );
    assert!(!codec.ready());

    let decoded = codec.decode(&init_result(false));
    assert!(decoded.events.is_empty());
    assert_eq!(decoded.replies.len(), 1);
    assert_eq!(
        parse(&decoded.replies[0]),
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": "F:/work/repo", "mcpServers": []}})
    );
    assert!(!codec.ready(), "ready only after session/new answers");
}

#[test]
fn resume_uses_session_load_when_agent_advertises_it() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    codec.start(&opts(Some("sess-old")));
    let decoded = codec.decode(&init_result(true));
    assert!(decoded.events.is_empty());
    assert_eq!(
        parse(&decoded.replies[0]),
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/load", "params": {
            "sessionId": "sess-old", "cwd": "F:/work/repo", "mcpServers": []}})
    );
}

#[test]
fn resume_without_load_session_starts_new_with_notice() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    codec.start(&opts(Some("sess-old")));
    let decoded = codec.decode(&init_result(false));
    assert_eq!(decoded.replies.len(), 1);
    assert_eq!(parse(&decoded.replies[0])["method"], "session/new");
    assert_eq!(decoded.events.len(), 1);
    match &decoded.events[0] {
        Event::Error { message, fatal } => {
            assert!(!fatal);
            assert!(message.contains("resume is not supported"), "{message}");
        }
        other => panic!("expected a notice, got {other:?}"),
    }
}

#[test]
fn tool_call_name_is_name_then_kind_and_input_is_raw_then_args() {
    let mut c = running_codec();
    let agy = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-1","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"t","status":"in_progress","kind":"edit","name":"write_file","args":{"Path":"a"}}}}"#;
    let events = c.decode(agy).events;
    assert_eq!(
        events,
        vec![Event::ToolCall {
            call_id: "c1".into(),
            name: "write_file".into(),
            summary: "t".into(),
            input: json!({"Path": "a"}),
        }]
    );
    // No name and no rawInput or args: the kind names it and the whole update is the input.
    let bare = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-1","update":{"sessionUpdate":"tool_call","toolCallId":"c2","title":"t","status":"in_progress","kind":"edit"}}}"#;
    let events = c.decode(bare).events;
    let Event::ToolCall { name, input, .. } = &events[0] else {
        panic!("{events:?}")
    };
    assert_eq!(name, "edit");
    assert_eq!(input["toolCallId"], "c2");
}

#[test]
fn prompt_usage_counts_cached_tokens_as_input() {
    let mut c = running_codec();
    let decoded = c.decode(&line(json!({"jsonrpc": "2.0", "id": 3, "result": {
        "stopReason": "end_turn",
        "usage": {"inputTokens": 10, "cachedReadTokens": 5, "cachedWriteTokens": 2, "outputTokens": 4}}})));
    assert_eq!(
        decoded.events,
        vec![Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(17),
                output_tokens: Some(4),
                cost_usd: None,
            }),
        }]
    );
}

#[test]
fn session_info_is_reported_and_meters_are_skipped() {
    let mut c = running_codec();
    let session = |update: Value| {
        line(json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "sess-1", "update": update}}))
    };
    let d = c.decode(&session(
        json!({"sessionUpdate": "session_info_update", "title": "Probe"}),
    ));
    assert_eq!(
        d.events,
        vec![Event::SessionInfo {
            title: Some("Probe".into())
        }]
    );
    for quiet in [
        json!({"sessionUpdate": "usage_update", "size": 1, "used": 0}),
        json!({"sessionUpdate": "available_commands_update", "availableCommands": []}),
    ] {
        assert!(c.decode(&session(quiet)).events.is_empty());
    }
}

#[test]
fn history_replay_is_skipped_during_session_load() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let mut lines = LOAD_REPLAY.lines();
    codec.start(&opts(Some("sess-old")));
    codec.decode(lines.next().expect("initialize response"));
    let mut replayed = Vec::new();
    for history in lines.by_ref().take(4) {
        replayed.extend(codec.decode(history).events);
    }
    assert!(
        replayed.is_empty(),
        "replay must not become a live turn: {replayed:?}"
    );
    assert!(!codec.ready());

    let loaded = codec.decode(lines.next().expect("session/load response"));
    assert_eq!(
        loaded.events,
        vec![Event::SessionStarted {
            session_id: "sess-old".into(),
            model: None
        }]
    );
    assert!(codec.ready());

    // After the load response, live updates on the same session are reported again.
    let live = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-old", "update": {"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "live"}}}})));
    assert_eq!(
        live.events,
        vec![Event::AssistantText {
            item_id: None,
            text: "live".into(),
            delta: true
        }]
    );
}

#[test]
fn prompt_before_ready_is_not_ready() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    assert_eq!(codec.prompt("hi"), Err(CodecError::NotReady));
    codec.start(&opts(None));
    assert_eq!(codec.prompt("hi"), Err(CodecError::NotReady));
    codec.decode(&init_result(false));
    assert_eq!(codec.prompt("hi"), Err(CodecError::NotReady));
}

#[test]
fn prompt_while_running_is_busy() {
    let mut codec = ready_codec();
    let lines = codec.prompt("first").expect("first prompt");
    let body = parse(&lines[0]);
    assert_eq!(
        body,
        json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {
            "sessionId": "sess-1", "prompt": [{"type": "text", "text": "first"}]}})
    );
    assert!(codec.turn_running());
    assert_eq!(codec.prompt("second"), Err(CodecError::Busy));
}

#[test]
fn steer_is_unsupported() {
    let mut codec = running_codec();
    assert_eq!(
        codec.steer("more"),
        Err(CodecError::Unsupported("steer_mid_turn"))
    );
}

#[test]
fn full_turn_from_fixture() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let lines: Vec<&str> = TURN_FULL.lines().collect();
    codec.start(&opts(None));
    codec.decode(lines[0]);
    codec.decode(lines[1]);
    codec.prompt("list src").expect("prompt sent");

    let mut events = Vec::new();
    for text in &lines[2..] {
        events.extend(codec.decode(text).events);
    }
    assert_eq!(
        events,
        vec![
            Event::TurnStarted { turn_id: None },
            Event::Reasoning {
                item_id: None,
                text: "Planning the listing.".into(),
                delta: true
            },
            Event::AssistantText {
                item_id: None,
                text: "Let me ".into(),
                delta: true
            },
            Event::AssistantText {
                item_id: None,
                text: "list the files.".into(),
                delta: true
            },
            Event::ToolCall {
                call_id: "call-1".into(),
                name: "execute".into(),
                summary: "List files in src".into(),
                input: json!({"command": "ls src"}),
            },
            Event::ToolResult {
                call_id: "call-1".into(),
                status: ToolStatus::Completed,
                output: Some("lib.rs\nevent.rs".into()),
            },
            Event::Unknown {
                raw_type: "session/update/plan".into()
            },
            Event::TurnCompleted {
                turn_id: None,
                outcome: TurnOutcome::Completed,
                usage: None
            },
        ]
    );
    assert!(!codec.turn_running());
}

#[test]
fn every_stop_reason_maps_to_its_outcome() {
    let cases = [
        ("end_turn", TurnOutcome::Completed),
        ("cancelled", TurnOutcome::Interrupted),
        (
            "max_tokens",
            TurnOutcome::Stopped {
                reason: "max_tokens".into(),
            },
        ),
        (
            "max_turn_requests",
            TurnOutcome::Stopped {
                reason: "max_turn_requests".into(),
            },
        ),
        (
            "refusal",
            TurnOutcome::Stopped {
                reason: "refusal".into(),
            },
        ),
    ];
    for (reason, outcome) in cases {
        let mut codec = running_codec();
        let decoded = codec.decode(&stop_response(3, reason));
        assert_eq!(
            decoded.events,
            vec![Event::TurnCompleted {
                turn_id: None,
                outcome,
                usage: None
            }],
            "stopReason {reason}"
        );
        assert!(!codec.turn_running());
        assert!(codec.ready(), "the session survives a finished turn");
    }
}

#[test]
fn prompt_error_response_fails_the_turn() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 3,
        "error": {"code": -32603, "message": "model overloaded"}})));
    assert_eq!(
        decoded.events,
        vec![Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Failed {
                message: "model overloaded".into()
            },
            usage: None
        }]
    );
}

#[test]
fn tool_call_update_in_progress_is_not_reported_and_unknown_session_update_is() {
    let mut codec = running_codec();
    let progress = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call_update",
            "toolCallId": "call-9", "status": "in_progress"}}})));
    assert!(progress.events.is_empty());
    let other = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "current_mode_update",
            "currentModeId": "code"}}})));
    assert_eq!(
        other.events,
        vec![Event::Unknown {
            raw_type: "session/update/current_mode_update".into()
        }]
    );
}

#[test]
fn non_text_chunk_is_unknown_not_empty_text() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "agent_message_chunk",
            "content": {"type": "image", "data": "AAAA", "mimeType": "image/png"}}}})));
    assert_eq!(
        decoded.events,
        vec![Event::Unknown {
            raw_type: "session/update/agent_message_chunk".into()
        }]
    );
}

#[test]
fn unknown_notification_is_reported_by_method() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/other",
        "params": {}})));
    assert_eq!(
        decoded.events,
        vec![Event::Unknown {
            raw_type: "session/other".into()
        }]
    );
}

#[test]
fn permission_select_replies_with_string_id() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-req-1"));
    let lines = codec
        .respond_permission(
            &request_id,
            &Decision::Select {
                option_id: "allow_once".into(),
            },
        )
        .expect("offered option");
    let reply = reply_of(&lines);
    assert_eq!(reply["id"], json!("srv-req-1"));
    assert_eq!(
        reply["result"],
        json!({"outcome": {"outcome": "selected", "optionId": "allow_once"}})
    );
    // An answered request is no longer pending.
    assert_eq!(
        codec.respond_permission(
            &request_id,
            &Decision::Select {
                option_id: "allow_once".into()
            }
        ),
        Err(CodecError::UnknownRequest(request_id))
    );
}

#[test]
fn permission_request_maps_options_and_summary() {
    let mut codec = running_codec();
    let decoded = codec.decode(&permission_request(json!(7)));
    assert!(
        decoded.replies.is_empty(),
        "the caller decides; nothing is auto-approved"
    );
    match &decoded.events[0] {
        Event::PermissionRequest(request) => {
            assert_eq!(request.summary, "Run ls");
            assert_eq!(request.tool, "execute");
            assert_eq!(request.input, json!({"command": "ls"}));
            assert_eq!(
                request.options,
                vec![
                    PermissionOption {
                        id: "allow_once".into(),
                        label: "Allow once".into(),
                        kind: PermissionKind::AllowOnce
                    },
                    PermissionOption {
                        id: "allow_always".into(),
                        label: "Always allow".into(),
                        kind: PermissionKind::AllowAlways
                    },
                    PermissionOption {
                        id: "reject_once".into(),
                        label: "Reject".into(),
                        kind: PermissionKind::RejectOnce
                    },
                    PermissionOption {
                        id: "reject_always".into(),
                        label: "Never".into(),
                        kind: PermissionKind::RejectAlways
                    },
                ]
            );
        }
        other => panic!("expected a permission request, got {other:?}"),
    }
}

#[test]
fn permission_deny_selects_reject_once_with_integer_id() {
    let (mut codec, request_id) = codec_with_permission(json!(42));
    let lines = codec
        .respond_permission(
            &request_id,
            &Decision::Deny {
                message: Some("no".into()),
            },
        )
        .expect("deny");
    let reply = reply_of(&lines);
    assert_eq!(reply["id"], json!(42));
    assert_eq!(
        reply["result"],
        json!({"outcome": {"outcome": "selected", "optionId": "reject_once"}})
    );
}

#[test]
fn permission_cancel_replies_cancelled() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-req-3"));
    let lines = codec
        .respond_permission(&request_id, &Decision::Cancel)
        .expect("cancel");
    // The reply, then session/cancel: Cancel ends the turn like interrupt.
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(parse(&lines[0])["id"], json!("srv-req-3"));
    assert_eq!(
        parse(&lines[0])["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );
    assert_eq!(parse(&lines[1])["method"], "session/cancel");
}

#[test]
fn deny_without_reject_option_is_cancelled() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(
        json!({"jsonrpc": "2.0", "id": "p", "method": "session/request_permission",
        "params": {"sessionId": "sess-1", "toolCall": {"title": "x"},
            "options": [{"optionId": "allow_once", "name": "Allow", "kind": "allow_once"}]}}),
    ));
    let Event::PermissionRequest(request) = &decoded.events[0] else {
        panic!("expected a permission request");
    };
    let lines = codec
        .respond_permission(&request.request_id, &Decision::Deny { message: None })
        .expect("deny");
    assert_eq!(
        reply_of(&lines)["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );
}

#[test]
fn permission_with_unoffered_option_is_unknown_and_stays_pending() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-req-4"));
    assert_eq!(
        codec.respond_permission(
            &request_id,
            &Decision::Select {
                option_id: "made_up".into()
            }
        ),
        Err(CodecError::UnknownRequest("made_up".into()))
    );
    // Still pending: a valid answer works.
    let lines = codec
        .respond_permission(
            &request_id,
            &Decision::Select {
                option_id: "reject_once".into(),
            },
        )
        .expect("valid option");
    assert_eq!(reply_of(&lines)["id"], json!("srv-req-4"));
}

#[test]
fn invalid_option_error_names_the_option_id_not_the_request() {
    let (mut codec, _request_id) = codec_with_permission(json!("srv-req-10"));
    assert_eq!(
        codec.respond_permission(
            "acp-perm-1",
            &Decision::Select {
                option_id: "made_up".into()
            }
        ),
        Err(CodecError::UnknownRequest("made_up".into()))
    );
}

#[test]
fn cancel_decision_ends_turn_like_interrupt() {
    let (mut codec, first) = codec_with_permission(json!("srv-a"));
    let second_decoded = codec.decode(&permission_request(json!("srv-b")));
    let Event::PermissionRequest(second) = &second_decoded.events[0] else {
        panic!("expected a second permission request");
    };
    let second = second.request_id.clone();

    let lines = codec
        .respond_permission(&first, &Decision::Cancel)
        .expect("cancel");
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(parse(&lines[0])["id"], json!("srv-a"));
    assert_eq!(
        parse(&lines[0])["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );
    assert_eq!(
        parse(&lines[1]),
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}})
    );
    assert_eq!(parse(&lines[2])["id"], json!("srv-b"));
    assert_eq!(
        parse(&lines[2])["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );

    let decoded = codec.decode(&stop_response(3, "cancelled"));
    assert_eq!(
        decoded.events,
        vec![
            Event::PermissionResolved { request_id: second },
            Event::TurnCompleted {
                turn_id: None,
                outcome: TurnOutcome::Interrupted,
                usage: None
            },
        ]
    );
}

#[test]
fn cancel_decision_with_single_request_sends_session_cancel() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-c"));
    let lines = codec
        .respond_permission(&request_id, &Decision::Cancel)
        .expect("cancel");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(parse(&lines[1])["method"], "session/cancel");
}

#[test]
fn failed_prompt_after_interrupt_is_interrupted_and_flag_clears() {
    let mut codec = running_codec();
    codec.interrupt().expect("interrupt");
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 3,
        "error": {"code": -32603, "message": "aborted"}})));
    assert_eq!(
        decoded.events,
        vec![Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Interrupted,
            usage: None
        }]
    );
    // The next turn's failure is a real failure again.
    codec.prompt("again").expect("second prompt");
    let next = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 4,
        "error": {"code": -32603, "message": "boom"}})));
    assert_eq!(
        next.events,
        vec![
            Event::TurnStarted { turn_id: None },
            Event::TurnCompleted {
                turn_id: None,
                outcome: TurnOutcome::Failed {
                    message: "boom".into()
                },
                usage: None
            }
        ]
    );
}

#[test]
fn cancel_decision_then_failed_prompt_is_interrupted() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-d"));
    codec
        .respond_permission(&request_id, &Decision::Cancel)
        .expect("cancel");
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 3,
        "error": {"code": -32603, "message": "aborted"}})));
    assert_eq!(
        decoded.events,
        vec![Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Interrupted,
            usage: None
        }]
    );
}

#[test]
fn tool_call_already_completed_pairs_call_then_result() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call",
            "toolCallId": "call-f", "title": "Quick read", "kind": "read",
            "status": "completed", "rawInput": {"path": "a.txt"},
            "content": [{"type": "content", "content": {"type": "text", "text": "hi"}}]}}})));
    assert_eq!(
        decoded.events,
        vec![
            Event::ToolCall {
                call_id: "call-f".into(),
                name: "read".into(),
                summary: "Quick read".into(),
                input: json!({"path": "a.txt"}),
            },
            Event::ToolResult {
                call_id: "call-f".into(),
                status: ToolStatus::Completed,
                output: Some("hi".into()),
            },
        ]
    );
}

#[test]
fn result_for_call_first_seen_in_permission_gets_synthesized_call() {
    let (mut codec, _request_id) = codec_with_permission(json!("srv-e"));
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call_update",
            "toolCallId": "call-7", "status": "completed"}}})));
    assert_eq!(
        decoded.events,
        vec![
            Event::ToolCall {
                call_id: "call-7".into(),
                name: "execute".into(),
                summary: "Run ls".into(),
                input: json!({"command": "ls"}),
            },
            Event::ToolResult {
                call_id: "call-7".into(),
                status: ToolStatus::Completed,
                output: None,
            },
        ]
    );
    // Paired once: a second terminal update adds only a result.
    let again = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call_update",
            "toolCallId": "call-7", "status": "failed"}}})));
    assert_eq!(
        again.events,
        vec![Event::ToolResult {
            call_id: "call-7".into(),
            status: ToolStatus::Failed,
            output: None,
        }]
    );
}

#[test]
fn unseen_failed_update_synthesizes_call_from_update_fields() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call_update",
            "toolCallId": "call-x", "status": "failed", "title": "Compile", "kind": "execute"}}})));
    assert_eq!(decoded.events.len(), 2);
    assert_eq!(
        decoded.events[0],
        Event::ToolCall {
            call_id: "call-x".into(),
            name: "execute".into(),
            summary: "Compile".into(),
            input: json!({"sessionUpdate": "tool_call_update", "toolCallId": "call-x",
                "status": "failed", "title": "Compile", "kind": "execute"}),
        }
    );
    assert_eq!(
        decoded.events[1],
        Event::ToolResult {
            call_id: "call-x".into(),
            status: ToolStatus::Failed,
            output: None,
        }
    );
}

#[test]
fn seen_tool_call_is_not_duplicated_by_its_update() {
    let mut codec = running_codec();
    let first = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call",
            "toolCallId": "call-s", "title": "t", "kind": "read", "status": "pending"}}})));
    assert_eq!(first.events.len(), 1);
    let done = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-1", "update": {"sessionUpdate": "tool_call_update",
            "toolCallId": "call-s", "status": "completed"}}})));
    assert_eq!(
        done.events,
        vec![Event::ToolResult {
            call_id: "call-s".into(),
            status: ToolStatus::Completed,
            output: None,
        }]
    );
}

#[test]
fn model_comes_from_config_options_in_session_new() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    codec.start(&opts(None));
    codec.decode(&init_result(false));
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 2, "result": {
    "sessionId": "sess-m",
    "configOptions": [
        {"id": "mode", "currentValue": "code"},
        {"id": "model", "currentValue": "gemini-4-neon"}
    ]}})));
    assert_eq!(
        decoded.events,
        vec![Event::SessionStarted {
            session_id: "sess-m".into(),
            model: Some("gemini-4-neon".into()),
        }]
    );
}

#[test]
fn model_comes_from_config_options_in_session_load() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    codec.start(&opts(Some("sess-old")));
    codec.decode(&init_result(true));
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 2, "result": {
        "configOptions": [{"id": "model", "currentValue": "gemini-4-neon"}]}})));
    assert_eq!(
        decoded.events,
        vec![Event::SessionStarted {
            session_id: "sess-old".into(),
            model: Some("gemini-4-neon".into()),
        }]
    );
}

#[test]
fn unknown_permission_key_is_unknown_request() {
    let mut codec = running_codec();
    assert_eq!(
        codec.respond_permission("no-such-key", &Decision::Cancel),
        Err(CodecError::UnknownRequest("no-such-key".into()))
    );
}

#[test]
fn interrupt_with_pending_permission_cancels_it_then_resolves_before_turn_end() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-req-9"));
    let lines = codec.interrupt().expect("interrupt");
    assert_eq!(lines.len(), 2, "{lines:?}");
    let cancel = parse(&lines[0]);
    assert_eq!(
        cancel,
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}})
    );
    let answer = parse(&lines[1]);
    assert_eq!(answer["id"], json!("srv-req-9"));
    assert_eq!(
        answer["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );

    // The request is already answered, so the caller cannot answer it again.
    assert_eq!(
        codec.respond_permission(&request_id, &Decision::Cancel),
        Err(CodecError::UnknownRequest(request_id.clone()))
    );

    let decoded = codec.decode(&stop_response(3, "cancelled"));
    assert_eq!(
        decoded.events,
        vec![
            Event::PermissionResolved {
                request_id: request_id.clone()
            },
            Event::TurnCompleted {
                turn_id: None,
                outcome: TurnOutcome::Interrupted,
                usage: None
            },
        ]
    );
    assert!(!codec.turn_running());
}

#[test]
fn interrupt_without_turn_is_empty() {
    let mut codec = ready_codec();
    assert_eq!(codec.interrupt(), Ok(Vec::new()));
    let mut fresh = AcpCodec::new(AcpFlavor::Gemini);
    assert_eq!(fresh.interrupt(), Ok(Vec::new()));
}

#[test]
fn turn_end_resolves_unanswered_permission() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-req-5"));
    let decoded = codec.decode(&stop_response(3, "end_turn"));
    assert_eq!(
        decoded.events,
        vec![
            Event::PermissionResolved { request_id },
            Event::TurnCompleted {
                turn_id: None,
                outcome: TurnOutcome::Completed,
                usage: None
            },
        ]
    );
}

#[test]
fn server_requests_other_than_permission_get_method_not_found() {
    let mut codec = running_codec();
    for (id, method) in [
        (json!("fs-1"), "fs/read_text_file"),
        (json!(8), "fs/write_text_file"),
        (json!("term-1"), "terminal/create"),
        (json!(9), "something/unknown"),
    ] {
        let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": id, "method": method,
            "params": {"sessionId": "sess-1"}})));
        assert_eq!(
            decoded.events,
            vec![Event::Unknown {
                raw_type: method.into()
            }],
            "{method} is reported as Unknown"
        );
        assert_eq!(decoded.replies.len(), 1, "{method} must be answered");
        let reply = parse(&decoded.replies[0]);
        assert_eq!(reply["id"], id);
        assert_eq!(reply["error"]["code"], json!(-32601));
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains(method)
        );
    }
}

#[test]
fn updates_for_another_session_are_ignored() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "sess-2", "update": {"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "someone else"}}}})));
    assert!(decoded.events.is_empty());
}

#[test]
fn permission_for_another_session_is_cancelled_not_shown() {
    let mut codec = running_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 5,
        "method": "session/request_permission",
        "params": {"sessionId": "sess-2", "toolCall": {"title": "x"},
            "options": [{"optionId": "allow_once", "name": "Allow", "kind": "allow_once"}]}})));
    assert!(
        !decoded
            .events
            .iter()
            .any(|event| matches!(event, Event::PermissionRequest(_)))
    );
    assert_eq!(
        parse(&decoded.replies[0])["result"],
        json!({"outcome": {"outcome": "cancelled"}})
    );
}

#[test]
fn auth_error_on_session_new_is_fatal_and_names_auth_methods() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let mut lines = AUTH_ERROR.lines();
    codec.start(&opts(None));
    codec.decode(lines.next().expect("initialize response"));
    let decoded = codec.decode(lines.next().expect("session/new error"));
    assert_eq!(decoded.events.len(), 1);
    match &decoded.events[0] {
        Event::Error { message, fatal } => {
            assert!(fatal, "auth failure is fatal");
            assert!(message.contains("oauth-personal"), "{message}");
            assert!(message.contains("gemini-api-key"), "{message}");
        }
        other => panic!("expected a fatal error, got {other:?}"),
    }
    assert!(!codec.ready());
    assert_eq!(codec.prompt("hi"), Err(CodecError::NotReady));
}

#[test]
fn non_auth_handshake_error_is_fatal_without_auth_methods() {
    let mut codec = AcpCodec::new(AcpFlavor::Gemini);
    codec.start(&opts(None));
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 1,
        "error": {"code": -32603, "message": "internal failure"}})));
    match &decoded.events[0] {
        Event::Error { message, fatal } => {
            assert!(fatal);
            assert!(!message.contains("authMethods"), "{message}");
        }
        other => panic!("expected a fatal error, got {other:?}"),
    }
}

#[test]
fn stray_stdout_preserves_pending_session_new() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    codec.start(&opts(None));
    assert_eq!(codec.decode(&init_result(false)).replies.len(), 1);
    for stray in [
        "debug: starting agent",
        "",
        r#"{"jsonrpc":"2.0","id":2}"#,
        r#"{"jsonrpc":"2.0","id":2,"result":{},"error":{}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":7,"result":{}}"#,
    ] {
        let d = codec.decode(stray);
        assert!(
            matches!(&d.events[..], [Event::Error { fatal: false, .. }]),
            "{stray}: {d:?}"
        );
        assert!(d.replies.is_empty());
    }
    assert!(matches!(&codec.decode(&session_new_result("s")).events[..],
        [Event::SessionStarted { session_id, .. }] if session_id == "s"));
    assert!(codec.ready());
}

#[test]
fn malformed_lines_are_non_fatal_errors() {
    let mut codec = ready_codec();
    for bad in [
        "",
        "not json",
        "{",
        "[1,2,3]",
        "42",
        "null",
        r#"{"id":1,"result":{}}"#,
        r#"{"jsonrpc":"1.0","id":1,"result":{}}"#,
        r#"{"jsonrpc":"2.0"}"#,
        "\u{0}",
    ] {
        let decoded = codec.decode(bad);
        assert!(decoded.replies.is_empty(), "{bad:?}");
        assert_eq!(decoded.events.len(), 1, "{bad:?}");
        assert!(
            matches!(decoded.events[0], Event::Error { fatal: false, .. }),
            "{bad:?}: {:?}",
            decoded.events
        );
    }
    assert!(codec.ready(), "malformed lines do not end the session");
}

#[test]
fn response_to_unknown_id_is_non_fatal() {
    let mut codec = ready_codec();
    let decoded = codec.decode(&line(json!({"jsonrpc": "2.0", "id": 99, "result": {}})));
    assert!(matches!(
        decoded.events[0],
        Event::Error { fatal: false, .. }
    ));
}

#[test]
fn eof_during_turn_with_permission_fails_turn_in_order() {
    let (mut codec, request_id) = codec_with_permission(json!("srv-req-6"));
    let events = codec.on_eof();
    assert_eq!(events.len(), 3, "{events:?}");
    assert!(matches!(events[0], Event::Error { fatal: true, .. }));
    assert_eq!(events[1], Event::PermissionResolved { request_id });
    assert_eq!(
        events[2],
        Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Failed {
                message: "agent exited before the turn finished".into()
            },
            usage: None
        }
    );
    assert!(!codec.turn_running());
    assert!(!codec.ready());
    assert_eq!(codec.prompt("again"), Err(CodecError::NotReady));
}

#[test]
fn eof_before_handshake_is_only_fatal_error() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let events = codec.on_eof();
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], Event::Error { fatal: true, .. }));
}

#[test]
fn decoding_arbitrary_shapes_never_panics() {
    let mut codec = running_codec();
    for text in [
        r#"{"jsonrpc":"2.0","method":"session/update","params":null}"#,
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-1"}}"#,
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-1","update":{"sessionUpdate":"tool_call"}}}"#,
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"sess-1","update":{"sessionUpdate":"tool_call_update","status":"completed"}}}"#,
        r#"{"jsonrpc":"2.0","id":{"x":1},"method":"session/request_permission","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":3,"result":"not an object"}"#,
        r#"{"jsonrpc":"2.0","id":3,"error":"not an object"}"#,
        r#"{"jsonrpc":"2.0","id":3}"#,
        r#"{"jsonrpc":"2.0","method":"session/request_permission","id":null,"params":{"sessionId":"sess-1","options":[{"optionId":"a"}]}}"#,
    ] {
        let _ = codec.decode(text);
    }
}

#[test]
fn second_eof_does_not_repeat_turn_completion() {
    let mut codec = running_codec();
    let first = codec.on_eof();
    assert!(
        first
            .iter()
            .any(|event| matches!(event, Event::TurnCompleted { .. }))
    );
    // A second EOF reports the closure again but cannot resurrect the turn.
    let second = codec.on_eof();
    assert!(
        !second
            .iter()
            .any(|event| matches!(event, Event::TurnCompleted { .. }))
    );
}
