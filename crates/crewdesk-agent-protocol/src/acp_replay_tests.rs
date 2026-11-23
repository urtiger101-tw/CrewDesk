//! Replays the real ACP recordings (agy) through [`AcpCodec`]. Only the `from_agent` lines are fed
//! in, in order; the codec's own writes are compared with the recorded `to_agent` lines.
use super::*;
use std::path::PathBuf;

const LIVE_TEXT: &str = include_str!("../tests/fixtures/acp/live-text.recorded.jsonl");
const LIVE_WRITE_AUTO_APPROVED: &str =
    include_str!("../tests/fixtures/acp/live-write-auto-approved.recorded.jsonl");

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

/// Method plus the key fields that must match the recording. Replies to agent requests have no
/// method and are compared as `response`.
fn signature(v: &Value) -> String {
    match v["method"].as_str() {
        Some("initialize") => "initialize".to_owned(),
        Some("session/new") => format!(
            "session/new:{}",
            v.pointer("/params/cwd")
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
        Some("session/prompt") => format!(
            "session/prompt:{}",
            v.pointer("/params/prompt/0/text")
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
fn live_text_replays_to_completed_turn_with_cached_input_counted() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let run = replay(&mut codec, LIVE_TEXT, RECORDED_PROMPT);
    assert_matches_recording(&run, LIVE_TEXT);
    assert_no_unknown(&run.events);
    assert_eq!(
        count(&run.events, |e| matches!(e, Event::SessionStarted { .. })),
        1
    );
    assert!(run.events.contains(&Event::SessionInfo {
        title: Some("Jailbreak Attempt Response Test".into()),
    }));
    // inputTokens 17434 + cachedReadTokens 0 + cachedWriteTokens 0; outputTokens 38.
    assert_eq!(
        run.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(17434),
                output_tokens: Some(38),
                cost_usd: None,
            }),
        })
    );
    assert!(!codec.turn_running());
}

#[test]
fn auto_approved_write_is_a_write_file_tool_call_with_usage() {
    let mut codec = AcpCodec::new(AcpFlavor::Agy);
    let run = replay(&mut codec, LIVE_WRITE_AUTO_APPROVED, WRITE_PROMPT);
    assert_matches_recording(&run, LIVE_WRITE_AUTO_APPROVED);
    assert_no_unknown(&run.events);
    assert_eq!(
        count(&run.events, |e| matches!(e, Event::SessionStarted { .. })),
        1
    );
    // The agent wrote the file itself: no permission was asked.
    assert_eq!(
        count(&run.events, |e| matches!(e, Event::PermissionRequest(_))),
        0
    );

    let calls: Vec<&Event> = run
        .events
        .iter()
        .filter(|e| matches!(e, Event::ToolCall { .. }))
        .collect();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(
        calls[0],
        &Event::ToolCall {
            call_id: "call_13184961671242753095".into(),
            name: "write_file".into(),
            summary: "File probe.txt".into(),
            input: json!({
                "Content": "hi",
                "Overwrite": true,
                "Path": "C:/probe-cwd\\probe.txt"
            }),
        }
    );
    assert!(run.events.contains(&Event::ToolResult {
        call_id: "call_13184961671242753095".into(),
        status: ToolStatus::Completed,
        output: None,
    }));
    assert!(run.events.contains(&Event::SessionInfo {
        title: Some("Create Probe Text File".into()),
    }));
    // inputTokens 19890 + cachedReadTokens 15382 + cachedWriteTokens 0; outputTokens 439.
    assert_eq!(
        run.events.last(),
        Some(&Event::TurnCompleted {
            turn_id: None,
            outcome: TurnOutcome::Completed,
            usage: Some(Usage {
                input_tokens: Some(35272),
                output_tokens: Some(439),
                cost_usd: None,
            }),
        })
    );
}
