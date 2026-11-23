//! Replays the real Codex recordings through [`CodexCodec`]. Only the `from_agent` lines are fed
//! in, in order; the codec's own writes are compared with the recorded `to_agent` lines.
use super::*;
use std::path::PathBuf;

const LIVE_TEXT: &str = include_str!("../tests/fixtures/codex/live-text.recorded.jsonl");
const LIVE_WRITE_DENIED: &str =
    include_str!("../tests/fixtures/codex/live-write-denied.recorded.jsonl");

const RECORDED_PROMPT: &str =
    "Reply with exactly the word READY and nothing else. Do not use any tools.";
const WRITE_PROMPT: &str = "Create a file named probe.txt in the current directory containing the text hi. Use your file or shell tool to do it, then say DONE.";

/// Every `{"dir","line"}` entry of a recording, as (dir, line).
fn entries(recording: &str) -> Vec<(String, Value)> {
    recording
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("recording line is JSON");
            let dir = v["dir"].as_str().expect("dir").to_owned();
            (dir, v["line"].clone())
        })
        .collect()
}

fn recorded_writes(recording: &str) -> Vec<Value> {
    entries(recording)
        .into_iter()
        .filter(|(dir, _)| dir == "to_agent")
        .map(|(_, line)| line)
        .collect()
}

/// What the codec wrote during a replay, in order, plus every event it emitted.
struct Run {
    written: Vec<Value>,
    events: Vec<Event>,
}

impl Run {
    fn write(&mut self, lines: Vec<String>) {
        for line in lines {
            self.written
                .push(serde_json::from_str(&line).expect("codec wrote valid JSON"));
        }
    }
}

/// Feed the recording's `from_agent` lines to `codec`. Sends the prompt once the codec is ready
/// and denies every permission request.
fn replay(codec: &mut dyn Codec, recording: &str, prompt: &str) -> Run {
    let mut run = Run {
        written: Vec::new(),
        events: Vec::new(),
    };
    let opts = LaunchOptions {
        cwd: PathBuf::from("C:/probe-cwd"),
        approval: ApprovalMode::ReadOnly,
        ..LaunchOptions::default()
    };
    run.write(codec.start(&opts));
    let mut prompted = false;
    for (dir, line) in entries(recording) {
        if dir != "from_agent" {
            continue;
        }
        let decoded = codec.decode(&line.to_string());
        run.write(decoded.replies);
        for event in decoded.events {
            if let Event::PermissionRequest(request) = &event {
                let lines = codec
                    .respond_permission(&request.request_id, &Decision::Deny { message: None })
                    .expect("request is pending");
                run.write(lines);
            }
            run.events.push(event);
        }
        if !prompted && codec.ready() {
            prompted = true;
            run.write(codec.prompt(prompt).expect("ready codec accepts a prompt"));
        }
    }
    assert!(prompted, "codec never became ready");
    run
}

/// Method plus the key fields that must match the recording. Replies to server requests have no
/// method and are compared as `response`; their decision is checked separately.
fn signature(v: &Value) -> String {
    match v["method"].as_str() {
        Some("initialize") | Some("initialized") => v["method"].as_str().unwrap().to_owned(),
        Some("thread/start") => format!(
            "thread/start:{}:{}:{}",
            v.pointer("/params/cwd")
                .and_then(Value::as_str)
                .unwrap_or(""),
            v.pointer("/params/sandbox")
                .and_then(Value::as_str)
                .unwrap_or(""),
            v.pointer("/params/approvalPolicy")
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
        Some("turn/start") => format!(
            "turn/start:{}",
            v.pointer("/params/input/0/text")
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
        Some(other) => format!("unexpected method {other}"),
        None => "response".to_owned(),
    }
}

fn assert_matches_recording(run: &Run, recording: &str) {
    let ours: Vec<String> = run.written.iter().map(signature).collect();
    let theirs: Vec<String> = recorded_writes(recording).iter().map(signature).collect();
    assert_eq!(ours, theirs);
}

fn assert_no_unknown(events: &[Event]) {
    let unknown: Vec<&Event> = events
        .iter()
        .filter(|e| matches!(e, Event::Unknown { .. }))
        .collect();
    assert!(unknown.is_empty(), "unmapped events: {unknown:?}");
}

fn count(events: &[Event], pick: fn(&Event) -> bool) -> usize {
    events.iter().filter(|e| pick(e)).count()
}

#[test]
fn live_text_replays_to_completed_turn_with_usage_and_notices() {
    let mut codec = CodexCodec::new();
    let run = replay(&mut codec, LIVE_TEXT, RECORDED_PROMPT);
    assert_matches_recording(&run, LIVE_TEXT);
    assert_no_unknown(&run.events);
    assert_eq!(
        count(&run.events, |e| matches!(e, Event::SessionStarted { .. })),
        1
    );
    // configWarning plus two warning notifications; the userMessage items and the MCP startup
    // meters are skipped.
    assert_eq!(count(&run.events, |e| matches!(e, Event::Notice { .. })), 3);
    assert!(run.events.contains(&Event::AssistantText {
        item_id: Some("msg_00920b37e1a617e8016b045106bb9887d0b0b6d8459f861974".into()),
        text: "READY".into(),
        delta: false,
    }));
    // inputTokens already includes cachedInputTokens (totalTokens = inputTokens + outputTokens).
    assert_eq!(
        run.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: Some("01a208dc-6f0c-73f1-8fad-4ea8741d1850".into()),
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(34107),
                output_tokens: Some(5),
                cost_usd: None,
            }),
        })
    );
    assert!(!codec.turn_running());
}

#[test]
fn write_denied_offers_only_the_available_decisions() {
    let mut codec = CodexCodec::new();
    let run = replay(&mut codec, LIVE_WRITE_DENIED, WRITE_PROMPT);
    assert_matches_recording(&run, LIVE_WRITE_DENIED);
    assert_no_unknown(&run.events);
    assert_eq!(
        count(&run.events, |e| matches!(e, Event::SessionStarted { .. })),
        1
    );

    let requests: Vec<&PermissionRequest> = run
        .events
        .iter()
        .filter_map(|e| match e {
            Event::PermissionRequest(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 1, "{requests:?}");
    let request = requests[0];
    assert_eq!(request.tool, "commandExecution");
    let options: Vec<(&str, PermissionKind)> = request
        .options
        .iter()
        .map(|o| (o.id.as_str(), o.kind))
        .collect();
    assert_eq!(
        options,
        vec![
            ("accept", PermissionKind::AllowOnce),
            ("acceptWithExecpolicyAmendment", PermissionKind::AllowAlways),
            ("cancel", PermissionKind::RejectOnce),
        ]
    );

    // The request did not offer `decline`, yet the recorded `decline` was accepted and the turn
    // went on to complete. Deny sends `decline` so the turn keeps running.
    let reply = run
        .written
        .iter()
        .find(|v| signature(v) == "response")
        .expect("approval reply");
    assert_eq!(reply["result"]["decision"], "decline");

    // The caller answered the request, so the later serverRequest/resolved has nothing to end.
    assert_eq!(
        count(&run.events, |e| matches!(
            e,
            Event::PermissionResolved { .. }
        )),
        0
    );
    assert_eq!(
        run.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: Some("01a208dc-8706-7271-8e79-804750feda37".into()),
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(68465),
                output_tokens: Some(230),
                cost_usd: None,
            }),
        })
    );
    assert!(run.events.iter().any(|e| matches!(
        e,
        Event::ToolResult {
            status: ToolStatus::Declined,
            ..
        }
    )));
}
