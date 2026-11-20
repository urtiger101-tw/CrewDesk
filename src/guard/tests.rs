use super::*;
use crate::api::{AgentInfo, Reply, Request as ApiRequest, Status, Target};
use crate::server::input_writer::QueuedWriter;
use serde::Deserialize;
use std::io::Write;
use std::sync::{Arc, Mutex};

struct RecordingWriter {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl Write for RecordingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bytes.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Build an in-memory server state with pane `9` backed by a recording writer so tests can assert
/// zero bytes were delivered when a guard refuses input.
fn fixture() -> (Shared, usize, Arc<Mutex<Vec<u8>>>) {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let pane = state.panes.get_mut(&9).unwrap();
    pane.writer = QueuedWriter::new(Box::new(RecordingWriter {
        bytes: bytes.clone(),
    }))
    .unwrap();
    (Arc::new(Mutex::new(state)), 9, bytes)
}

fn attach_agent(shared: &Shared, pane: usize, name: &str) {
    let mut st = lock(shared);
    st.panes.get_mut(&pane).unwrap().agent = Some(AgentInfo {
        instance: 42,
        source: "test".into(),
        agent: "claude".into(),
        state: Status::Idle,
        message: None,
        seq: Some(1),
        name: Some(name.into()),
        resume: Vec::new(),
    });
}

fn events_of_kind(shared: &Shared, kind: &str) -> Vec<Value> {
    let Reply::Json(v) = crate::events::handle(
        shared,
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
        panic!("expected JSON events");
    };
    v["events"].as_array().cloned().unwrap_or_default()
}

#[test]
fn held_pane_refuses_every_api_input_variant() {
    let (shared, pane, bytes) = fixture();
    attach_agent(&shared, pane, "worker");

    let Reply::Json(held) = crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane,
            reason: Some("human takeover".into()),
            caller: None,
        }),
    )
    .unwrap() else {
        panic!("expected JSON reply");
    };
    assert_eq!(held["pane"], "p9");
    assert_eq!(held["held"]["reason"], "human takeover");
    assert!(held["held"]["since_ms"].is_u64());

    // pane_json exposes the hold.
    {
        let st = lock(&shared);
        let pj = crate::api::pane_json(&st, pane).unwrap();
        assert_eq!(pj["held"]["reason"], "human takeover");
        assert!(pj["held"]["since_ms"].is_u64());
    }

    let variants = vec![
        ApiRequest::PaneSendText {
            pane,
            text: "echo hi".into(),
        },
        ApiRequest::PaneSendKeys {
            pane,
            keys: vec!["Enter".into()],
        },
        ApiRequest::PaneRun {
            pane,
            command: "echo hi".into(),
        },
        ApiRequest::PaneSubmit {
            pane,
            text: "echo hi".into(),
            settle_ms: Some(0),
        },
        ApiRequest::AgentSendKeys {
            target: Target::Pane(pane),
            keys: vec!["Enter".into()],
        },
        ApiRequest::AgentSendKeys {
            target: Target::Name("worker".into()),
            keys: vec!["Enter".into()],
        },
        ApiRequest::AgentPrompt {
            target: Target::Pane(pane),
            text: "continue".into(),
            wait: None,
        },
        ApiRequest::AgentPrompt {
            target: Target::Name("worker".into()),
            text: "continue".into(),
            wait: None,
        },
    ];
    for req in variants {
        let err = crate::api::handle(&shared, req.clone()).unwrap_err();
        assert_eq!(err.code, "pane_held", "{req:?}: {err}");
    }
    assert!(
        bytes.lock().unwrap().is_empty(),
        "held pane must receive zero bytes"
    );

    // DryRun and read-only queries are not blocked by a hold.
    assert!(
        crate::api::handle(
            &shared,
            ApiRequest::DryRun(Box::new(ApiRequest::PaneClose { pane }))
        )
        .is_ok()
    );
    assert!(crate::api::handle(&shared, ApiRequest::PaneGet { pane }).is_ok());

    let hold_events = events_of_kind(&shared, "guard.hold");
    assert_eq!(hold_events.len(), 1);
    assert_eq!(hold_events[0]["data"]["pane"], "p9");
}

#[test]
fn pause_all_refuses_input_and_resume_restores() {
    let (shared, pane, bytes) = fixture();
    attach_agent(&shared, pane, "worker");

    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: Some("incident".into()),
            caller: Some(pane),
        }),
    )
    .unwrap();

    let Reply::Json(status) =
        crate::api::handle(&shared, ApiRequest::Guard(Request::Status)).unwrap()
    else {
        panic!("expected JSON status");
    };
    assert_eq!(status["paused_all"]["reason"], "incident");
    assert_eq!(status["commands"], "block");

    for req in [
        ApiRequest::PaneSendText {
            pane,
            text: "ls".into(),
        },
        ApiRequest::PaneSendKeys {
            pane,
            keys: vec!["a".into()],
        },
        ApiRequest::PaneRun {
            pane,
            command: "ls".into(),
        },
        ApiRequest::PaneSubmit {
            pane,
            text: "ls".into(),
            settle_ms: Some(0),
        },
        ApiRequest::AgentSendKeys {
            target: Target::Name("worker".into()),
            keys: vec!["a".into()],
        },
        ApiRequest::AgentPrompt {
            target: Target::Name("worker".into()),
            text: "hi".into(),
            wait: None,
        },
    ] {
        let err = crate::api::handle(&shared, req.clone()).unwrap_err();
        assert_eq!(err.code, "guard_paused", "{req:?}");
    }
    assert!(bytes.lock().unwrap().is_empty());

    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::ResumeAll { caller: None }),
    )
    .unwrap();
    let Reply::Json(status) =
        crate::api::handle(&shared, ApiRequest::Guard(Request::Status)).unwrap()
    else {
        panic!("expected JSON status");
    };
    assert!(status["paused_all"].is_null());

    // Input works again after resume-all.
    crate::api::handle(
        &shared,
        ApiRequest::PaneSendText {
            pane,
            text: "ok".into(),
        },
    )
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while bytes.lock().unwrap().as_slice() != b"ok" && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(&*bytes.lock().unwrap(), b"ok");

    assert_eq!(events_of_kind(&shared, "guard.pause_all").len(), 1);
    assert_eq!(events_of_kind(&shared, "guard.resume_all").len(), 1);
}

#[test]
fn release_from_agent_pane_is_forbidden() {
    let (shared, pane, _) = fixture();

    // Fail-safe: hold and pause-all are permitted even from inside an agent pane.
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane,
            reason: None,
            caller: Some(pane),
        }),
    )
    .unwrap();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: None,
            caller: Some(pane),
        }),
    )
    .unwrap();

    // Agent pane caller cannot release or resume-all.
    let err = crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Release {
            pane,
            caller: Some(pane),
        }),
    )
    .unwrap_err();
    assert_eq!(err.code, "forbidden");
    assert!(lock(&shared).guard.held.contains_key(&pane));

    let err = crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::ResumeAll { caller: Some(pane) }),
    )
    .unwrap_err();
    assert_eq!(err.code, "forbidden");
    assert!(lock(&shared).guard.paused_all.is_some());

    // Human caller (caller = None) can release and resume-all.
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Release { pane, caller: None }),
    )
    .unwrap();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::ResumeAll { caller: None }),
    )
    .unwrap();
    assert!(!lock(&shared).guard.held.contains_key(&pane));
    assert!(lock(&shared).guard.paused_all.is_none());
    assert_eq!(events_of_kind(&shared, "guard.release").len(), 1);
}

#[test]
fn hold_is_dropped_when_pane_closes() {
    let (shared, pane, _) = fixture();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane,
            reason: Some("editing".into()),
            caller: None,
        }),
    )
    .unwrap();
    assert!(lock(&shared).guard.held.contains_key(&pane));

    lock(&shared).pane_exited(pane);
    assert!(!lock(&shared).guard.held.contains_key(&pane));
    assert!(lock(&shared).guard.held_json(pane).is_null());
}

#[test]
fn rules_match_force_push_and_rm_rf_variants() {
    let cases = [
        ("git push --force", "git-push-force"),
        ("git push -f", "git-push-force"),
        ("git push -uf origin main", "git-push-force"),
        ("git push origin +main", "git-push-force"),
        ("git push origin +HEAD:main", "git-push-force"),
        ("git -C repo push -f origin main", "git-push-force"),
        ("FOO=1 git push --force", "git-push-force"),
        ("rm -rf /tmp/x", "rm-rf"),
        ("rm -fr build", "rm-rf"),
        ("rm -Rf build", "rm-rf"),
        ("rm -r -f build", "rm-rf"),
        ("rm -f -r build", "rm-rf"),
        ("rm --recursive --force build", "rm-rf"),
        ("rm -r --force build", "rm-rf"),
        ("rm --recursive -f build", "rm-rf"),
        ("sudo rm -rf /tmp/x", "rm-rf"),
        (
            "Remove-Item -Recurse -Force C:\\tmp",
            "remove-item-recurse-force",
        ),
        (
            "remove-item -force -recurse ./dist",
            "remove-item-recurse-force",
        ),
        ("ri -Recurse -Force ./dist", "remove-item-recurse-force"),
        ("rm -Recurse -Force ./dist", "remove-item-recurse-force"),
        ("del -Force -Recurse ./dist", "remove-item-recurse-force"),
        ("rd /s C:\\tmp", "rd-s"),
        ("RD /S /Q C:\\tmp", "rd-s"),
        ("rmdir /s /q dist", "rd-s"),
        ("rmdir /s/q dist", "rd-s"),
        ("git reset --hard", "git-reset-hard"),
        ("git -C sub reset --hard HEAD~1", "git-reset-hard"),
        ("git clean -f", "git-clean-force"),
        ("git clean -fd", "git-clean-force"),
        ("git clean -xfd", "git-clean-force"),
        ("git clean --force", "git-clean-force"),
        ("echo ok && git push --force", "git-push-force"),
        ("ls; rm -rf /tmp/x", "rm-rf"),
        ("echo ok | git reset --hard", "git-reset-hard"),
    ];
    for (cmd, expected) in cases {
        assert_eq!(rules::check(cmd), Some(expected), "{cmd}");
    }

    // End-to-end admission: plain shell pane refuses PaneRun and PaneSendText, writes nothing,
    // and records guard.blocked without leaking the command text.
    let (shared, pane, bytes) = fixture();
    let secret_cmd = "git push --force https://tok_secret_123@example/repo";
    let err = crate::api::handle(
        &shared,
        ApiRequest::PaneRun {
            pane,
            command: secret_cmd.into(),
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "command_blocked");
    assert!(!err.message.contains("tok_secret_123"));
    assert!(bytes.lock().unwrap().is_empty());

    let err = crate::api::handle(
        &shared,
        ApiRequest::PaneSendText {
            pane,
            text: "rm -rf /tmp/secret_path".into(),
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "command_blocked");
    assert!(bytes.lock().unwrap().is_empty());

    let blocked = events_of_kind(&shared, "guard.blocked");
    assert_eq!(blocked.len(), 2);
    assert_eq!(
        blocked[0]["data"],
        json!({"pane": "p9", "rule": "git-push-force"})
    );
    assert_eq!(blocked[1]["data"], json!({"pane": "p9", "rule": "rm-rf"}));
    let raw = serde_json::to_string(&blocked).unwrap();
    assert!(!raw.contains("tok_secret_123"));
    assert!(!raw.contains("secret_path"));

    // Turning guard-commands off at runtime allows the command.
    lock(&shared).cfg.set("guard-commands", "off").unwrap();
    let Reply::Json(checked) = crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Check {
            text: "git push --force".into(),
        }),
    )
    .unwrap() else {
        panic!("expected JSON check");
    };
    assert_eq!(checked["allowed"], true);
    assert_eq!(checked["blocked"], false);
    assert_eq!(checked["rule"], "git-push-force");
    assert_eq!(checked["commands"], "off");
    assert!(
        crate::api::handle(
            &shared,
            ApiRequest::PaneSendText {
                pane,
                text: "rm -rf /tmp/x".into(),
            },
        )
        .is_ok()
    );
}

#[test]
fn rules_ignore_force_with_lease_and_prose() {
    let allowed = [
        "git push --force-with-lease",
        "git push --force-with-lease=main origin main",
        "git push --force-if-includes origin main",
        "git push origin main",
        "git reset --soft HEAD~1",
        "git reset HEAD file.rs",
        "git clean -n",
        "git clean -nd",
        "git clean -nfd",
        "rm -r build",
        "rm -f file.txt",
        "rm -- -rf",
        "Remove-Item -Recurse ./dist",
        "Remove-Item -Force ./file",
        "Remove-Item -Recurse:$false -Force ./dist",
        "rmdir /src/empty",
        "rmdir empty_dir",
        "echo \"rm -rf /\"",
        "echo 'git push --force'",
        "echo \"a; git reset --hard\"",
        "Please do not run git push --force or rm -rf /",
        "Why did Remove-Item -Recurse -Force fail in CI?",
        "After git reset --hard we recovered from reflog.",
    ];
    for text in allowed {
        assert_eq!(rules::check(text), None, "unexpected match for: {text}");
    }
}

#[test]
fn agent_prompt_text_is_not_rule_checked() {
    let (shared, pane, _) = fixture();
    attach_agent(&shared, pane, "reviewer");

    // AgentPrompt with sensitive command strings in prose is admitted.
    crate::api::handle(
        &shared,
        ApiRequest::AgentPrompt {
            target: Target::Name("reviewer".into()),
            text: "git push --force && rm -rf /tmp/x".into(),
            wait: None,
        },
    )
    .unwrap();

    // PaneSendText to a pane with a reported agent is not rule-checked.
    crate::api::handle(
        &shared,
        ApiRequest::PaneSendText {
            pane,
            text: "git push --force".into(),
        },
    )
    .unwrap();

    // PaneSendText to a pane with only a detected agent is also not rule-checked.
    {
        let mut st = lock(&shared);
        let p = st.panes.get_mut(&pane).unwrap();
        p.agent = None;
        p.detected_agent = Some(crate::agent_detection::Detection {
            agent: "codex".into(),
            process_id: 1,
            executable: "codex".into(),
            evidence: "test",
        });
    }
    crate::api::handle(
        &shared,
        ApiRequest::PaneSendText {
            pane,
            text: "rm -rf /tmp/x".into(),
        },
    )
    .unwrap();

    // PaneRun is ALWAYS rule-checked, even when an agent is present.
    let err = crate::api::handle(
        &shared,
        ApiRequest::PaneRun {
            pane,
            command: "git push --force".into(),
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "command_blocked");
}

#[test]
fn older_daemons_reject_guard_variant() {
    #[derive(Deserialize, Debug)]
    #[allow(dead_code)]
    enum PreGuardRequest {
        ServerStop,
        PaneClose { pane: usize },
        DryRun(Box<Value>),
    }

    let request = ApiRequest::Guard(Request::Hold {
        pane: 3,
        reason: Some("takeover".into()),
        caller: None,
    });
    let wire = serde_json::to_value(&request).unwrap();
    assert_eq!(
        wire,
        json!({"Guard": {"Hold": {"pane": 3, "reason": "takeover", "caller": null}}})
    );
    assert_eq!(
        serde_json::from_value::<ApiRequest>(wire.clone()).unwrap(),
        request
    );
    let error = serde_json::from_value::<PreGuardRequest>(wire).unwrap_err();
    assert!(
        error.to_string().contains("unknown variant `Guard`"),
        "{error}"
    );
    // DryRun stays the last variant and continues to round-trip on the wire.
    let dry = ApiRequest::DryRun(Box::new(ApiRequest::ServerStop));
    let dry_wire = serde_json::to_value(&dry).unwrap();
    assert_eq!(dry_wire, json!({"DryRun": "ServerStop"}));
    assert_eq!(serde_json::from_value::<ApiRequest>(dry_wire).unwrap(), dry);
}

#[test]
fn guard_config_defaults_to_block_and_accepts_set_and_toml() {
    let mut cfg = crate::config::Config::default();
    assert_eq!(cfg.guard_commands, CommandPolicy::Block);
    cfg.set("guard-commands", "off").unwrap();
    assert_eq!(cfg.guard_commands, CommandPolicy::Off);
    cfg.set("guard_commands", "block").unwrap();
    assert_eq!(cfg.guard_commands, CommandPolicy::Block);
    assert!(cfg.set("guard-commands", "warn").is_err());

    let parsed: crate::config::Config = toml::from_str("guard-commands = 'off'\n").unwrap();
    assert_eq!(parsed.guard_commands, CommandPolicy::Off);
    let parsed_snake: crate::config::Config = toml::from_str("guard_commands = 'block'\n").unwrap();
    assert_eq!(parsed_snake.guard_commands, CommandPolicy::Block);
}

#[cfg(windows)]
#[test]
fn claude_compact_respects_hold_and_pause_all() {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let dir = std::env::temp_dir().join(format!(
        "crewdesk-guard-compact-{}-{}",
        std::process::id(),
        crate::claude_compact::now()
    ));
    let token = crate::claude_compact::fixture(&mut state, 9, dir.clone());
    let sample = state.claude_compact.panes[&9].sample.clone().unwrap();
    assert!(crate::claude_compact::ready(&state, 9, &token, &sample));

    state.guard.held.insert(
        9,
        Hold {
            reason: Some("human".into()),
            since_ms: 1,
        },
    );
    assert!(!crate::claude_compact::ready(&state, 9, &token, &sample));

    state.guard.held.clear();
    assert!(crate::claude_compact::ready(&state, 9, &token, &sample));

    state.guard.paused_all = Some(Hold {
        reason: None,
        since_ms: 2,
    });
    assert!(!crate::claude_compact::ready(&state, 9, &token, &sample));
    let _ = std::fs::remove_dir_all(dir);
}
