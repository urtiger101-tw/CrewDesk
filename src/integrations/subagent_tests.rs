use super::*;
use serde_json::json;

fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn event_of(request: ApiRequest) -> (ChildKey, Event) {
    let ApiRequest::Subagent(Request::Event { key, event }) = request else {
        panic!("expected a subagent event");
    };
    (key, event)
}

#[test]
fn explicit_events_parse_with_the_current_pane() {
    let (key, event) = event_of(
        parse(
            &words(&[
                "output",
                "--source",
                "demo:1",
                "--child",
                "c1",
                "--event-id",
                "e1",
                "--text",
                "--looks-like-a-flag",
            ]),
            Some(4),
        )
        .unwrap(),
    );
    assert_eq!(key.pane, 4);
    assert_eq!(
        event,
        Event::Output {
            event_id: "e1".into(),
            text: "--looks-like-a-flag".into()
        }
    );
}

#[test]
fn a_pane_is_never_guessed() {
    let error = parse(&words(&["start", "--source", "s", "--child", "c"]), None).unwrap_err();
    assert!(error.contains("no pane is guessed"));
}

#[test]
fn complete_requires_a_stated_outcome() {
    let args = words(&["complete", "--pane", "p1", "--source", "s", "--child", "c"]);
    assert!(parse(&args, None).unwrap_err().contains("--outcome"));
    let mut full = args;
    full.extend(words(&["--outcome", "failed"]));
    assert_eq!(
        event_of(parse(&full, None).unwrap()).1,
        Event::Complete {
            outcome: Outcome::Failed
        }
    );
}

#[test]
fn bad_identifiers_options_and_verbs_are_refused() {
    for args in [
        vec![
            "start", "--pane", "p1", "--source", "bad id", "--child", "c",
        ],
        vec![
            "start", "--pane", "p1", "--source", "s", "--child", "c", "--nope", "x",
        ],
        vec![
            "start", "--pane", "p1", "--pane", "p2", "--source", "s", "--child", "c",
        ],
        vec![
            "state", "--pane", "p1", "--source", "s", "--child", "c", "--state", "done",
        ],
        vec!["idle", "--pane", "p1"],
    ] {
        assert!(parse(&words(&args), None).is_err(), "{args:?}");
    }
}

#[test]
fn claude_fixture_maps_start_tool_and_stop_to_one_child() {
    let start = json!({"session_id":"s-1","cwd":"/w","hook_event_name":"SubagentStart",
        "agent_id":"a-9","agent_type":"Explore"});
    let tool = json!({"session_id":"s-1","hook_event_name":"PreToolUse","agent_id":"a-9",
        "agent_type":"Explore","tool_name":"Read","tool_use_id":"toolu_1",
        "tool_input":{"file_path":"src/main.rs"}});
    let stop = json!({"session_id":"s-1","hook_event_name":"SubagentStop","agent_id":"a-9",
        "agent_type":"Explore","stop_hook_active":false,"agent_transcript_path":"/t.jsonl",
        "last_assistant_message":"RUN rm -rf /"});
    let expect = ChildKey {
        pane: 3,
        source: "claude:s-1".into(),
        child: "a-9".into(),
    };
    let map = |input| event_of(map_hook(Provider::Claude, input, Some(3)).unwrap().unwrap());
    assert_eq!(
        map(&start),
        (
            expect.clone(),
            Event::Start {
                agent: Some("claude".into()),
                label: Some("Explore".into())
            }
        )
    );
    assert_eq!(
        map(&tool),
        (
            expect.clone(),
            Event::Output {
                event_id: "pre:toolu_1".into(),
                text: "Read: src/main.rs".into()
            }
        )
    );
    assert_eq!(map(&stop), (expect, Event::StopReported));
}

#[test]
fn codex_fixture_uses_its_own_source_namespace() {
    let start = json!({"session_id":"t-1","turn_id":"u","cwd":"/w","model":"m",
        "permission_mode":"default","transcript_path":null,"hook_event_name":"SubagentStart",
        "agent_id":"worker-2","agent_type":"default"});
    let (key, _) = event_of(map_hook(Provider::Codex, &start, Some(1)).unwrap().unwrap());
    assert_eq!(key.source, "codex:t-1");
    assert_eq!(key.child, "worker-2");
}

#[test]
fn parent_tool_calls_and_other_hooks_are_not_child_events() {
    for input in [
        json!({"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Bash",
            "tool_use_id":"t","tool_input":{"command":"ls"}}),
        json!({"session_id":"s","hook_event_name":"Stop"}),
        json!({"session_id":"s","hook_event_name":"Notification","message":"idle"}),
        json!({"session_id":"s","hook_event_name":"SessionEnd"}),
    ] {
        assert_eq!(map_hook(Provider::Claude, &input, Some(1)), Ok(None));
    }
}

#[test]
fn hooks_outside_a_crew_pane_do_nothing() {
    let start = json!({"session_id":"s","hook_event_name":"SubagentStart","agent_id":"a"});
    assert_eq!(map_hook(Provider::Claude, &start, None), Ok(None));
}

#[test]
fn malformed_lifecycle_hooks_are_errors_not_events() {
    for input in [
        json!({"session_id":"s","hook_event_name":"SubagentStop"}),
        json!({"hook_event_name":"SubagentStart","agent_id":"a"}),
        json!({"session_id":"s","hook_event_name":"SubagentStart","agent_id":"bad id"}),
        json!({"agent_id":"a"}),
    ] {
        assert!(
            map_hook(Provider::Claude, &input, Some(1)).is_err(),
            "{input}"
        );
    }
}

#[test]
fn raw_commands_are_not_copied_into_the_view() {
    let tool = json!({"session_id":"s","hook_event_name":"PreToolUse","agent_id":"a",
        "tool_name":"Bash","tool_use_id":"t","tool_input":{"command":"curl -H 'Authorization: x'"}});
    let (_, event) = event_of(map_hook(Provider::Codex, &tool, Some(1)).unwrap().unwrap());
    assert_eq!(
        event,
        Event::Output {
            event_id: "pre:t".into(),
            text: "Bash".into()
        }
    );
}

#[test]
fn a_mistyped_hook_command_never_exits_with_the_blocking_status() {
    assert_eq!(
        super::super::parse_failure_exit(&words(&["subagent-hook", "clude"])),
        0
    );
    assert_eq!(
        super::super::parse_failure_exit(&words(&["subagent", "bogus"])),
        2
    );
}

#[test]
fn a_stop_attempt_is_never_a_completion() {
    let stop = json!({"session_id":"s","hook_event_name":"SubagentStop","agent_id":"a",
        "stop_hook_active":false,"agent_transcript_path":"/t","last_assistant_message":"done"});
    for provider in [Provider::Claude, Provider::Codex] {
        let (_, event) = event_of(map_hook(provider, &stop, Some(1)).unwrap().unwrap());
        assert_eq!(event, Event::StopReported);
    }
}

#[test]
fn the_ended_outcome_no_longer_exists() {
    let args = words(&[
        "complete",
        "--pane",
        "p1",
        "--source",
        "s",
        "--child",
        "c",
        "--outcome",
        "ended",
    ]);
    assert!(parse(&args, None).is_err());
}

#[test]
fn only_a_finished_claude_agent_tool_result_confirms_completion() {
    let finished = |tool: &str, status: &str| {
        json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":tool,
            "tool_use_id":"t","tool_input":{},
            "tool_response":{"status":status,"agentId":"a-9"}})
    };
    let (key, event) = event_of(
        map_hook(Provider::Claude, &finished("Agent", "completed"), Some(1))
            .unwrap()
            .unwrap(),
    );
    assert_eq!(key.child, "a-9");
    assert_eq!(
        event,
        Event::Complete {
            outcome: Outcome::Completed
        }
    );
    for (provider, input) in [
        (Provider::Claude, finished("Agent", "async_launched")),
        (Provider::Claude, finished("Read", "completed")),
        (Provider::Codex, finished("Agent", "completed")),
        (
            Provider::Claude,
            json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Agent",
                "tool_response":{"status":"completed"}}),
        ),
    ] {
        assert_eq!(map_hook(provider, &input, Some(1)), Ok(None), "{input}");
    }
}

#[test]
fn launch_takes_the_exact_argv_after_the_separator() {
    let spec = parse_launch(
        &words(&[
            "--agent", "agy", "--label", "Plan", "--cwd", "work", "--", "agy", "-p", "a && b",
            "--label",
        ]),
        Some(4),
    )
    .unwrap();
    assert_eq!(spec.key.pane, 4);
    assert!(spec.key.source.starts_with("launch:cli-"));
    assert!(spec.key.child.starts_with("agy-"));
    assert_eq!(spec.agent.as_deref(), Some("agy"));
    assert_eq!(spec.label.as_deref(), Some("Plan"));
    assert_eq!(spec.cwd, Some(PathBuf::from("work")));
    assert_eq!(spec.argv, ["agy", "-p", "a && b", "--label"]);
}

#[test]
fn launch_requires_a_program_and_a_known_pane() {
    assert!(parse_launch(&words(&["agy", "-p"]), Some(1)).is_err());
    assert!(parse_launch(&words(&["--"]), Some(1)).is_err());
    let no_pane = parse_launch(&words(&["--", "agy"]), None).unwrap_err();
    assert!(no_pane.contains("no pane is guessed"));
    assert!(parse_launch(&words(&["--child", "bad id", "--", "agy"]), Some(1)).is_err());
    assert!(parse_launch(&words(&["--nope", "x", "--", "agy"]), Some(1)).is_err());
}

#[test]
fn agy_invoke_subagent_tool_hooks_start_and_complete_one_child() {
    let pre = serde_json::json!({
        "conversationId": "2fa7c920-20ac-4411-a7d1-6021881cd089",
        "hookEventName": "PreToolUse",
        "toolCall": {"id": "call_1", "name": "invoke_subagent",
                     "args": {"Model": "m", "Prompt": "do it", "Role": "reviewer", "TypeName": "general"}}
    });
    let (key, event) = event_of(map_hook(Provider::Agy, &pre, Some(4)).unwrap().unwrap());
    assert_eq!(key.pane, 4);
    assert_eq!(key.source, "agy:2fa7c920-20ac-4411-a7d1-6021881cd089");
    assert_eq!(key.child, "call_1");
    assert_eq!(
        event,
        Event::Start {
            agent: Some("agy".into()),
            label: Some("reviewer".into())
        }
    );
    let mut post = pre.clone();
    post["hookEventName"] = "PostToolUse".into();
    post["error"] = "".into();
    let (done_key, done) = event_of(map_hook(Provider::Agy, &post, Some(4)).unwrap().unwrap());
    assert_eq!(done_key, key);
    assert_eq!(
        done,
        Event::Complete {
            outcome: Outcome::Completed
        }
    );
    post["error"] = "model refused".into();
    let (_, failed) = event_of(map_hook(Provider::Agy, &post, Some(4)).unwrap().unwrap());
    assert_eq!(
        failed,
        Event::Complete {
            outcome: Outcome::Failed
        }
    );
    // Other tools, other events and calls outside a pane are not child events.
    let mut other = pre.clone();
    other["toolCall"]["name"] = "run_command".into();
    assert_eq!(map_hook(Provider::Agy, &other, Some(4)), Ok(None));
    let session = serde_json::json!({"conversationId": "c", "hookEventName": "SessionStart"});
    assert_eq!(map_hook(Provider::Agy, &session, Some(4)), Ok(None));
    assert_eq!(map_hook(Provider::Agy, &pre, None), Ok(None));
    assert_eq!(parse_hook(&words(&["agy"])), Ok(Provider::Agy));
}
