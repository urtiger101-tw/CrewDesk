use super::*;
use crate::api::{AgentInfo, Reply, Request as ApiRequest, Status, Target};
use crate::server::State;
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

// ---------------------------------------------------------------------------
// Round 3b review fixes: write-time checks, resume admission, create commands and
// the legacy CLI `send-keys` path.
// ---------------------------------------------------------------------------

/// A state whose pane `9` has a restored agent with a saved resume argv, so `PaneResume` would
/// write if the guard did not refuse it.
fn resume_fixture() -> (Shared, Arc<Mutex<Vec<u8>>>) {
    let (shared, pane, bytes) = fixture();
    let mut st = lock(&shared);
    st.cfg.shell = Some("powershell.exe".into());
    let p = st.panes.get_mut(&pane).unwrap();
    p.copy = None;
    p.agent = Some(AgentInfo {
        instance: 42,
        source: crate::api::RESTORE_SOURCE.into(),
        agent: "claude".into(),
        state: Status::Idle,
        message: None,
        seq: None,
        name: None,
        resume: vec![
            "claude".into(),
            "--resume".into(),
            "safe-review-session".into(),
        ],
    });
    drop(st);
    (shared, bytes)
}

/// Wait until the recording writer's FIFO has drained, so the assertion sees the final bytes.
fn drain(shared: &Shared, pane: usize) {
    let receipt = lock(shared).panes[&pane].writer.submit(Vec::new()).unwrap();
    receipt
        .wait_timeout(std::time::Duration::from_secs(2))
        .unwrap();
}

#[test]
fn resume_must_respect_hold_and_pause_all() {
    for paused in [false, true] {
        let (shared, bytes) = resume_fixture();
        let guard_request = if paused {
            Request::PauseAll {
                reason: Some("incident".into()),
                caller: None,
            }
        } else {
            Request::Hold {
                pane: 9,
                reason: Some("human takeover".into()),
                caller: None,
            }
        };
        crate::api::handle(&shared, ApiRequest::Guard(guard_request)).unwrap();
        let error = crate::api::handle(&shared, ApiRequest::PaneResume { pane: 9 }).unwrap_err();
        drain(&shared, 9);
        let expected = if paused { "guard_paused" } else { "pane_held" };
        assert_eq!(error.code, expected, "paused={paused}: {error}");
        assert!(
            bytes.lock().unwrap().is_empty(),
            "paused={paused}: resume wrote {:?}",
            String::from_utf8_lossy(&bytes.lock().unwrap())
        );
        // The duplicate guard is untouched, so a later legal resume still works.
        assert!(!lock(&shared).panes[&9].resume_requested);
    }
}

/// Run `request` on a worker thread, block until its first write lands, then hold the pane.
/// Returns the request's reply and the bytes the writer received, in FIFO order.
fn hold_between_paste_and_enter(request: ApiRequest) -> (crate::api::ApiResult, Vec<u8>) {
    let (shared, bytes) = resume_fixture();
    // Drop the restored agent so AgentPrompt/PaneRun take the paths this test exercises.
    {
        let mut st = lock(&shared);
        let p = st.panes.get_mut(&9).unwrap();
        p.agent = Some(AgentInfo {
            instance: 42,
            source: "test".into(),
            agent: "claude".into(),
            state: Status::Idle,
            message: None,
            seq: None,
            name: Some("worker".into()),
            resume: Vec::new(),
        });
    }
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || crate::api::handle(&worker_shared, request));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while bytes.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "paste not observed");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane: 9,
            reason: Some("human takeover".into()),
            caller: None,
        }),
    )
    .unwrap();
    let reply = worker.join().unwrap();
    drain(&shared, 9);
    let actual = bytes.lock().unwrap().clone();
    (reply, actual)
}

#[test]
fn hold_between_paste_and_enter_must_stop_enter() {
    // `AgentPrompt`: paste, wait 150 ms without the lock, then Enter.
    let (reply, actual) = hold_between_paste_and_enter(ApiRequest::AgentPrompt {
        target: Target::Name("worker".into()),
        text: "echo review".into(),
        wait: None,
    });
    assert_eq!(
        reply.unwrap_err().code,
        "pane_held",
        "AgentPrompt must report the hold"
    );
    assert_eq!(&actual, b"echo review", "no Enter after the hold returned");

    // `PaneRun`: paste, wait, then Enter.
    let (reply, actual) = hold_between_paste_and_enter(ApiRequest::PaneRun {
        pane: 9,
        command: "echo review".into(),
    });
    assert_eq!(
        reply.unwrap_err().code,
        "pane_held",
        "PaneRun must report the hold"
    );
    assert_eq!(&actual, b"echo review", "no Enter after the hold returned");
}

#[test]
fn pause_all_between_paste_and_enter_must_stop_enter() {
    let (shared, bytes) = resume_fixture();
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || {
        crate::api::handle(
            &worker_shared,
            ApiRequest::PaneRun {
                pane: 9,
                command: "echo review".into(),
            },
        )
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while bytes.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "paste not observed");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: Some("incident".into()),
            caller: None,
        }),
    )
    .unwrap();
    let error = worker.join().unwrap().unwrap_err();
    drain(&shared, 9);
    assert_eq!(error.code, "guard_paused", "{error}");
    assert_eq!(&*bytes.lock().unwrap(), b"echo review");
}

/// A state with pane `9` free of any agent, so `PaneSendText`/`PaneSubmit` are rule-checked.
fn plain_fixture() -> (Shared, Arc<Mutex<Vec<u8>>>) {
    let (shared, pane, bytes) = fixture();
    {
        let mut st = lock(&shared);
        let p = st.panes.get_mut(&pane).unwrap();
        p.agent = None;
        p.detected_agent = None;
    }
    (shared, bytes)
}

#[test]
fn held_pane_refuses_send_keys_and_send_text_at_write_time() {
    let (shared, bytes) = plain_fixture();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane: 9,
            reason: None,
            caller: None,
        }),
    )
    .unwrap();
    for request in [
        ApiRequest::PaneSendKeys {
            pane: 9,
            keys: vec!["a".into()],
        },
        ApiRequest::PaneSendText {
            pane: 9,
            text: "ls".into(),
        },
    ] {
        let error = crate::api::handle(&shared, request.clone()).unwrap_err();
        assert_eq!(error.code, "pane_held", "{request:?}");
    }
    drain(&shared, 9);
    assert!(bytes.lock().unwrap().is_empty());
    // The write-time helper reports the same codes as admission.
    let st = lock(&shared);
    assert_eq!(st.guard.refuse(9).unwrap_err().code, "pane_held");
    assert!(st.guard.refuse(12).is_ok(), "other panes are unaffected");
}

#[test]
fn write_helpers_refuse_a_hold_without_admission() {
    // Admission at `api::handle` is not the only defence: every write helper checks the guard
    // itself under the lock that performs the write. Calling them directly here models a hold
    // that arrives after admission, which is the review's findings 1 and 2.
    let (shared, bytes) = plain_fixture();
    /// Install a hold (or pause-all) without going through admission.
    ///
    /// The guard state is written under a short-lived lock that is dropped before any helper
    /// runs: `submit` and `resume` take the `State` lock themselves, and `std::sync::Mutex` is
    /// not re-entrant, so holding the guard while calling them deadlocks.
    fn install_guard(shared: &Shared, hold: Option<Hold>, paused: Option<Hold>) {
        let mut st = lock(shared);
        st.guard.held.clear();
        st.guard.paused_all = None;
        if let Some(hold) = hold {
            st.guard.held.insert(9, hold);
        }
        st.guard.paused_all = paused;
    }

    install_guard(
        &shared,
        Some(Hold {
            reason: Some("human takeover".into()),
            since_ms: 1,
        }),
        None,
    );
    // Each helper is called with no `State` guard held.
    assert_eq!(
        crate::api::pane::send_keys(&mut lock(&shared), 9, &["Enter".into()])
            .unwrap_err()
            .code,
        "pane_held"
    );
    assert_eq!(
        crate::api::pane::submit(&shared, 9, "echo hi", 0)
            .unwrap_err()
            .code,
        "pane_held",
        "submit refuses before pasting"
    );
    assert_eq!(
        crate::api::pane::resume_pane(&mut lock(&shared), 9)
            .unwrap_err()
            .code,
        "pane_held"
    );
    drain(&shared, 9);
    assert!(
        bytes.lock().unwrap().is_empty(),
        "held: no helper wrote {:?}",
        String::from_utf8_lossy(&bytes.lock().unwrap())
    );

    // Pause-all refuses the same helpers even on an unheld pane. The guard is installed under
    // its own lock and the lock is released again before the helpers run.
    install_guard(
        &shared,
        None,
        Some(Hold {
            reason: None,
            since_ms: 2,
        }),
    );
    assert_eq!(
        crate::api::pane::send_keys(&mut lock(&shared), 9, &["Enter".into()])
            .unwrap_err()
            .code,
        "guard_paused"
    );
    assert_eq!(
        crate::api::pane::submit(&shared, 9, "echo hi", 0)
            .unwrap_err()
            .code,
        "guard_paused"
    );
    assert_eq!(
        crate::api::pane::resume_pane(&mut lock(&shared), 9)
            .unwrap_err()
            .code,
        "guard_paused"
    );
    drain(&shared, 9);
    assert!(bytes.lock().unwrap().is_empty(), "paused: no helper wrote");
}

#[test]
fn hold_between_settle_and_enter_stops_pane_submit_enter() {
    // `PaneSubmit` pastes, settles without the lock, then sends Enter. The Enter must be
    // re-checked inside the second lock: a hold that returns mid-settle stops it.
    let (shared, bytes) = plain_fixture();
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || {
        crate::api::pane::submit::submit_checked(&worker_shared, 9, "echo review", Some(500))
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while bytes.lock().unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "paste not observed");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane: 9,
            reason: Some("human takeover".into()),
            caller: None,
        }),
    )
    .unwrap();
    let Reply::Json(reply) = worker.join().unwrap().unwrap() else {
        panic!("expected JSON reply");
    };
    drain(&shared, 9);
    assert_eq!(reply["evidence"], "guard_blocked_before_enter", "{reply}");
    assert_eq!(
        &*bytes.lock().unwrap(),
        b"echo review",
        "no Enter after the hold returned"
    );
}

#[test]
fn guard_state_refuse_reports_pause_before_hold() {
    let mut guard = GuardState::default();
    assert!(guard.refuse(9).is_ok());
    guard.held.insert(
        9,
        Hold {
            reason: Some("editing".into()),
            since_ms: 1,
        },
    );
    assert_eq!(guard.refuse(9).unwrap_err().code, "pane_held");
    guard.paused_all = Some(Hold {
        reason: Some("incident".into()),
        since_ms: 2,
    });
    let error = guard.refuse(9).unwrap_err();
    assert_eq!(error.code, "guard_paused");
    assert!(error.message.contains("incident"), "{error}");
    assert_eq!(
        guard.refuse_text(9).unwrap_err(),
        "guard_paused: all API input is paused: incident"
    );
}

#[test]
fn create_commands_are_guarded_before_anything_is_created() {
    // `guard::admit_startup_command` is what the PaneSplit / WorkspaceCreate / TabCreate
    // handlers call before creating a pane.
    let (shared, _) = plain_fixture();
    let mut st = lock(&shared);
    let split =
        |st: &mut State, command: &str| admit_startup_command(st, Some(9), command, "pane split");
    assert!(split(&mut st, "echo hi").is_ok());
    let error = split(&mut st, "git push --force").unwrap_err();
    assert_eq!(error.code, "command_blocked");
    assert!(
        !error.message.contains("git push --force"),
        "no command text"
    );

    // `guard-commands = off` allows the same command.
    st.cfg.set("guard-commands", "off").unwrap();
    assert!(split(&mut st, "git push --force").is_ok());
    st.cfg.set("guard-commands", "block").unwrap();

    // Pause-all refuses every create command, even a harmless one.
    st.guard.paused_all = Some(Hold {
        reason: Some("incident".into()),
        since_ms: 3,
    });
    let error = split(&mut st, "echo hi").unwrap_err();
    assert_eq!(error.code, "guard_paused");
    assert!(error.message.contains("incident"), "{error}");
    let error =
        admit_startup_command(&mut st, None, "rm -rf build", "tab create --command").unwrap_err();
    assert_eq!(error.code, "guard_paused");
    drop(st);

    let blocked = events_of_kind(&shared, "guard.blocked");
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0]["data"]["rule"], "git-push-force");
    assert_eq!(blocked[0]["data"]["pane"], "p9");
}

#[test]
fn pane_split_command_is_refused_during_pause_all_and_by_command_rules() {
    let (shared, bytes) = plain_fixture();
    let split = |command: &str| {
        crate::api::handle(
            &shared,
            ApiRequest::PaneSplit {
                pane: Some(9),
                direction: crate::api::Direction::Right,
                ratio: None,
                cwd: None,
                focus: false,
                command: Some(command.into()),
                profile: None,
                account: None,
                no_account: false,
            },
        )
    };
    let panes_before = lock(&shared).panes.len();

    let error = split("git reset --hard HEAD~1").unwrap_err();
    assert_eq!(error.code, "command_blocked");
    assert_eq!(
        lock(&shared).panes.len(),
        panes_before,
        "a refused command creates no pane"
    );

    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: Some("incident".into()),
            caller: None,
        }),
    )
    .unwrap();
    let error = split("echo hi").unwrap_err();
    assert_eq!(error.code, "guard_paused");
    assert_eq!(lock(&shared).panes.len(), panes_before);
    drain(&shared, 9);
    assert!(bytes.lock().unwrap().is_empty());
}

#[test]
fn workspace_and_tab_create_commands_are_refused_before_creation() {
    let (shared, bytes) = plain_fixture();
    let workspaces = lock(&shared).sessions.len();
    let error = crate::api::handle(
        &shared,
        ApiRequest::Workspace(crate::workspace::Request::WorkspaceCreate {
            name: Some("guarded".into()),
            cwd: None,
            env: Default::default(),
            command: Some("rm -rf build".into()),
            profile: None,
            account: None,
            focus: false,
        }),
    )
    .unwrap_err();
    assert_eq!(error.code, "command_blocked");
    assert_eq!(lock(&shared).sessions.len(), workspaces);

    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: None,
            caller: None,
        }),
    )
    .unwrap();
    for request in [
        ApiRequest::Workspace(crate::workspace::Request::WorkspaceCreate {
            name: Some("guarded".into()),
            cwd: None,
            env: Default::default(),
            command: Some("echo hi".into()),
            profile: None,
            account: None,
            focus: false,
        }),
        ApiRequest::Workspace(crate::workspace::Request::TabCreate {
            workspace: None,
            name: Some("guarded".into()),
            cwd: None,
            env: Default::default(),
            command: Some("echo hi".into()),
            profile: None,
            account: None,
            focus: false,
            current: None,
        }),
    ] {
        let error = crate::api::handle(&shared, request).unwrap_err();
        assert_eq!(error.code, "guard_paused");
    }
    assert_eq!(lock(&shared).sessions.len(), workspaces);
    assert_eq!(
        lock(&shared).sessions[0].windows.len(),
        1,
        "a refused tab command creates no tab"
    );
    drain(&shared, 9);
    assert!(bytes.lock().unwrap().is_empty());
}

#[test]
fn legacy_cli_send_keys_respects_hold_and_pause_all() {
    let (shared, bytes) = plain_fixture();
    let send = |st: &mut State, guarded: bool| {
        let cmd = crate::commands::Cmd::SendKeys {
            target: Some("private".into()),
            literal: false,
            keys: vec!["Enter".into()],
        };
        if guarded {
            st.exec_global_input(cmd)
        } else {
            st.exec_global(cmd)
        }
    };
    // Unguarded (`exec_global`) keeps the pure exec path writing; the CLI caller
    // (`exec_global_input`, used by `conn_run`) is the guarded one.
    lock(&shared)
        .exec_global(crate::commands::Cmd::SendKeys {
            target: Some("private".into()),
            literal: true,
            keys: vec!["ok".into()],
        })
        .unwrap();
    drain(&shared, 9);
    assert_eq!(&*bytes.lock().unwrap(), b"ok");

    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane: 9,
            reason: Some("human takeover".into()),
            caller: None,
        }),
    )
    .unwrap();
    let error = send(&mut lock(&shared), true).unwrap_err();
    assert!(error.starts_with("pane_held: "), "{error}");
    assert!(error.contains("human takeover"), "{error}");
    drain(&shared, 9);
    assert_eq!(&*bytes.lock().unwrap(), b"ok", "held: no new bytes");

    // Human keyboard input goes straight to `write_pane`, so a hold does not stop it. This is
    // the exemption the brief requires; the write is asserted, not the key handler.
    lock(&shared).write_pane(9, b"h");
    drain(&shared, 9);
    assert_eq!(&*bytes.lock().unwrap(), b"okh", "human typing still works");

    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Release {
            pane: 9,
            caller: None,
        }),
    )
    .unwrap();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: None,
            caller: None,
        }),
    )
    .unwrap();
    let error = send(&mut lock(&shared), true).unwrap_err();
    assert!(error.starts_with("guard_paused: "), "{error}");
    drain(&shared, 9);
    assert_eq!(&*bytes.lock().unwrap(), b"okh", "paused: no new bytes");

    // The legacy `conn_run` path uses the guarded entry point; the unguarded one is untouched.
    assert!(send(&mut lock(&shared), false).is_ok());
    drain(&shared, 9);
    assert_eq!(&*bytes.lock().unwrap(), b"okh\r");
}

#[test]
fn git_short_options_with_attached_values_parse_per_subcommand() {
    // `-e<pattern>` / `-e <pattern>` / `--exclude` take a value, so a pattern's letters are
    // never read as flags: a real `-f` clean is still refused and no dry run is invented.
    for blocked in [
        "git clean -enode_modules -fd",
        "git clean -eignored -f",
        "git clean -f -e node_modules",
        "git clean -fd -e node_modules",
        "git clean --exclude=node_modules -fd",
        "git clean --exclude node_modules -fd",
        "git clean -xfd -eignored",
        "git -C repo clean -fd -eignored",
    ] {
        assert_eq!(rules::check(blocked), Some("git-clean-force"), "{blocked}");
    }
    for allowed in [
        "git clean -n",
        "git clean -nd",
        "git clean -nfd",
        "git clean -eignored -n",
        "git clean -ebuild",
        "git clean -e build --dry-run",
        "git clean -e-f",
        // `-nf` is a dry run with force, which never deletes anything (as `-nfd` above).
        "git clean -nf -e build",
    ] {
        assert_eq!(rules::check(allowed), None, "{allowed}");
    }

    // `-o<opt>` sets a push option, so its letters are values, not force flags.
    for allowed in [
        "git push -ofoo",
        "git push -ofoo origin main",
        "git push -ofoo --force-with-lease",
        "git push -o foo origin main",
        "git push --push-option=foo origin main",
        "git push --push-option foo origin main",
        "git push -o ci.skip -o merge_request.create",
        // `-of` is the push option `f`, not `--force`.
        "git push -of origin main",
    ] {
        assert_eq!(rules::check(allowed), None, "{allowed}");
    }
    // Grouped flags and refspecs still work, and `-o` never hides a separate `-f`.
    for blocked in [
        "git push -f",
        "git push -uf origin main",
        "git push -o ci.skip -f",
        "git push -o ci.skip --force",
        "git push origin +main",
        "git push --force-with-lease -f origin main",
    ] {
        assert_eq!(rules::check(blocked), Some("git-push-force"), "{blocked}");
    }
    // `-o` consumes the next token, so a flag-shaped push option is a value, not a flag.
    assert_eq!(rules::check("git push -o -f origin main"), None);
}

// ---------------------------------------------------------------------------
// Round 3c: the admission-to-write window on `PaneSendText`, empty attached option
// values, and the human exemption for typed startup commands.
// ---------------------------------------------------------------------------

/// Admission → guard change → real handler: the two steps `api::handle` runs, driven in the
/// order the reviewer reproduced as a race. `PaneSendText` must write nothing.
use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// A hold or global pause that lands after admission prevents any bytes
    /// from being written by the pane handler (e98eafa).
    #[test]
    fn prop_guard_rechecks_late_holds_at_the_write(
        text in "note [a-z0-9字]{1,28}",
        paused in any::<bool>(),
    ) {
        let (shared, bytes) = plain_fixture();
        let request = ApiRequest::PaneSendText { pane: 9, text };
        admit(&shared, &request).unwrap();
        let halt = if paused {
            Request::PauseAll { reason: None, caller: None }
        } else {
            Request::Hold { pane: 9, reason: None, caller: None }
        };
        crate::api::handle(&shared, ApiRequest::Guard(halt)).unwrap();
        let refused = crate::api::pane::handle(&shared, request).unwrap_err();
        prop_assert_eq!(refused.code, if paused { "guard_paused" } else { "pane_held" });
        prop_assert!(bytes.lock().unwrap().is_empty());
    }
}

#[test]
fn send_text_rechecks_after_admission() {
    for paused in [false, true] {
        let (shared, bytes) = plain_fixture();
        let request = ApiRequest::PaneSendText {
            pane: 9,
            text: "echo review\r".into(),
        };
        // 1. Admission passes: no hold and no pause yet.
        crate::guard::admit(&shared, &request).unwrap();
        // 2. A hold or a pause-all lands after admission returned.
        let guard_request = if paused {
            Request::PauseAll {
                reason: Some("incident".into()),
                caller: None,
            }
        } else {
            Request::Hold {
                pane: 9,
                reason: Some("human takeover".into()),
                caller: None,
            }
        };
        crate::api::handle(&shared, ApiRequest::Guard(guard_request)).unwrap();
        // 3. The real pane handler runs the write, entered directly so this reproduces the
        //    admission-to-write window instead of being admitted a second time.
        let error = crate::api::pane::handle(&shared, request).unwrap_err();
        let expected = if paused { "guard_paused" } else { "pane_held" };
        assert_eq!(error.code, expected, "paused={paused}: {error}");
        drain(&shared, 9);
        assert!(
            bytes.lock().unwrap().is_empty(),
            "paused={paused}: send_text wrote {:?}",
            String::from_utf8_lossy(&bytes.lock().unwrap())
        );
    }
}

/// The same two-phase interleaving for `PaneSendKeys`, whose write helper already re-checked:
/// this pins that `send_keys` did not lose the check when `send_text` gained one.
#[test]
fn send_keys_rechecks_after_admission() {
    let (shared, bytes) = plain_fixture();
    let request = ApiRequest::PaneSendKeys {
        pane: 9,
        keys: vec!["echo review".into(), "Enter".into()],
    };
    crate::guard::admit(&shared, &request).unwrap();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::Hold {
            pane: 9,
            reason: None,
            caller: None,
        }),
    )
    .unwrap();
    // The pane handler runs on its own, as it does after `api::handle` admitted the request.
    let error = crate::api::pane::handle(&shared, request).unwrap_err();
    assert_eq!(error.code, "pane_held", "{error}");
    drain(&shared, 9);
    assert!(bytes.lock().unwrap().is_empty());
}

/// A long option that carries an **explicitly empty** value satisfies itself: the token after it
/// is a flag again. `git clean --exclude= -fd` really does force-delete, so it must be blocked.
#[test]
fn empty_attached_option_values_do_not_swallow_the_next_flag() {
    for blocked in [
        "git clean --exclude= -fd",
        "git clean --exclude=\"\" -fd",
        "git clean --exclude= -f",
        "git clean --exclude= -xfd",
        "git clean -fd --exclude=",
        "git push --push-option= --force origin main",
        "git push --push-option=\"\" -f origin main",
        "git push --push-option= -f origin main",
        "git push -f --push-option=",
    ] {
        assert_eq!(
            rules::check(blocked),
            Some(blocked_rule(blocked)),
            "{blocked}"
        );
    }
    // The same options with a real value still consume a separated value and stay allowed.
    for allowed in [
        "git clean --exclude",
        "git clean --exclude= -nfd",
        "git push --push-option= origin main",
        "git push --push-option=\"\" --force-with-lease origin main",
    ] {
        assert_eq!(rules::check(allowed), None, "{allowed}");
    }
}

/// Which rule a blocked line is expected to produce (clean vs push).
fn blocked_rule(line: &str) -> &'static str {
    if line.starts_with("git clean") {
        "git-clean-force"
    } else {
        "git-push-force"
    }
}

/// A human `:` `new-window` / `split-window` types its command into a **real** new pane (a
/// spawned `cmd.exe`), so this fixture gives pane `9` a recording writer and spawns a throwaway
/// shell for the new pane. The command echoes a marker; the pane is torn down at the end.
#[test]
fn human_new_window_command_must_remain_exempt() {
    use crate::commands::Cmd;
    use crate::server::{test_client, test_state};
    use std::time::{Duration, Instant};

    let mut state = test_state();
    state.cfg.shell = Some(if cfg!(windows) {
        "cmd.exe /D /Q".into()
    } else {
        "/bin/sh".into()
    });
    state.cfg.pane_utf8 = false;
    state.next_id = 100;
    state
        .sessions
        .push(crate::server::test_session("private", 120, 30, 9));
    state.clients.insert(1, test_client("private"));
    state.guard.paused_all = Some(Hold {
        reason: Some("R3C_HUMAN_TEST".into()),
        since_ms: 1,
    });
    let shared: Shared = Arc::new(Mutex::new(state));
    let pid = {
        // The human command path: `State::exec` from an attached client, exactly what the `:`
        // prompt and the default key bindings call.
        let mut st = lock(&shared);
        st.exec(
            &shared,
            1,
            Cmd::NewWindow {
                name: Some("human-exempt".into()),
                command: Some("echo R3C_HUMAN_EXEMPT".into()),
            },
        )
        .unwrap();
        st.active_pane(0)
    };
    assert!(lock(&shared).panes.contains_key(&pid), "the window exists");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut output = String::new();
    while Instant::now() < deadline {
        {
            let st = lock(&shared);
            output = st
                .panes
                .get(&pid)
                .map(|p| p.parser.screen().contents())
                .unwrap_or_default();
        }
        if output.contains("R3C_HUMAN_EXEMPT") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (si, _) = lock(&shared).locate(pid).unwrap();
    lock(&shared).kill_window_at(si, 0);
    // The command ran: no refusal, no "startup command failed" for this pane beyond the kill.
    assert!(
        output.contains("R3C_HUMAN_EXEMPT"),
        "the human startup command was not typed into {pid}: {output:?}"
    );
}

/// The split half of the human exemption: `:` `split-window --command` under pause-all still
/// types its command, and the API's `PaneSplit --command` is still refused.
#[test]
fn human_split_window_command_must_remain_exempt() {
    use crate::commands::Cmd;
    use crate::server::test_client;
    use std::time::{Duration, Instant};

    // Pane `9` (no PTY, recording writer) is the split source; the new pane gets a real shell.
    let (mut state, _, _) = crate::server::mock_pane_state();
    state.cfg.shell = Some(if cfg!(windows) {
        "cmd.exe /D /Q".into()
    } else {
        "/bin/sh".into()
    });
    state.cfg.pane_utf8 = false;
    state.next_id = 200;
    state.clients.insert(1, test_client("private"));
    let shared: Shared = Arc::new(Mutex::new(state));

    // Programmatic: `PaneSplit --command` is refused by the real handler before it creates
    // anything, so the human exemption did not un-guard this path.
    let api_split = |command: &str| {
        crate::api::handle(
            &shared,
            ApiRequest::PaneSplit {
                pane: Some(9),
                direction: crate::api::Direction::Right,
                ratio: None,
                cwd: None,
                focus: false,
                command: Some(command.into()),
                profile: None,
                account: None,
                no_account: false,
            },
        )
    };
    assert_eq!(
        api_split("git clean -fd").unwrap_err().code,
        "command_blocked"
    );
    let panes_before = lock(&shared).panes.len();
    crate::api::handle(
        &shared,
        ApiRequest::Guard(Request::PauseAll {
            reason: Some("R3C_HUMAN_SPLIT".into()),
            caller: None,
        }),
    )
    .unwrap();
    assert_eq!(
        api_split("echo R3C_API_SPLIT").unwrap_err().code,
        "guard_paused"
    );
    assert_eq!(lock(&shared).panes.len(), panes_before, "nothing created");

    // Human: the same create from the `:` prompt still types its command into the new pane.
    let pid = {
        let mut st = lock(&shared);
        st.exec(
            &shared,
            1,
            Cmd::SplitWindow {
                horizontal: true,
                command: Some("echo R3C_HUMAN_SPLIT".into()),
            },
        )
        .unwrap();
        st.active_pane(0)
    };
    assert_ne!(pid, 9, "the split created a pane");
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut output = String::new();
    while Instant::now() < deadline {
        {
            let st = lock(&shared);
            output = st
                .panes
                .get(&pid)
                .map(|p| p.parser.screen().contents())
                .unwrap_or_default();
        }
        if output.contains("R3C_HUMAN_SPLIT") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (si, _) = lock(&shared).locate(pid).unwrap();
    lock(&shared).kill_window_at(si, 0);
    assert!(
        output.contains("R3C_HUMAN_SPLIT"),
        "the human split command was not typed into {pid}: {output:?}"
    );
}

/// Audit of the admission-to-write window for **every** API input variant.
///
/// `guard::admit` runs at the top of `api::handle` and releases the lock, so each handler must
/// re-check under the lock that writes. Every case below lets admission pass, installs the guard
/// afterwards, then enters the domain handler directly (what `api::handle` dispatches to), which
/// must refuse with the guard code and write zero bytes.
#[test]
fn every_api_write_rechecks_the_guard_after_admission() {
    // `(request admission sees, handler that performs the write)`.
    type Case = (ApiRequest, fn(&Shared) -> crate::api::ApiResult);
    fn send_text(shared: &Shared) -> crate::api::ApiResult {
        crate::api::pane::handle(
            shared,
            ApiRequest::PaneSendText {
                pane: 9,
                text: "echo review\r".into(),
            },
        )
    }
    fn send_keys(shared: &Shared) -> crate::api::ApiResult {
        crate::api::pane::handle(
            shared,
            ApiRequest::PaneSendKeys {
                pane: 9,
                keys: vec!["echo review".into(), "Enter".into()],
            },
        )
    }
    fn run(shared: &Shared) -> crate::api::ApiResult {
        crate::api::pane::handle(
            shared,
            ApiRequest::PaneRun {
                pane: 9,
                command: "echo review".into(),
            },
        )
    }
    fn submit(shared: &Shared) -> crate::api::ApiResult {
        crate::api::pane::handle(
            shared,
            ApiRequest::PaneSubmit {
                pane: 9,
                text: "echo review".into(),
                settle_ms: Some(0),
            },
        )
    }
    fn prompt(shared: &Shared) -> crate::api::ApiResult {
        crate::api::agent::handle(
            shared,
            ApiRequest::AgentPrompt {
                target: Target::Name("worker".into()),
                text: "echo review".into(),
                wait: None,
            },
        )
    }
    fn agent_keys(shared: &Shared) -> crate::api::ApiResult {
        crate::api::agent::handle(
            shared,
            ApiRequest::AgentSendKeys {
                target: Target::Name("worker".into()),
                keys: vec!["echo review".into()],
            },
        )
    }
    let pane_cases: Vec<Case> = vec![
        (
            ApiRequest::PaneSendText {
                pane: 9,
                text: "echo review\r".into(),
            },
            send_text,
        ),
        (
            ApiRequest::PaneSendKeys {
                pane: 9,
                keys: vec!["echo review".into(), "Enter".into()],
            },
            send_keys,
        ),
        (
            ApiRequest::PaneRun {
                pane: 9,
                command: "echo review".into(),
            },
            run,
        ),
        (
            ApiRequest::PaneSubmit {
                pane: 9,
                text: "echo review".into(),
                settle_ms: Some(0),
            },
            submit,
        ),
    ];
    let agent_cases: Vec<Case> = vec![
        (
            ApiRequest::AgentPrompt {
                target: Target::Name("worker".into()),
                text: "echo review".into(),
                wait: None,
            },
            prompt,
        ),
        (
            ApiRequest::AgentSendKeys {
                target: Target::Name("worker".into()),
                keys: vec!["echo review".into()],
            },
            agent_keys,
        ),
    ];
    let guard_request = |paused: bool| {
        ApiRequest::Guard(if paused {
            Request::PauseAll {
                reason: Some("incident".into()),
                caller: None,
            }
        } else {
            Request::Hold {
                pane: 9,
                reason: Some("human takeover".into()),
                caller: None,
            }
        })
    };
    for paused in [false, true] {
        let expected = if paused { "guard_paused" } else { "pane_held" };
        for (shared, bytes, cases) in [
            {
                let (shared, bytes) = plain_fixture();
                (shared, bytes, &pane_cases)
            },
            {
                let (shared, bytes) = plain_fixture();
                attach_agent(&shared, 9, "worker");
                (shared, bytes, &agent_cases)
            },
        ] {
            for (admitted, handler) in cases {
                // 1. Admission passes, 2. the guard lands, 3. the handler runs the write.
                crate::guard::admit(&shared, admitted).unwrap();
                crate::api::handle(&shared, guard_request(paused)).unwrap();
                let error = handler(&shared).unwrap_err();
                assert_eq!(error.code, expected, "paused={paused}: {admitted:?}");
                drain(&shared, 9);
                assert!(
                    bytes.lock().unwrap().is_empty(),
                    "paused={paused}: {admitted:?} wrote {:?}",
                    String::from_utf8_lossy(&bytes.lock().unwrap())
                );
                // Clear the guard again for the next case.
                crate::api::handle(
                    &shared,
                    ApiRequest::Guard(Request::Release {
                        pane: 9,
                        caller: None,
                    }),
                )
                .unwrap();
                if paused {
                    crate::api::handle(
                        &shared,
                        ApiRequest::Guard(Request::ResumeAll { caller: None }),
                    )
                    .unwrap();
                }
            }
        }
        // `PaneResume` needs a restored agent, so it has its own fixture and the same two phases.
        let (shared, bytes) = resume_fixture();
        crate::guard::admit(&shared, &ApiRequest::PaneResume { pane: 9 }).unwrap();
        crate::api::handle(&shared, guard_request(paused)).unwrap();
        let error =
            crate::api::pane::handle(&shared, ApiRequest::PaneResume { pane: 9 }).unwrap_err();
        assert_eq!(error.code, expected, "paused={paused}: PaneResume");
        drain(&shared, 9);
        assert!(bytes.lock().unwrap().is_empty(), "PaneResume wrote bytes");
    }
}
