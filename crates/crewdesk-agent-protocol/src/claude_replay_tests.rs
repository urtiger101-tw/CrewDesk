//! Replays the real Claude recordings through [`ClaudeCodec`]. Only the `from_agent` lines are fed
//! in, in order; the codec's own writes are compared with the recorded `to_agent` lines.
use super::*;
use serde_json::Value;

const LIVE_TEXT: &str = include_str!("../tests/fixtures/claude/live-text.recorded.jsonl");
const LIVE_WRITE_DENIED: &str =
    include_str!("../tests/fixtures/claude/live-write-denied.recorded.jsonl");

const RECORDED_PROMPT: &str =
    "Reply with exactly the word READY and nothing else. Do not use any tools.";
const WRITE_PROMPT: &str = "Create a file named probe.txt in the current directory containing the text hi. Use your file or shell tool to do it, then say DONE.";

/// Every `{"dir","line"}` entry of a recording, parsed.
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

/// Feed the recording's `from_agent` lines to `codec`. Sends the prompt once the codec is ready
/// and denies every permission request.
fn replay(codec: &mut ClaudeCodec, recording: &str, prompt: &str) -> Run {
    let mut run = Run {
        written: Vec::new(),
        events: Vec::new(),
    };
    let opts = LaunchOptions {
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

impl Run {
    fn write(&mut self, lines: Vec<String>) {
        for line in lines {
            self.written
                .push(serde_json::from_str(&line).expect("codec wrote valid JSON"));
        }
    }
}

/// Method or type plus the key fields that must match the recording.
fn signature(v: &Value) -> String {
    match v["type"].as_str() {
        Some("control_request") => format!(
            "control_request:{}",
            v["request"]["subtype"].as_str().unwrap_or("")
        ),
        Some("control_response") => format!(
            "control_response:{}",
            v["response"]["response"]["behavior"].as_str().unwrap_or("")
        ),
        Some("user") => format!(
            "user:{}",
            v["message"]["content"][0]["text"].as_str().unwrap_or("")
        ),
        other => panic!("unexpected line type {other:?}: {v}"),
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

fn session_starts(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::SessionStarted { .. }))
        .count()
}

#[test]
fn live_text_replays_to_completed_turn_with_cached_input_counted() {
    let mut codec = ClaudeCodec::new();
    let run = replay(&mut codec, LIVE_TEXT, RECORDED_PROMPT);
    assert_matches_recording(&run, LIVE_TEXT);
    assert_no_unknown(&run.events);
    assert_eq!(session_starts(&run.events), 1);
    assert!(run.events.contains(&Event::AssistantText {
        item_id: Some("msg_011ChL35M5DhRs2Tn7QcQvQU".into()),
        text: "READY".into(),
        delta: false,
    }));
    // input 2 + cache_creation 19154 + cache_read 16190; output 111; cost from total_cost_usd.
    assert_eq!(
        run.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(35346),
                output_tokens: Some(111),
                cost_usd: Some(0.158698),
            }),
        })
    );
    assert!(!codec.turn_running());
}

#[test]
fn write_denied_asks_once_for_exit_plan_mode_with_deny_only() {
    let mut codec = ClaudeCodec::new();
    let run = replay(&mut codec, LIVE_WRITE_DENIED, WRITE_PROMPT);
    assert_matches_recording(&run, LIVE_WRITE_DENIED);
    assert_no_unknown(&run.events);
    assert_eq!(session_starts(&run.events), 1);

    let requests: Vec<&PermissionRequest> = run
        .events
        .iter()
        .filter_map(|e| match e {
            Event::PermissionRequest(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].tool, "ExitPlanMode");
    assert!(!requests[0].options.is_empty());
    assert!(
        requests[0]
            .options
            .iter()
            .all(|o| o.kind == PermissionKind::RejectOnce),
        "{:?}",
        requests[0].options
    );

    // Denied, then the turn ends normally; the reply is the recorded deny shape.
    assert!(
        run.written
            .iter()
            .any(|v| signature(v) == "control_response:deny")
    );
    // input 6 + cache_creation 24279 + cache_read 95943; output 763; cost from total_cost_usd.
    assert_eq!(
        run.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(120228),
                output_tokens: Some(763),
                cost_usd: Some(0.2287046),
            }),
        })
    );
}
