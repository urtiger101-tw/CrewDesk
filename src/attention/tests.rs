use super::*;
use crate::agent_detection::Detection;
use crate::api::{AgentInfo, Request, Status, agent, pane_json};
use crate::server::{Shared, mock_pane_state};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// A keyword embedded in a word cannot create an attention hint (5ccd485).
    #[test]
    fn prop_attention_requires_prompt_word_boundaries(prefix in "[a-z]{1,20}", suffix in "[a-z0-9]{1,12}") {
        let allow = format!("{prefix}allow?");
        let numbered = format!("❯ 1. yes{suffix}");
        let operator = format!("{prefix}> 1. yes");
        prop_assert_eq!(classify(&[&allow, &numbered, &operator]), None);
        let prompt = format!("{prefix} finished. Allow?");
        prop_assert_eq!(classify(&[&allow, &prompt]), Some("allow"));
    }
}

fn detected(kind: &str) -> Detection {
    Detection {
        agent: kind.into(),
        process_id: 4242,
        executable: format!("{kind}.exe"),
        evidence: "windows-descendant-process",
    }
}

fn setup_pane_with_text(text: &str, quiet: Duration, detected_agent: Option<Detection>) -> Shared {
    let (mut st, _, _) = mock_pane_state();
    let pane = st.panes.get_mut(&9).unwrap();
    pane.parser = crate::server::PaneParser::new_with_callbacks(12, 80, 100, Default::default());
    pane.parser.process(text.as_bytes());
    pane.last_output = Instant::now() - quiet;
    pane.detected_agent = detected_agent;
    pane.agent = None;
    pane.attention = false;
    Arc::new(Mutex::new(st))
}

fn attention_events(shared: &Shared) -> Vec<serde_json::Value> {
    let reply = crate::events::handle(
        shared,
        crate::events::Request::Read {
            after: 0,
            limit: 100,
            epoch: None,
            timeout_ms: 0,
            kinds: vec!["pane.attention".into()],
            pane: None,
        },
    )
    .unwrap();
    let crate::api::Reply::Json(val) = reply else {
        panic!("expected JSON events reply");
    };
    val["events"].as_array().unwrap().clone()
}

#[test]
fn classify_matches_confirm_prompts_only_in_tail() {
    assert_eq!(classify(&["Continue? [y/N]"]), Some("yes-no"));
    assert_eq!(classify(&["Overwrite (Y/n)"]), Some("yes-no"));
    assert_eq!(classify(&["Deploy [Yes/No]"]), Some("yes-no"));
    assert_eq!(classify(&["Run bash command? Allow?"]), Some("allow"));
    assert_eq!(classify(&["Do you want to proceed?"]), Some("allow"));
    assert_eq!(
        classify(&["PRESS ENTER TO CONTINUE..."]),
        Some("press-enter")
    );
    assert_eq!(classify(&["  ❯ 1. Yes"]), Some("numbered-yes"));
    assert_eq!(classify(&["│ > 1. Yes, allow once"]), Some("numbered-yes"));

    // False positives must not match.
    assert_eq!(classify(&["Did the swallow?"]), None);
    assert_eq!(classify(&["❯ 1. Yesterday"]), None);
    assert_eq!(classify(&["1. Yes without marker"]), None);
    assert_eq!(classify(&["ordinary shell output"]), None);

    // Trailing blank lines do not push a prompt out of the 6-row non-empty tail.
    let with_blanks = [
        "Do you want to proceed?",
        "row 2",
        "row 3",
        "row 4",
        "row 5",
        "row 6",
        "",
        "   ",
    ];
    assert_eq!(classify(&with_blanks), Some("allow"));

    // A 7th non-empty line pushes the prompt outside the tail.
    let outside_tail = [
        "Do you want to proceed?",
        "row 2",
        "row 3",
        "row 4",
        "row 5",
        "row 6",
        "row 7",
    ];
    assert_eq!(classify(&outside_tail), None);
}

#[test]
fn copilot_selection_needs_a_visible_prompt_body_and_paired_keys() {
    for screen in [
        "Allow Copilot to read the directory?\r\n  Allow once\r\nEnter to select · Esc to cancel",
        "Permission required\r\n1. Allow once\r\n2. Deny\r\nEnter select · Esc cancel",
        "│ ❯ 2. Always allow │\r\n│ Esc cancel │\r\n│ ENTER TO CONFIRM │",
        "Which task?\r\n│ Esc cancel · Tab to switch │\r\n│ Enter to select │",
        "Which test should run?\r\n↑↓ navigate • Enter to submit, Esc cancel",
        "› Run unit tests\r\nEsc to cancel | Enter accept",
        "Which profile?\r\nEn\r\nter sel\r\nect · Es\r\nc cancel",
        "◉ Waiting for background agents\r\nUse this tool?\r\nEnter to select · Esc to cancel",
    ] {
        let shared =
            setup_pane_with_text(screen, Duration::from_secs(5), Some(detected("copilot")));
        refresh(&shared);
        let state = lock(&shared);
        let pane = &state.panes[&9];
        assert_eq!(
            pane.prompt_hint.map(|h| h.rule),
            Some("copilot-selection"),
            "{screen}"
        );
        assert_eq!(agent::status(pane, &state.cfg), Status::Blocked, "{screen}");
    }
}

#[test]
fn copilot_working_banners_footer_help_and_old_scrollback_do_not_block() {
    for screen in [
        "Enter select · Esc cancel",
        "Which file?\r\nEsc to cancel",
        "Which file?\r\nEnter to submit",
        "Which file?\r\nThe guide says Enter to select · Esc cancel",
        "Which file?\r\nEnter to select ·\r\nChecking the workspace\r\n· Esc cancel",
        "Which file?\r\nEnter select · ↑↓ navigate\r\nChecking files\r\nEsc cancel",
        "Which file?\r\nEnter select\r\n\r\nEsc cancel",
        "Which file?\r\n1\r\n2\r\n3\r\n4\r\n5\r\nEnter select · Esc cancel",
        "Plan · ⠋ Waiting for background agents · Esc to cancel",
        "❯ 1. Yes\r\nPlan · ◎ Waiting for background agents\r\nEsc to cancel",
        "Allow?\r\n● Loading files (esc esc interrupt)",
        "Allow?\r\nPlan · ⠋ Reading files (Esc to cancel)",
        "Which file?\r\nEnter select · Esc cancel\r\n◉ Reading files\r\n· 16 KiB (ctrl+c interrupt)",
    ] {
        let shared =
            setup_pane_with_text(screen, Duration::from_secs(5), Some(detected("copilot")));
        refresh(&shared);
        let state = lock(&shared);
        let pane = &state.panes[&9];
        assert_eq!(pane.prompt_hint, None, "{screen}");
        assert_eq!(agent::status(pane, &state.cfg), Status::Idle, "{screen}");
    }
}

#[test]
fn copilot_selection_respects_process_kind_quiet_time_and_output_generation() {
    let screen = "Use this tool?\r\nEnter to confirm · Esc to cancel";
    for (kind, quiet) in [(Some("codex"), 5), (None, 5), (Some("copilot"), 0)] {
        let shared = setup_pane_with_text(screen, Duration::from_secs(quiet), kind.map(detected));
        refresh(&shared);
        assert!(attention_events(&shared).is_empty(), "{kind:?}, {quiet}");
    }
    let shared = setup_pane_with_text(screen, Duration::from_secs(5), Some(detected("copilot")));
    refresh(&shared);
    refresh(&shared);
    {
        let mut state = lock(&shared);
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser
            .process("\r\nPlan · ◉ Waiting for background agents".as_bytes());
        pane.last_output = Instant::now();
        assert_eq!(agent::status(&state.panes[&9], &state.cfg), Status::Working);
    }
    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0]["data"],
        json!({"pane":"p9", "rule":"copilot-selection", "active":true})
    );
    assert_eq!(
        events[1]["data"],
        json!({"pane":"p9", "rule":"copilot-selection", "active":false})
    );
}

#[test]
fn scrolled_away_prompt_is_ignored() {
    let mut text = String::from("Run tool? Allow?\r\n");
    for i in 1..=20 {
        text.push_str(&format!("normal output line {i}\r\n"));
    }
    let shared = setup_pane_with_text(&text, Duration::from_secs(5), Some(detected("claude")));
    refresh(&shared);
    let st = lock(&shared);
    let pane = &st.panes[&9];
    assert_eq!(pane.prompt_hint, None);
    assert_eq!(agent::status(pane, &st.cfg), Status::Idle);
    assert_eq!(
        pane_json(&st, 9).unwrap()["attention_hint"],
        serde_json::Value::Null
    );
}

#[test]
fn hint_requires_quiet_and_detected_agent() {
    // Plain shell pane (no detected_agent): never gets a hint even when quiet.
    let plain = setup_pane_with_text("Proceed? [y/n]", Duration::from_secs(5), None);
    refresh(&plain);
    {
        let st = lock(&plain);
        assert_eq!(st.panes[&9].prompt_hint, None);
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Idle);
    }

    // Detected agent, not yet quiet enough (< attention-quiet-ms = 3000ms).
    let noisy = setup_pane_with_text(
        "Proceed? [y/n]",
        Duration::from_millis(2000),
        Some(detected("claude")),
    );
    refresh(&noisy);
    {
        let st = lock(&noisy);
        assert_eq!(st.panes[&9].prompt_hint, None);
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Idle);
    }

    // attention-quiet-ms smaller than busy_secs is clamped to the busy window.
    {
        let mut st = lock(&noisy);
        st.cfg.busy_secs = 2.5;
        st.cfg.attention_quiet_ms = 500;
        assert_eq!(quiet_window(&st.cfg), Duration::from_millis(2500));
    }
    refresh(&noisy);
    assert_eq!(lock(&noisy).panes[&9].prompt_hint, None);

    // Detected agent + quiet >= quiet_window: gets hint, status becomes Blocked,
    // pane_json exposes attention_hint, and agent prompt still refuses unreported panes.
    {
        let mut st = lock(&noisy);
        st.panes.get_mut(&9).unwrap().last_output = Instant::now() - Duration::from_secs(4);
    }
    refresh(&noisy);
    {
        let st = lock(&noisy);
        let pane = &st.panes[&9];
        assert_eq!(pane.prompt_hint.map(|h| h.rule), Some("yes-no"));
        assert_eq!(agent::status(pane, &st.cfg), Status::Blocked);
        let pj = pane_json(&st, 9).unwrap();
        assert_eq!(pj["status"], "blocked");
        assert_eq!(
            pj["attention_hint"],
            json!({"source": "prompt-heuristic", "rule": "yes-no"})
        );
    }
    let prompt_err = crate::api::handle(
        &noisy,
        Request::AgentPrompt {
            target: crate::api::Target::Pane(9),
            text: "yes".into(),
            wait: None,
        },
    )
    .unwrap_err();
    assert_eq!(prompt_err.code, "agent_not_found");
}

/// Regression for review finding 5: a hint re-detected on a *new* output generation must end the
/// previous generation and activate the new one, even when the rule is unchanged.
#[test]
fn attention_same_rule_output_must_emit_edges() {
    let shared = setup_pane_with_text("Allow?", Duration::from_secs(5), Some(detected("claude")));
    {
        let mut st = lock(&shared);
        // Zero windows so the test drives output generations directly instead of sleeping.
        st.cfg.busy_secs = 0.0;
        st.cfg.attention_quiet_ms = 0;
    }

    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(
        events[0]["data"],
        json!({"pane": "p9", "rule": "allow", "active": true})
    );

    // Newer output invalidates the stored hint immediately (no reader-thread cooperation)...
    {
        let mut st = lock(&shared);
        st.panes.get_mut(&9).unwrap().last_output = Instant::now();
        assert_eq!(st.panes[&9].active_prompt_hint(&st.cfg), None);
    }
    // ...and the next refresh re-detects the same rule on the new generation. Subscribers must
    // see the old generation end and the new one start.
    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(
        events.len(),
        3,
        "same rule on a new generation lost its edges: {events:?}"
    );
    assert_eq!(
        events[1]["data"],
        json!({"pane": "p9", "rule": "allow", "active": false})
    );
    assert_eq!(
        events[2]["data"],
        json!({"pane": "p9", "rule": "allow", "active": true})
    );

    // Repeated refreshes on the same generation still emit nothing.
    refresh(&shared);
    refresh(&shared);
    assert_eq!(attention_events(&shared).len(), 3);

    // A different rule on yet another generation ends the old generation, then activates the new.
    {
        let mut st = lock(&shared);
        let pane = st.panes.get_mut(&9).unwrap();
        pane.parser.process(b"\r\nContinue? [y/n]");
        pane.last_output = Instant::now();
    }
    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 5, "{events:?}");
    assert_eq!(
        events[3]["data"],
        json!({"pane": "p9", "rule": "allow", "active": false})
    );
    assert_eq!(
        events[4]["data"],
        json!({"pane": "p9", "rule": "yes-no", "active": true})
    );
}

#[test]
fn new_output_invalidates_hint() {
    let shared = setup_pane_with_text("❯ 1. Yes", Duration::from_secs(5), Some(detected("claude")));
    refresh(&shared);
    {
        let st = lock(&shared);
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Blocked);
        assert!(st.panes[&9].prompt_hint.is_some());
    }

    // Simulate the reader thread recording new output (without calling refresh yet).
    {
        let mut st = lock(&shared);
        st.panes.get_mut(&9).unwrap().last_output = Instant::now();
        let pane = &st.panes[&9];
        // Immediate invalidation: no reader-thread change needed.
        assert_eq!(pane.active_prompt_hint(&st.cfg), None);
        assert_eq!(agent::status(pane, &st.cfg), Status::Working);
        assert_eq!(
            pane_json(&st, 9).unwrap()["attention_hint"],
            serde_json::Value::Null
        );
    }

    // Next refresh clears the stored hint and emits the inactive edge.
    refresh(&shared);
    assert_eq!(lock(&shared).panes[&9].prompt_hint, None);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["data"]["active"], true);
    assert_eq!(events[1]["data"]["active"], false);
}

#[test]
fn explicit_report_outranks_hint() {
    let shared = setup_pane_with_text(
        "Do you want to proceed?",
        Duration::from_secs(5),
        Some(detected("claude")),
    );
    refresh(&shared);
    {
        let st = lock(&shared);
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Blocked);
    }

    // Explicit report arrives: reported status always wins immediately.
    {
        let mut st = lock(&shared);
        st.panes.get_mut(&9).unwrap().agent = Some(AgentInfo {
            instance: 1,
            source: "hook".into(),
            agent: "claude".into(),
            state: Status::Working,
            message: None,
            seq: Some(1),
            name: None,
            resume: vec![],
        });
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Working);
        assert_eq!(
            pane_json(&st, 9).unwrap()["attention_hint"],
            serde_json::Value::Null
        );
    }

    // Refresh clears the obsolete hint because an explicit report is present.
    refresh(&shared);
    assert_eq!(lock(&shared).panes[&9].prompt_hint, None);
}

#[test]
fn heuristic_off_clears_hints() {
    let shared = setup_pane_with_text(
        "Press Enter to continue",
        Duration::from_secs(5),
        Some(detected("codex")),
    );
    refresh(&shared);
    assert_eq!(
        lock(&shared).panes[&9].prompt_hint.map(|h| h.rule),
        Some("press-enter")
    );

    {
        let mut st = lock(&shared);
        st.cfg.set("attention-heuristic", "off").unwrap();
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Idle);
    }
    refresh(&shared);
    {
        let st = lock(&shared);
        assert_eq!(st.panes[&9].prompt_hint, None);
        assert_eq!(agent::status(&st.panes[&9], &st.cfg), Status::Idle);
    }
    let events = attention_events(&shared);
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0]["data"],
        json!({"pane": "p9", "rule": "press-enter", "active": true})
    );
    assert_eq!(
        events[1]["data"],
        json!({"pane": "p9", "rule": "press-enter", "active": false})
    );
}

#[test]
fn attention_event_fires_once_per_edge() {
    let shared = setup_pane_with_text("Allow?", Duration::from_secs(5), Some(detected("claude")));
    // Repeated ticks while active must emit only one event.
    refresh(&shared);
    refresh(&shared);
    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["pane_id"], "p9");
    assert_eq!(
        events[0]["data"],
        json!({"pane": "p9", "rule": "allow", "active": true})
    );

    // Clearing the prompt and refreshing repeatedly emits only one inactive edge.
    {
        let mut st = lock(&shared);
        let pane = st.panes.get_mut(&9).unwrap();
        pane.parser =
            crate::server::PaneParser::new_with_callbacks(12, 80, 100, Default::default());
        pane.parser.process(b"all done\r\n");
        // A screen replaced without new output reaches the hub as a new pane revision, as
        // the parser recovery path reports it. A screen nothing reported is not re-read.
        st.desktop.pane_changed(9, (12, 80), false, true);
    }
    refresh(&shared);
    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[1]["data"],
        json!({"pane": "p9", "rule": "allow", "active": false})
    );

    // Re-entering produces one new active edge.
    {
        let mut st = lock(&shared);
        st.panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(b"Continue? [y/n]\r\n");
        st.desktop.pane_changed(9, (12, 80), false, false);
    }
    refresh(&shared);
    refresh(&shared);
    let events = attention_events(&shared);
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[2]["data"],
        json!({"pane": "p9", "rule": "yes-no", "active": true})
    );
}

#[test]
fn a_quiet_screen_is_read_once_until_something_changes_it() {
    let shared = setup_pane_with_text(
        "Run? [y/n]",
        Duration::from_secs(5),
        Some(detected("claude")),
    );
    let reads = || SCREEN_READS.with(std::cell::Cell::get);
    let before = reads();
    for _ in 0..4 {
        refresh(&shared);
    }
    assert_eq!(reads() - before, 1);
    assert!(lock(&shared).panes[&9].prompt_hint.is_some());
    assert_eq!(attention_events(&shared).len(), 1);

    // A resize reaches the hub as a new revision, without new output.
    {
        let mut st = lock(&shared);
        st.panes
            .get_mut(&9)
            .unwrap()
            .parser
            .screen_mut()
            .set_size(12, 60);
        st.desktop.pane_changed(9, (12, 60), false, false);
    }
    refresh(&shared);
    refresh(&shared);
    assert_eq!(reads() - before, 2);
    assert_eq!(attention_events(&shared).len(), 1);

    // New output is judged again once it is quiet.
    {
        let mut st = lock(&shared);
        let pane = st.panes.get_mut(&9).unwrap();
        pane.parser
            .process(b"\r\nbuilding\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6");
        pane.last_output = Instant::now() - Duration::from_secs(5);
        st.desktop.pane_changed(9, (12, 60), false, false);
    }
    refresh(&shared);
    refresh(&shared);
    assert_eq!(reads() - before, 3);
    assert_eq!(lock(&shared).panes[&9].prompt_hint, None);
}
