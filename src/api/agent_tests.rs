use super::*;

fn info(source: &str, agent: &str, seq: Option<u64>) -> AgentInfo {
    AgentInfo {
        instance: 0,
        source: source.into(),
        agent: agent.into(),
        state: Status::Working,
        message: None,
        seq,
        name: None,
        resume: vec![],
    }
}

fn report(agent: &str, resume: Vec<String>) -> Report {
    Report {
        source: "hook".into(),
        agent: agent.into(),
        state: Status::Working,
        message: Some("  go  ".into()),
        seq: Some(2),
        resume,
    }
}

#[test]
fn status_without_report_uses_heuristic() {
    assert_eq!(derive_status(None, false, false, false), Status::Idle);
    assert_eq!(derive_status(None, true, false, false), Status::Working);
    assert_eq!(derive_status(None, false, true, false), Status::Done);
    assert_eq!(derive_status(None, true, true, false), Status::Working);
    assert_eq!(derive_status(None, false, false, true), Status::Blocked);
    assert_eq!(derive_status(None, false, true, true), Status::Blocked);
    assert_eq!(derive_status(None, true, false, true), Status::Working);
}

#[test]
fn reported_state_wins_except_idle_with_unseen_output() {
    assert_eq!(
        derive_status(Some(Status::Idle), false, true, false),
        Status::Done
    );
    assert_eq!(
        derive_status(Some(Status::Idle), false, false, false),
        Status::Idle
    );
    assert_eq!(
        derive_status(Some(Status::Working), false, true, false),
        Status::Working
    );
    assert_eq!(
        derive_status(Some(Status::Blocked), true, true, false),
        Status::Blocked
    );
    assert_eq!(
        derive_status(Some(Status::Unknown), false, false, false),
        Status::Unknown
    );
    // Explicit report always outranks a prompt heuristic hint.
    assert_eq!(
        derive_status(Some(Status::Idle), false, false, true),
        Status::Idle
    );
    assert_eq!(
        derive_status(Some(Status::Idle), false, true, true),
        Status::Done
    );
    assert_eq!(
        derive_status(Some(Status::Working), false, false, true),
        Status::Working
    );
    assert_eq!(
        derive_status(Some(Status::Unknown), false, false, true),
        Status::Unknown
    );
}

#[test]
fn message_is_trimmed_stripped_and_capped() {
    assert_eq!(normalize_message(None), None);
    assert_eq!(normalize_message(Some("  \t ")), None);
    assert_eq!(normalize_message(Some("\u{7}\u{1b}")), None);
    assert_eq!(
        normalize_message(Some("  hi\u{7} there \n")),
        Some("hi there".into())
    );
    let long = "字".repeat(200);
    assert_eq!(
        normalize_message(Some(&long)).map(|m| m.chars().count()),
        Some(LABEL_MAX)
    );
    let ascii = "a".repeat(120);
    assert_eq!(
        normalize_message(Some(&ascii)).map(|m| m.len()),
        Some(LABEL_MAX)
    );
}

#[test]
fn stale_seq_only_for_same_source_and_older_or_equal_seq() {
    let old = info("hook", "claude", Some(5));
    assert!(!is_stale(None, "hook", Some(1)));
    assert!(is_stale(Some(&old), "hook", Some(5)));
    assert!(is_stale(Some(&old), "hook", Some(4)));
    assert!(!is_stale(Some(&old), "hook", Some(6)));
    assert!(!is_stale(Some(&old), "other", Some(1)));
    assert!(!is_stale(Some(&old), "hook", None));
    assert!(!is_stale(
        Some(&info("hook", "claude", None)),
        "hook",
        Some(1)
    ));
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// An unsequenced update from the same source must retain replay protection
    /// and cannot suppress the next higher sequence number (fd85db6).
    #[test]
    fn prop_agent_report_preserves_same_source_sequence(
        stored in 2u64..u64::MAX,
        distance in 0u64..100,
        source in "[a-z]{1,15}",
    ) {
        let old = info(&source, "claude", Some(stored));
        let quiet = Report { source: source.clone(), seq: None, ..report("claude", vec![]) };
        let merged = merge_info(Some(&old), quiet).unwrap();
        let stale = stored.saturating_sub(distance);
        prop_assert_eq!(merged.seq, Some(stored));
        prop_assert!(is_stale(Some(&merged), &source, Some(stale)));
        prop_assert!(!is_stale(Some(&merged), &source, Some(stored + 1)));
    }
}

#[test]
fn report_without_seq_keeps_stored_seq_from_same_source() {
    let old = info("hook", "claude", Some(5));
    let quiet = Report {
        seq: None,
        ..report("claude", vec![])
    };
    let merged = merge_info(Some(&old), quiet).unwrap();
    assert_eq!(merged.seq, Some(5));
    assert!(is_stale(Some(&merged), "hook", Some(4)));
    assert!(!is_stale(Some(&merged), "hook", Some(6)));
}

#[test]
fn report_without_seq_drops_seq_of_another_source() {
    let old = info("other", "claude", Some(9));
    let quiet = Report {
        seq: None,
        ..report("claude", vec![])
    };
    assert_eq!(merge_info(Some(&old), quiet).unwrap().seq, None);
    assert_eq!(kept_seq(Some(&old), "hook"), None);
    assert_eq!(kept_seq(Some(&old), "other"), Some(9));
    assert_eq!(kept_seq(None, "hook"), None);
}

#[test]
fn report_with_seq_replaces_stored_seq() {
    let old = info("hook", "claude", Some(5));
    assert_eq!(
        merge_info(Some(&old), report("claude", vec![]))
            .unwrap()
            .seq,
        Some(2)
    );
}

#[test]
fn same_label_report_keeps_name_and_resume_when_resume_empty() {
    let mut old = info("hook", "claude", Some(1));
    old.name = Some("reviewer".into());
    old.resume = vec!["claude".into(), "--resume".into()];
    let merged = merge_info(Some(&old), report("claude", vec![])).unwrap();
    assert_eq!(merged.name.as_deref(), Some("reviewer"));
    assert_eq!(merged.resume, old.resume);
    assert_eq!(merged.message.as_deref(), Some("go"));
    assert_eq!(merged.seq, Some(2));
}

#[test]
fn new_label_drops_name_and_new_resume_replaces_old() {
    let mut old = info("hook", "claude", Some(1));
    old.name = Some("reviewer".into());
    old.resume = vec!["old".into()];
    let other = merge_info(Some(&old), report("codex", vec![])).unwrap();
    assert_eq!(other.name, None);
    assert!(other.resume.is_empty());
    let replaced = merge_info(Some(&old), report("claude", vec!["new".into()])).unwrap();
    assert_eq!(replaced.resume, vec!["new".to_string()]);
    assert_eq!(replaced.name.as_deref(), Some("reviewer"));
}

#[test]
fn report_takes_over_restored_agent_with_same_label() {
    let mut restored = info(RESTORE_SOURCE, "claude", None);
    restored.name = Some("reviewer".into());
    assert!(!is_stale(Some(&restored), "hook", Some(1)));
    let merged = merge_info(Some(&restored), report("claude", vec![])).unwrap();
    assert_eq!(merged.source, "hook");
    assert_eq!(merged.name.as_deref(), Some("reviewer"));
}

#[test]
fn instance_survives_updates_but_not_replacement_or_release() {
    let initial = merge_info(None, report("codex", vec![])).unwrap();
    assert_ne!(initial.instance, 0);
    let updated = merge_info(Some(&initial), report("codex", vec![])).unwrap();
    assert_eq!(updated.instance, initial.instance);
    let replaced = merge_info(Some(&updated), report("claude", vec![])).unwrap();
    assert_ne!(replaced.instance, initial.instance);
    let other_source = merge_info(
        Some(&updated),
        Report {
            source: "new-process".into(),
            ..report("codex", vec![])
        },
    )
    .unwrap();
    assert_ne!(other_source.instance, initial.instance);
    // Release removes AgentInfo entirely. A subsequent report with identical source
    // and kind must allocate a fresh token, even when both arrive within one poll.
    let restarted = merge_info(None, report("codex", vec![])).unwrap();
    assert_ne!(restarted.instance, initial.instance);
}

#[test]
fn unrelated_source_does_not_inherit_name_or_resume() {
    let mut old = info("old-process", "codex", Some(20));
    old.instance = 123;
    old.name = Some("reviewer".into());
    old.resume = vec!["codex".into(), "resume".into(), "old-session".into()];
    let replacement = merge_info(Some(&old), report("codex", vec![])).unwrap();
    assert!(replacement.name.is_none());
    assert!(replacement.resume.is_empty());
    assert_ne!(replacement.instance, old.instance);
}

#[test]
fn release_matches_source_and_label_only() {
    let old = info("hook", "claude", None);
    assert!(may_release(Some(&old), "hook", "claude"));
    assert!(!may_release(Some(&old), "hook", "codex"));
    assert!(!may_release(Some(&old), "other", "claude"));
    assert!(!may_release(None, "hook", "claude"));
}

#[test]
fn release_takes_over_restored_agent_with_same_label_only() {
    let restored = info(RESTORE_SOURCE, "claude", None);
    assert!(may_release(Some(&restored), "hook", "claude"));
    assert!(!may_release(Some(&restored), "hook", "codex"));
    assert!(may_release(Some(&restored), RESTORE_SOURCE, "claude"));
}

#[test]
fn report_state_must_be_reportable() {
    let ok = report("claude", vec![]);
    assert!(validate_report(&ok).is_ok());
    let bad = Report {
        state: Status::Done,
        ..report("claude", vec![])
    };
    assert_eq!(validate_report(&bad).unwrap_err().code, "invalid_argument");
    let empty = Report {
        source: " ".into(),
        ..report("claude", vec![])
    };
    assert_eq!(
        validate_report(&empty).unwrap_err().code,
        "invalid_argument"
    );
}

#[test]
fn agent_label_is_cleaned_and_never_empty() {
    assert_eq!(
        normalize_label("  claude\u{1b}\n"),
        Ok("claude".to_string())
    );
    assert_eq!(
        normalize_label(" \t ").unwrap_err().code,
        "invalid_argument"
    );
    let long = "x".repeat(200);
    assert_eq!(normalize_label(&long).map(|s| s.len()), Ok(LABEL_MAX));
}

#[test]
fn until_set_default_and_idle_matches_done() {
    let defaults = until_set(&[]);
    assert_eq!(defaults, vec![Status::Idle, Status::Done, Status::Blocked]);
    for s in [Status::Idle, Status::Done, Status::Blocked] {
        assert!(matches_until(&defaults, s), "{s:?}");
    }
    assert!(!matches_until(&defaults, Status::Working));
    assert!(!matches_until(&defaults, Status::Unknown));
    assert!(matches_until(&[Status::Idle], Status::Done));
    assert!(!matches_until(&[Status::Done], Status::Idle));
    assert!(matches_until(&[Status::Working], Status::Working));
}

#[test]
fn name_uniqueness_helpers() {
    assert_eq!(unique_owner(&[]), None);
    assert_eq!(unique_owner(&[3]), Some(3));
    assert_eq!(unique_owner(&[1, 2]), None);
    assert!(!name_conflict(&[5], 5));
    assert!(name_conflict(&[5], 3));
    assert!(!name_conflict(&[], 3));
}

#[test]
fn name_normalization_accepts_names_and_rejects_pane_ids() {
    assert_eq!(normalize_name(None), Ok(None));
    assert_eq!(
        normalize_name(Some("  bob ".into())),
        Ok(Some("bob".into()))
    );
    assert_eq!(
        normalize_name(Some("reviewer-2".into())),
        Ok(Some("reviewer-2".into()))
    );
    for bad in ["  ", "a\nb", "p1", " p42 ", "Bob", "1a"] {
        let err = normalize_name(Some(bad.into())).unwrap_err();
        assert_eq!(err.code, "invalid_argument", "{bad:?}");
    }
}

#[test]
fn deadline_and_sleep_bounds() {
    let start = Instant::now();
    assert_eq!(deadline(start, None), None);
    assert_eq!(deadline(start, Some(0)), Some(start));
    assert_eq!(next_sleep(start, None), POLL_INTERVAL);
    let near = start + Duration::from_millis(10);
    assert!(next_sleep(start, Some(near)) <= Duration::from_millis(10));
}

/// A pane with a real shell, so detection has a process tree to scan. Dropped with its child.
struct HookPane(Shared, usize);

impl HookPane {
    fn new() -> Self {
        let shared: Shared =
            std::sync::Arc::new(std::sync::Mutex::new(crate::server::test_state()));
        let pane = lock(&shared).spawn_pane(&shared, 10, 80, None).unwrap();
        Self(shared, pane)
    }

    fn hook(&self, name: &str, extra: Value) -> bool {
        let mut input = json!({"session_id": "s-1", "hook_event_name": name});
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let request =
            claude_status::request(&input, Some(self.1), claude_status::now_micros()).unwrap();
        match crate::api::handle(&self.0, request).unwrap() {
            Reply::Json(value) => value["applied"].as_bool().unwrap(),
            _ => panic!("expected JSON"),
        }
    }

    fn agent(&self) -> Option<AgentInfo> {
        lock(&self.0).panes[&self.1].agent.clone()
    }

    fn set_message(&self, message: &str) {
        let mut st = lock(&self.0);
        let agent = st.panes.get_mut(&self.1).unwrap().agent.as_mut().unwrap();
        agent.message = Some(message.into());
    }
}

impl Drop for HookPane {
    fn drop(&mut self) {
        let mut st = lock(&self.0);
        let _ = st.panes.get_mut(&self.1).unwrap().child.kill();
    }
}

#[test]
fn claude_hook_events_own_the_record_and_its_resume_command() {
    let pane = HookPane::new();
    assert!(pane.hook("UserPromptSubmit", json!({"prompt": "go"})));
    let agent = pane.agent().unwrap();
    assert_eq!(
        (agent.source.as_str(), agent.agent.as_str(), agent.state),
        (claude_status::SOURCE, "claude", Status::Working)
    );
    assert_eq!(agent.resume, ["claude", "--resume", "s-1"]);
    // A tool call that changes nothing rewrites nothing: an MCP message survives it.
    pane.set_message("running tests");
    let tool = json!({"tool_name": "Read", "tool_use_id": "t", "tool_input": {}});
    assert!(pane.hook("PreToolUse", tool.clone()));
    assert!(pane.hook("PostToolUse", tool));
    assert_eq!(
        pane.agent().unwrap().message.as_deref(),
        Some("running tests")
    );
    assert!(pane.hook(
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {}})
    ));
    assert_eq!(pane.agent().unwrap().state, Status::Blocked);
    assert!(pane.hook("Stop", json!({})));
    assert_eq!(pane.agent().unwrap().state, Status::Idle);
    assert_eq!(pane.agent().unwrap().instance, agent.instance);
    assert!(pane.hook("SessionEnd", json!({"reason": "other"})));
    assert_eq!(pane.agent(), None);
}

#[test]
fn claude_hooks_leave_another_agents_record_alone() {
    let pane = HookPane::new();
    // Claude started by the pane's own Codex agent.
    lock(&pane.0).panes.get_mut(&pane.1).unwrap().detected_agent =
        Some(crate::agent_detection::Detection {
            agent: "codex".into(),
            process_id: 1,
            executable: "codex.exe".into(),
            evidence: "test",
        });
    assert!(!pane.hook("UserPromptSubmit", json!({"prompt": "go"})));
    assert_eq!(pane.agent(), None);
    lock(&pane.0).panes.get_mut(&pane.1).unwrap().detected_agent = None;
    pane.hook("UserPromptSubmit", json!({"prompt": "go"}));
    // The user's own reporter of this Claude keeps its record, instance and state.
    let set_source = |source: &str| {
        let mut st = lock(&pane.0);
        let agent = st.panes.get_mut(&pane.1).unwrap().agent.as_mut().unwrap();
        agent.source = source.into();
    };
    set_source("user-hook");
    let held = pane.agent().unwrap();
    assert!(!pane.hook(
        "PermissionRequest",
        json!({"tool_name": "Bash", "tool_input": {}})
    ));
    assert_eq!(pane.agent().unwrap(), held);
    assert!(!pane.hook("SessionEnd", json!({"reason": "other"})));
    assert_eq!(pane.agent().unwrap(), held);
    // A record CrewDesk's MCP tool made is not the user's: the hooks take it over.
    set_source("crewdesk-mcp:1");
    assert!(pane.hook("SessionStart", json!({"source": "resume"})));
    assert_eq!(pane.agent().unwrap().source, claude_status::SOURCE);
}

#[cfg(windows)]
#[test]
fn process_detection_drops_the_record_of_a_claude_that_died() {
    let pane = HookPane::new();
    pane.hook("UserPromptSubmit", json!({"prompt": "go"}));
    // Detection saw it; the pane's shell has no such process any more.
    assert!(
        !lock(&pane.0)
            .panes
            .get_mut(&pane.1)
            .unwrap()
            .claude_hooks
            .process_gone(Some("claude"))
    );
    crate::agent_detection::refresh(&pane.0);
    assert!(pane.agent().is_some(), "one scan is not enough");
    crate::agent_detection::refresh(&pane.0);
    assert_eq!(pane.agent(), None);
}
