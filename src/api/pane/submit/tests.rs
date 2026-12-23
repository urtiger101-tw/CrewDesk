use super::composer::{
    KNOWN_COMPOSER_HINTS, claude_composer_row, composer_before, composer_cleared,
    composer_for_enter, composer_had_placeholder, empty_composer_row, known_hint_composer_row,
};
use super::*;
use unicode_width::UnicodeWidthStr;

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// A shared eight-character echo prefix gives no permission to press Enter.
    /// Wrapped rows preserve internal spaces and require the cursor at the end (dc7f09e).
    #[test]
    fn prop_submit_requires_every_visible_composer_row(
        first in "[a-z]{8,25}",
        left in "[a-z界]{1,14}",
        right in "[a-z字]{1,14}",
        padding in 1usize..5,
    ) {
        let continuation = format!("{left} {right}");
        let screen = format!("❯ {first}\n│ {continuation} │");
        let cursor = (1, u16::try_from(2 + continuation.width()).unwrap());
        let input = format!("{first}{}{continuation}", " ".repeat(padding));
        prop_assert!(composer_for_enter(&screen, cursor, &input, false).is_some());
        let changed = format!("{first} {left}{right}");
        prop_assert!(composer_for_enter(&screen, cursor, &changed, false).is_none());
        prop_assert!(composer_for_enter(&screen, (cursor.0, cursor.1 - 1), &input, false).is_none());
    }

    /// A single non-breaking space after the Claude prompt is a separator, with
    /// any subsequent spaces still part of the input (de0ff0a).
    #[test]
    fn prop_submit_claude_nbsp_is_a_single_separator(
        payload in "[a-z界]{1,28}",
        indentation in 0usize..8,
    ) {
        let screen = format!("────────\n{}❯\u{a0}{payload}\n────────", " ".repeat(indentation));
        let start = (indentation + 2) as u16;
        let cursor = (1, start + payload.width() as u16);
        prop_assert_eq!(claude_composer_row(&screen, cursor), Some((start, payload.as_str())));
        let padded = format!("────────\n{}❯\u{a0} {payload}\n────────", " ".repeat(indentation));
        prop_assert!(composer_for_enter(&padded, (1, cursor.1 + 1), &payload, false).is_none());
    }
}

#[test]
fn claude_composer_accepts_one_observed_separator_without_relaxing_exact_match() {
    for separator in [' ', '\u{a0}'] {
        let screen = format!("──────────\n❯{separator}/compact\n──────────");
        let cursor = (1, 10);
        assert_eq!(claude_composer_row(&screen, cursor), Some((2, "/compact")));
        assert!(composer_for_enter(&screen, cursor, "/compact", false).is_some());
        assert!(composer_for_enter(&screen, (1, 9), "/compact", false).is_none());
        let extra = format!("──────────\n❯{separator} /compact\n──────────");
        assert_ne!(claude_composer_row(&extra, (1, 11)).unwrap().1, "/compact");
    }
}

#[cfg(windows)]
#[test]
fn claude_compact_guarded_write_preserves_draft_and_rechecks_target() {
    fn screen(content: &str) -> String {
        format!(
            "\x1b[2J\x1b[H──────────\r\n❯ {content}\r\n──────────\x1b[2;{}H",
            content.chars().count() + 3
        )
    }
    let (mut state, _, _) = crate::server::mock_pane_state();
    let directory = std::env::temp_dir().join(format!(
        "crewdesk-compact-submit-{}-{}",
        std::process::id(),
        crate::claude_compact::now()
    ));
    let token = crate::claude_compact::fixture(&mut state, 9, directory.clone());
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let pane = state.panes.get_mut(&9).unwrap();
    pane.parser.process(screen("human draft").as_bytes());
    pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
        inner: Box::new(std::io::sink()),
        bytes: bytes.clone(),
    }))
    .unwrap();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let reset = {
        let mut st = lock(&shared);
        let r = st.claude_compact.panes.get_mut(&9).unwrap();
        r.worker = false;
        r.sample.as_ref().unwrap().resets_at
    };
    let report = |used_percentage| crate::claude_compact::Request::Report {
        pane: 9,
        token: token.clone(),
        session_id: "session-1".into(),
        used_percentage,
        resets_at: reset,
        observed_at_ms: crate::claude_compact::now_ms(),
    };
    crate::claude_compact::handle(&shared, report(95.0)).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    std::thread::sleep(Duration::from_millis(2));
    crate::claude_compact::handle(&shared, report(94.9)).unwrap();
    assert!(
        lock(&shared).claude_compact.panes[&9]
            .sample
            .as_ref()
            .unwrap()
            .eligible
    );
    assert!(bytes.lock().unwrap().is_empty());
    lock(&shared).panes.get_mut(&9).unwrap().parser.process(
        "\x1b[2J\x1b[H──────────\r\n❯ \r\n  hidden draft\r\n──────────\x1b[2;3H".as_bytes(),
    );
    std::thread::sleep(Duration::from_millis(250));
    assert!(
        bytes.lock().unwrap().is_empty(),
        "blank first line is not an empty multiline composer"
    );
    lock(&shared)
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(screen("").as_bytes());
    let deadline = Instant::now() + Duration::from_secs(3);
    while bytes.lock().unwrap().len() < 8 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(&*bytes.lock().unwrap(), b"/compact");
    lock(&shared)
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process("\x1b[2J\x1b[H──────────\r\n❯\u{a0}/compact\r\n──────────\x1b[2;11H".as_bytes());
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&shared).claude_compact.panes[&9].worker && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(&*bytes.lock().unwrap(), b"/compact\r");
    assert_eq!(
        lock(&shared).claude_compact.panes[&9].stage,
        "enter_delivered"
    );
    lock(&shared)
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(screen("").as_bytes());
    crate::claude_compact::handle(&shared, report(94.9)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&shared).claude_compact.panes[&9].worker && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        lock(&shared).claude_compact.panes[&9].stage,
        "enter_delivered"
    );
    assert_eq!(&*bytes.lock().unwrap(), b"/compact\r");

    {
        let mut st = lock(&shared);
        let last_enter = st.panes[&9].writer.last_enter();
        let r = st.claude_compact.panes.get_mut(&9).unwrap();
        r.sample.as_mut().unwrap().resets_at += 1;
        r.sample.as_mut().unwrap().input_enter = last_enter;
        r.worker = true;
        st.panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(screen("").as_bytes());
    }
    std::thread::sleep(Duration::from_millis(510));
    let worker_shared = shared.clone();
    let worker_token = token.clone();
    let worker =
        std::thread::spawn(move || submit_claude_compact(&worker_shared, 9, &worker_token));
    let deadline = Instant::now() + Duration::from_secs(3);
    while bytes.lock().unwrap().len() < 17 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let detected = lock(&shared)
        .panes
        .get_mut(&9)
        .unwrap()
        .detected_agent
        .take();
    assert!(worker.join().unwrap());
    assert_eq!(&*bytes.lock().unwrap(), b"/compact\r/compact");
    assert_eq!(
        lock(&shared).claude_compact.panes[&9].stage,
        "target_changed_before_enter"
    );

    let old_reset = {
        let mut st = lock(&shared);
        let last_enter = st.panes[&9].writer.last_enter();
        let r = st.claude_compact.panes.get_mut(&9).unwrap();
        let sample = r.sample.as_mut().unwrap();
        sample.resets_at += 1;
        sample.input_enter = last_enter;
        let reset = sample.resets_at;
        r.worker = true;
        let p = st.panes.get_mut(&9).unwrap();
        p.detected_agent = detected;
        p.parser.process(screen("").as_bytes());
        reset
    };
    std::thread::sleep(Duration::from_millis(510));
    let worker_shared = shared.clone();
    let worker_token = token.clone();
    let worker =
        std::thread::spawn(move || submit_claude_compact(&worker_shared, 9, &worker_token));
    let deadline = Instant::now() + Duration::from_secs(3);
    while bytes.lock().unwrap().len() < 25 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let report = |resets_at| crate::claude_compact::Request::Report {
        pane: 9,
        token: token.clone(),
        session_id: "session-1".into(),
        used_percentage: 95.0,
        resets_at,
        observed_at_ms: crate::claude_compact::now_ms(),
    };
    crate::claude_compact::handle(&shared, report(old_reset + 1)).unwrap();
    assert!(!worker.join().unwrap(), "new window keeps the worker alive");
    assert_eq!(&*bytes.lock().unwrap(), b"/compact\r/compact/compact");
    let Reply::Json(stale) = crate::claude_compact::handle(&shared, report(old_reset)).unwrap()
    else {
        panic!("expected JSON")
    };
    assert_eq!(stale["reason"], "stale_window");
    assert_eq!(
        lock(&shared).claude_compact.panes[&9]
            .sample
            .as_ref()
            .unwrap()
            .resets_at,
        old_reset + 1
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[cfg(windows)]
#[test]
fn claude_compact_waits_for_pending_human_input_and_cancels_on_new_input() {
    use std::io::{self, Write};
    use std::sync::mpsc;
    struct GateWriter {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        bytes: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        first: bool,
    }
    impl Write for GateWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.first {
                self.first = false;
                self.started.send(()).unwrap();
                self.release.recv().unwrap();
            }
            self.bytes.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (mut state, _, _) = crate::server::mock_pane_state();
    let directory = std::env::temp_dir().join(format!(
        "crewdesk-compact-input-{}-{}",
        std::process::id(),
        crate::claude_compact::now()
    ));
    let token = crate::claude_compact::fixture(&mut state, 9, directory.clone());
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let pane = state.panes.get_mut(&9).unwrap();
    pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(GateWriter {
        started: started_tx,
        release: release_rx,
        bytes: bytes.clone(),
        first: true,
    }))
    .unwrap();
    pane.parser
        .process("\x1b[2J\x1b[H──────────\r\n❯ \r\n──────────\x1b[2;3H".as_bytes());
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let human = lock(&shared).write_pane_checked(9, b"x").unwrap();
    started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(!submit_claude_compact(&shared, 9, &token));
    release_tx.send(()).unwrap();
    human.wait_timeout(Duration::from_secs(3)).unwrap();
    assert!(!submit_claude_compact(&shared, 9, &token));
    std::thread::sleep(Duration::from_millis(510));
    let worker_shared = shared.clone();
    let worker_token = token.clone();
    let worker =
        std::thread::spawn(move || submit_claude_compact(&worker_shared, 9, &worker_token));
    let deadline = Instant::now() + Duration::from_secs(3);
    while bytes.lock().unwrap().len() < 9 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(&*bytes.lock().unwrap(), b"x/compact");
    let human = lock(&shared).write_pane_checked(9, b"z").unwrap();
    human.wait_timeout(Duration::from_secs(3)).unwrap();
    lock(&shared)
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process("\x1b[2J\x1b[H──────────\r\n❯ /compact\r\n──────────\x1b[2;11H".as_bytes());
    assert!(worker.join().unwrap());
    assert_eq!(&*bytes.lock().unwrap(), b"x/compactz");
    assert_eq!(
        lock(&shared).claude_compact.panes[&9].stage,
        "input_changed_before_enter"
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn fix1_submit_wrapped_mock_sends_one_enter_and_observes_known_hint() {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let pane = state.panes.get_mut(&9).unwrap();
    pane.parser.process("\x1b[?2004h\x1b[2J\x1b[H› ".as_bytes());
    pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
        inner: Box::new(std::io::sink()),
        bytes: bytes.clone(),
    }))
    .unwrap();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let text = format!("{}complete!", "handoff ".repeat(34));
    let paste = format!("\x1b[200~{text}\x1b[201~");
    let worker_shared = shared.clone();
    let prompt = text.clone();
    let worker =
        std::thread::spawn(move || submit_checked(&worker_shared, 9, &prompt, Some(500)).unwrap());
    let deadline = Instant::now() + Duration::from_secs(3);
    while bytes.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "paste not observed");
        std::thread::sleep(Duration::from_millis(5));
    }
    {
        let mut state = lock(&shared);
        let parser = &mut state.panes.get_mut(&9).unwrap().parser;
        parser.process(format!("\x1b[2J\x1b[H› {text}").as_bytes());
        assert!(parser.screen().cursor_position().0 > 0, "prompt must wrap");
    }
    while bytes.lock().unwrap().len() == paste.len() {
        assert!(Instant::now() < deadline, "Enter not observed");
        std::thread::sleep(Duration::from_millis(5));
    }
    lock(&shared)
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process("\x1b[2J\x1b[H› Ask Codex to do anything\x1b[1;3H".as_bytes());
    let Reply::Json(reply) = worker.join().unwrap() else {
        panic!("expected JSON")
    };
    assert_eq!(reply["status"], "submitted", "{reply}");
    assert_eq!(reply["stage"], "enter_attempted");
    assert_eq!(*bytes.lock().unwrap(), format!("{paste}\r").as_bytes());
}

#[test]
fn fix1_submit_full_wrapped_multiline_and_boxed_input_authorizes_enter() {
    for (screen, cursor, text) in [
        (
            "history\n› Read docs/design/concepts/\n  brief.md and do exactly\n  what it says\n",
            (3, 14),
            "Read docs/design/concepts/brief.md and do exactly what it says",
        ),
        ("❯ hello\n  next\n", (1, 6), "hello\nnext"),
        (
            "│ › Read docs/design │\n│   /concepts/brief.md │\n",
            (1, 22),
            "Read docs/design/concepts/brief.md",
        ),
        ("› fix 中文\n  then test\n", (1, 11), "fix 中文\nthen test"),
        // A row boundary can hide a dropped space or split a word; the display
        // cannot tell these apart, and both are consistent with the pasted text.
        ("› rm -r\n  f\n", (1, 3), "rm -r f"),
        ("› rm -r\n  f\n", (1, 3), "rm -rf"),
    ] {
        assert!(
            composer_for_enter(screen, cursor, text, false).is_some_and(|c| c.exact),
            "{screen:?}"
        );
    }
}

#[test]
fn fix1_submit_reassembled_mismatch_and_wrong_cursor_stay_refused() {
    for (screen, cursor, text) in [
        ("› rm -rf\n", (0, 8), "rm -r f"),
        // Same characters once whitespace is ignored, but a different command.
        ("› rm\n  -rf\n", (1, 5), "rm -r f"),
        ("› hellonext\n", (0, 11), "hello\nnext"),
        ("› 12345678other\n", (0, 15), "12345678wanted"),
        (
            "› hello\npermission: press Enter to approve\n",
            (1, 34),
            "hello",
        ),
        ("› hello\n  different\n", (1, 11), "hello\nnext"),
        ("› hello\n  next\n", (1, 5), "hello\nnext"),
        ("› hello\n  next\n", (1, 7), "hello\nnext"),
        ("› hello\n❯ approve\n", (1, 9), "hello\napprove"),
        ("› different draft\n", (0, 17), "wanted draft"),
    ] {
        assert!(
            composer_for_enter(screen, cursor, text, false).is_none(),
            "{screen:?}"
        );
    }
}

#[test]
fn fix1_submit_placeholder_requires_pre_paste_transition_and_end_cursor() {
    let placeholder = "› [Pasted Content 1520 chars]\n";
    let end = 2 + "[Pasted Content 1520 chars]".width() as u16;
    assert!(!composer_had_placeholder("history\n› \n", (1, 2)));
    assert!(composer_had_placeholder(placeholder, (0, end)));
    assert!(composer_for_enter(placeholder, (0, end), "a long prompt", false).is_some());
    assert!(composer_for_enter(placeholder, (0, end), "a long prompt", true).is_none());
    assert!(composer_for_enter(placeholder, (0, end - 1), "a long prompt", false).is_none());
    for content in [
        "[Pasted text #1] [Pasted text #2]",
        "prefix [Pasted text #1]",
        "[Pasted text #1] trailing",
    ] {
        let screen = format!("› {content}\n");
        assert!(
            composer_for_enter(
                &screen,
                (0, 2 + content.width() as u16),
                "a long prompt",
                false
            )
            .is_none()
        );
    }
}

#[test]
fn fix1_submit_known_unboxed_hint_is_distinct_from_empty_input() {
    let before = composer_for_enter("› hello\n", (0, 7), "hello", false).unwrap();
    for hint in KNOWN_COMPOSER_HINTS {
        let line = format!("› {hint}");
        assert!(!empty_composer_row(&line));
        assert!(known_hint_composer_row(&line, 2));
        assert!(composer_cleared(
            &format!("{line}\n"),
            (0, 2),
            &before,
            "hello"
        ));
        assert!(!known_hint_composer_row(&line, 3));
        assert!(!known_hint_composer_row(&format!("│ {line} │"), 4));
    }
    assert!(!known_hint_composer_row("› An unknown rotating hint", 2));
    assert!(!known_hint_composer_row("› │", 2));
}

#[test]
fn guarded_submit_rejects_unbracketed_linebreaks_before_paste() {
    use std::sync::atomic::Ordering;
    let (state, bytes, _) = crate::server::mock_pane_state();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    for text in [
        "first\nsecond",
        "first\rsecond",
        "first\tsecond",
        "hello\x07",
    ] {
        assert!(submit_checked(&shared, 9, text, Some(0)).is_err());
        assert_eq!(bytes.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn guarded_submit_rejects_ambiguous_composer_without_enter() {
    use std::sync::atomic::Ordering;
    let (mut state, bytes, _) = crate::server::mock_pane_state();
    state
        .panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(b"\x1b[?2004h\x1b[2J\x1b[H\xe2\x80\xba 12345678other");
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let Reply::Json(reply) = submit_checked(&shared, 9, "12345678wanted", Some(0)).unwrap() else {
        panic!("expected JSON")
    };
    assert_eq!(reply["status"], "unconfirmed");
    assert_eq!(reply["stage"], "pasted");
    assert_eq!(reply["evidence"], "composer_target_not_confirmed");
    assert_eq!(
        bytes.load(Ordering::SeqCst),
        b"\x1b[200~12345678wanted\x1b[201~".len()
    );
}

#[test]
fn guarded_submit_leaves_partial_echo_unconfirmed_without_enter() {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let pane = state.panes.get_mut(&9).unwrap();
    pane.parser.screen_mut().set_size(10, 80);
    pane.parser
        .process("\x1b[?2004h\x1b[2J\x1b[H› hando".as_bytes());
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
        inner: Box::new(std::io::sink()),
        bytes: bytes.clone(),
    }))
    .unwrap();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let text = format!("{}complete", "handoff ".repeat(34));
    let paste = format!("\x1b[200~{text}\x1b[201~").into_bytes();
    let Reply::Json(reply) = submit_checked(&shared, 9, &text, Some(0)).unwrap() else {
        panic!("expected JSON")
    };
    assert_eq!(reply["status"], "unconfirmed");
    assert_eq!(reply["stage"], "pasted");
    assert_eq!(reply["evidence"], "composer_target_not_confirmed");
    assert_eq!(*bytes.lock().unwrap(), paste);
    // A later display update alone does not make another submit API call.
    let mut st = lock(&shared);
    st.panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(format!("\x1b[2J\x1b[H› {text}").as_bytes());
    let (screen, cursor) = capture(&mut st, 9).unwrap();
    assert!(composer_for_enter(&screen, cursor, &text, false).is_some_and(|c| c.exact));
    assert_eq!(*bytes.lock().unwrap(), paste);
}

#[test]
fn guarded_submit_cancels_enter_when_unreported_target_gains_an_agent() {
    use std::sync::atomic::Ordering;
    let (state, bytes, _) = crate::server::mock_pane_state();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let worker_shared = shared.clone();
    let worker =
        std::thread::spawn(move || submit_checked(&worker_shared, 9, "hello", Some(300)).unwrap());
    let deadline = Instant::now() + Duration::from_secs(2);
    while bytes.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    lock(&shared).panes.get_mut(&9).unwrap().agent = Some(crate::api::AgentInfo {
        instance: 2,
        source: "test".into(),
        agent: "codex".into(),
        state: crate::api::Status::Working,
        message: None,
        seq: None,
        name: None,
        resume: vec![],
    });
    let Reply::Json(reply) = worker.join().unwrap() else {
        panic!("expected JSON")
    };
    assert_eq!(reply["evidence"], "agent_changed_before_enter");
    assert_eq!(reply["stage"], "pasted");
    assert_eq!(bytes.load(Ordering::SeqCst), b"hello".len());
}

#[test]
fn submit_evidence_rejects_different_drafts_and_unrelated_prompt_rows() {
    assert!(empty_composer_row("› "));
    assert!(!empty_composer_row("› │"));
    assert!(!empty_composer_row("│ › │"));
    assert!(!empty_composer_row("› Ask Codex to do anything"));
    let before = composer_before("› hello\n", (0, 7), "hello").unwrap();
    assert!(before.exact);
    assert!(!composer_cleared("› goodbye\n", (0, 2), &before, "hello"));
    for (screen, cursor, text) in [
        ("› 12345678other\n", (0, 15), "12345678wanted"),
        ("› [Pasted Content 20 chars]\n", (0, 26), "hello"),
        (
            "› hello\npermission: press Enter to approve\n",
            (1, 7),
            "hello",
        ),
        ("› hello\n  next\n", (1, 6), "hello\nnext"),
    ] {
        assert!(!composer_before(screen, cursor, text).is_some_and(|c| c.exact));
    }
}

#[test]
fn composer_clear_requires_pasted_echo_then_empty_input_start() {
    let before = composer_before("old message\n› hello\n", (1, 7), "hello").unwrap();
    assert!(composer_cleared(
        "old message\n›\n",
        (1, 2),
        &before,
        "hello"
    ));
    assert!(composer_cleared(
        "old message\n› Ask Codex to do anything\n",
        (1, 2),
        &before,
        "hello"
    ));
    // Rotating placeholder hints and a composer that moved down are still cleared.
    assert!(composer_cleared(
        "old\n• Working (1s)\n› Find and fix a bug in @filename\n",
        (2, 2),
        &before,
        "hello"
    ));
    // Swallowed Enter: text remains and the cursor stays after it.
    assert!(!composer_cleared(
        "old message\n› hello\n",
        (1, 7),
        &before,
        "hello"
    ));
    assert!(!composer_cleared(
        "old message\n› hello\n",
        (1, 2),
        &before,
        "hello"
    ));
    // Cursor not at the input start, or not on a composer row.
    assert!(!composer_cleared(
        "old message\n›\n",
        (1, 5),
        &before,
        "hello"
    ));
    assert!(!composer_cleared(
        "old message\n›\n",
        (0, 2),
        &before,
        "hello"
    ));

    assert!(composer_before("› drafthello\n", (0, 12), "hello").is_none());
    assert!(composer_before("historical hello\n›\n", (1, 2), "hello").is_none());
    assert!(composer_before("› hello\n", (0, 2), "hello").is_none());
    assert!(composer_before("› hello\n", (0, 7), "hello\x07").is_none());
    assert!(composer_before("› hello\n", (0, 7), "hello\nnext").is_some());
}

#[test]
fn composer_recognizes_wrapped_boxed_and_placeholder_pastes() {
    let text = "Read docs/design/concepts/brief.md and do exactly what it says";
    let wrapped =
        "history\n› Read docs/design/concepts/\n  brief.md and do exactly\n  what it says\n";
    let codex = composer_before(wrapped, (3, 14), text).unwrap();
    assert!(composer_cleared(
        "history\n• Working (3s)\n\n› Ask Codex to do anything\n",
        (3, 2),
        &codex,
        text
    ));

    let boxed = "╭──────╮\n│ › Read docs/design │\n│   /concepts/brief.md │\n╰──────╯\n";
    let sigma = composer_before(boxed, (2, 22), text).unwrap();
    assert_eq!(sigma.input_col, 4);
    assert!(composer_cleared(
        "╭──╮\n│ ›          │\n╰──╯\n",
        (1, 4),
        &sigma,
        text
    ));
    assert!(!composer_cleared(boxed, (1, 4), &sigma, text));

    let placeholder = "› [Pasted Content 1520 chars]\n";
    assert!(composer_before(placeholder, (0, 29), text).is_some());
    let pasted = composer_before(placeholder, (0, 29), text).unwrap();
    assert!(!composer_cleared(placeholder, (0, 2), &pasted, text));
}
fn fixture(swallow: bool, wrapped: bool) {
    use std::io::{Read, Write};
    crossterm::terminal::enable_raw_mode().unwrap();
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{
            ENABLE_VIRTUAL_TERMINAL_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
            SetConsoleMode,
        };
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0;
        assert_ne!(GetConsoleMode(handle, &mut mode), 0);
        assert_ne!(
            SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_INPUT),
            0
        );
    }
    let mut out = std::io::stdout();
    write!(out, "\x1b[?2004h\x1b[2J\x1b[H› ").unwrap();
    out.flush().unwrap();
    let mut input = std::io::stdin().lock();
    let mut pending = Vec::new();
    let mut count = 0;
    let mut buffer = [0; 4096];
    while let Ok(length) = input.read(&mut buffer) {
        if length == 0 {
            break;
        }
        let mut redraw = false;
        for &byte in &buffer[..length] {
            pending.push(byte);
            if cfg!(windows) && byte != b'\r' {
                // ConPTY delivers this fixture's paste without the framing.
                // Render once per input batch, not every growing prefix.
                redraw = true;
            } else if pending.ends_with(b"\x1b[201~") {
                let payload = &pending[6..pending.len() - 6];
                write!(out, "\x1b[2J\x1b[H› {}", String::from_utf8_lossy(payload)).unwrap();
                out.flush().unwrap();
                pending.clear();
            } else if byte == b'\r' {
                count += 1;
                if !swallow {
                    if wrapped {
                        write!(out, "\x1b[2J\x1b[H› ").unwrap();
                    } else {
                        write!(out, "\r\x1b[2K› ").unwrap();
                    }
                }
                let cursor = if swallow { 8 } else { 3 };
                write!(out, "\x1b[2;1HENTERS={count}\x1b[1;{cursor}H").unwrap();
                out.flush().unwrap();
                pending.clear();
                redraw = false;
            }
        }
        if redraw {
            // Anchor the whole redraw; CR alone starts on a continuation row
            // after wrapping and leaves stale composer rows behind.
            write!(out, "\x1b[2J\x1b[H› {}", String::from_utf8_lossy(&pending)).unwrap();
            out.flush().unwrap();
        }
    }
}

#[test]
#[ignore = "subprocess PTY fixture"]
fn fixture_clear() {
    fixture(false, false);
}

#[test]
#[ignore = "subprocess PTY fixture"]
fn fixture_swallow() {
    fixture(true, false);
}

#[test]
#[ignore = "subprocess PTY fixture"]
fn fixture_wrapped() {
    fixture(false, true);
}

struct RecordingWriter {
    inner: Box<dyn std::io::Write + Send>,
    bytes: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}
impl std::io::Write for RecordingWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let count = self.inner.write(data)?;
        self.bytes.lock().unwrap().extend_from_slice(&data[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

struct FixtureGuard {
    shared: Shared,
    pane: usize,
}

impl Drop for FixtureGuard {
    fn drop(&mut self) {
        // Remove the private pane as well as its child, including on panic.
        // The reader owns Shared, so killing only the child can retain the PTY.
        lock(&self.shared).kill_pane(self.pane);
    }
}

fn spawn_fixture(
    name: &str,
) -> (
    Shared,
    usize,
    std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    FixtureGuard,
) {
    let mut st = crate::server::test_state();
    let executable = std::env::current_exe().unwrap();
    st.cfg.shell = Some(format!(
        "\"{}\" --ignored --nocapture --exact api::pane::submit::tests::{name}",
        executable.to_string_lossy().replace('\\', "/")
    ));
    let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
    let pane = lock(&shared).spawn_pane(&shared, 10, 80, None).unwrap();
    let guard = FixtureGuard {
        shared: shared.clone(),
        pane,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        {
            let st = lock(&shared);
            let screen = st.panes[&pane].parser.screen();
            if screen.bracketed_paste() && screen.contents().contains('›') {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "fixture did not enable bracketed paste"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut st = lock(&shared);
    let writer = std::mem::replace(
        &mut st.panes.get_mut(&pane).unwrap().writer,
        crate::server::input_writer::QueuedWriter::new(Box::new(std::io::sink())).unwrap(),
    );
    st.panes.get_mut(&pane).unwrap().writer =
        crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
            inner: Box::new(writer),
            bytes: bytes.clone(),
        }))
        .unwrap();
    drop(st);
    (shared, pane, bytes, guard)
}

/// Wait until the fixture child has echoed `text` into its composer. The production settle
/// is a fixed window; under load the echo can arrive after it, so the test waits explicitly.
fn wait_for_echo(shared: &Shared, pane: usize, text: &str) {
    let expected = format!("› {text}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let echoed = lock(shared).panes[&pane]
            .parser
            .screen()
            .contents()
            .contains(&expected);
        if echoed {
            return;
        }
        assert!(Instant::now() < deadline, "fixture did not echo {text:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Wait until the plain shell shows a prompt. Any earlier output is not proof the shell is
/// reading input, so typing before the prompt can race the shell's startup.
fn wait_for_prompt(shared: &Shared, pane: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let screen = lock(shared).panes[&pane].parser.screen().contents();
        let prompted = screen
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .is_some_and(|line| line.trim_end().ends_with(['>', '$', '#', '%']));
        if prompted {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "shell prompt not shown: {screen}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn bracketed_composer_clear_and_swallowed_enter() {
    for (fixture_name, expected) in [
        ("fixture_clear", "submitted"),
        ("fixture_swallow", "unconfirmed"),
    ] {
        let (shared, pane, bytes, _fixture) = spawn_fixture(fixture_name);
        let Reply::Json(reply) = submit_with_settle(&shared, pane, "hello", Some(250), |_| {
            wait_for_echo(&shared, pane, "hello")
        })
        .unwrap() else {
            panic!("expected json")
        };
        assert_eq!(reply["status"], expected, "{reply}");
        assert_eq!(*bytes.lock().unwrap(), b"\x1b[200~hello\x1b[201~\r");
        let mut st = lock(&shared);
        let screen = read_text(&mut st, pane, ReadSource::Visible, None).unwrap();
        assert!(screen.contains("ENTERS=1"), "{screen}");
        assert!(!screen.contains("ENTERS=2"), "{screen}");
    }
}

#[test]
fn bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted() {
    let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_wrapped");
    let text = format!("{}complete", "handoff ".repeat(34));
    assert_eq!(text.len(), 280);
    let Reply::Json(reply) = submit_with_settle(&shared, pane, &text, Some(250), |_| {
        // This positive case tests one-Enter delivery after the fixture has
        // rendered the draft, not a wall-clock scheduling guarantee. The
        // real API still sleeps; partial/late echoes have a separate test.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            {
                let mut st = lock(&shared);
                let (screen, cursor) = capture(&mut st, pane).unwrap();
                if composer_for_enter(&screen, cursor, &text, false).is_some_and(|c| c.exact) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "fixture did not render its paste: cursor={cursor:?}, screen={screen:?}"
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })
    .unwrap() else {
        panic!("expected JSON")
    };
    assert_eq!(reply["status"], "submitted", "{reply}; snapshot={:?}", {
        let mut st = lock(&shared);
        capture(&mut st, pane)
    });
    assert_eq!(reply["stage"], "enter_attempted");
    assert_eq!(
        *bytes.lock().unwrap(),
        format!("\x1b[200~{text}\x1b[201~\r").as_bytes()
    );
    let mut st = lock(&shared);
    let screen = read_text(&mut st, pane, ReadSource::Visible, None).unwrap();
    assert!(screen.contains("ENTERS=1"), "{screen}");
    assert!(!screen.contains("ENTERS=2"), "{screen}");
}

struct FailOnWrite {
    inner: Box<dyn std::io::Write + Send>,
    remaining: usize,
}
impl std::io::Write for FailOnWrite {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::Error::other("fixture write failed"));
        }
        self.remaining -= 1;
        self.inner.write(data)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[test]
fn write_failures_report_ambiguous_delivery_and_never_retry() {
    for (successful_writes, expected, expected_bytes) in [
        (0, "paste_write_failed", b"".as_slice()),
        (
            1,
            "enter_write_failed",
            b"\x1b[200~hello\x1b[201~".as_slice(),
        ),
    ] {
        let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_clear");
        {
            let mut st = lock(&shared);
            let p = st.panes.get_mut(&pane).unwrap();
            let writer = std::mem::replace(
                &mut p.writer,
                crate::server::input_writer::QueuedWriter::new(Box::new(std::io::sink())).unwrap(),
            );
            p.writer = crate::server::input_writer::QueuedWriter::new(Box::new(FailOnWrite {
                inner: Box::new(writer),
                remaining: successful_writes,
            }))
            .unwrap();
        }
        let Reply::Json(reply) = submit_with_settle(&shared, pane, "hello", Some(250), |_| {
            wait_for_echo(&shared, pane, "hello")
        })
        .unwrap() else {
            panic!("expected json")
        };
        assert_eq!(reply["status"], "unconfirmed");
        assert_eq!(reply["evidence"], expected);
        assert_eq!(*bytes.lock().unwrap(), expected_bytes);
    }
}

#[test]
fn closing_pane_after_paste_cancels_enter_without_holding_lock() {
    let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_clear");
    // The settle is gated on an explicit signal, not a timer: the pane is removed inside
    // the settle window however long the runner takes to schedule this thread.
    let (closed_tx, closed_rx) = std::sync::mpsc::channel::<()>();
    let worker_shared = shared.clone();
    let worker = std::thread::spawn(move || {
        submit_with_settle(&worker_shared, pane, "hello", Some(1000), |_| {
            closed_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("pane close signal did not arrive; settle may be holding the lock");
        })
        .unwrap()
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while bytes.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "paste did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut removed = lock(&shared).panes.remove(&pane).unwrap();
    let _ = removed.child.kill();
    let _ = closed_tx.send(());
    let Reply::Json(reply) = worker.join().unwrap() else {
        panic!("expected json")
    };
    assert_eq!(reply["status"], "unconfirmed");
    assert_eq!(reply["evidence"], "pane_closed_before_enter");
    assert_eq!(*bytes.lock().unwrap(), b"\x1b[200~hello\x1b[201~");
}

#[test]
fn daemon_rejects_out_of_range_before_paste() {
    let (shared, pane, bytes, _fixture) = spawn_fixture("fixture_clear");
    assert!(submit_checked(&shared, pane, "hello", Some(10001)).is_err());
    assert!(bytes.lock().unwrap().is_empty());
}

#[test]
fn plain_shell_fallback_delivers_without_bracketed_mode() {
    let mut st = crate::server::test_state();
    st.cfg.shell = Some(
        if cfg!(windows) {
            "cmd.exe /Q"
        } else {
            "/bin/sh"
        }
        .into(),
    );
    let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
    let pane = lock(&shared).spawn_pane(&shared, 12, 100, None).unwrap();
    wait_for_prompt(&shared, pane);
    let deadline = Instant::now() + Duration::from_secs(10);
    let Reply::Json(reply) = submit_checked(&shared, pane, "echo B1_SHELL_OK", Some(100)).unwrap()
    else {
        panic!("expected json")
    };
    assert_eq!(reply["status"], "unconfirmed");
    loop {
        let mut st = lock(&shared);
        let screen = read_text(&mut st, pane, ReadSource::Visible, None).unwrap();
        if screen.lines().any(|line| line.trim() == "B1_SHELL_OK") {
            let _ = st.panes.get_mut(&pane).unwrap().child.kill();
            break;
        }
        assert!(
            Instant::now() < deadline,
            "shell did not echo marker: {screen}"
        );
        drop(st);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn qa1846_boxed_submit_confirms_cleared_composer_after_one_enter() {
    for busy in [false, true] {
        let (mut state, _, _) = crate::server::mock_pane_state();
        let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let pane = state.panes.get_mut(&9).unwrap();
        pane.parser.screen_mut().set_size(4, 50);
        pane.parser.process(b"\x1b[?2004h");
        pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
            inner: Box::new(std::io::sink()),
            bytes: bytes.clone(),
        }))
        .unwrap();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let worker_shared = shared.clone();
        let worker = std::thread::spawn(move || {
            submit_with_settle(&worker_shared, 9, "hello", Some(0), |_| {
                let top = if busy {
                    format!("╭ working {}╮", "─".repeat(39))
                } else {
                    format!("╭{}╮", "─".repeat(48))
                };
                let bottom = if busy {
                    format!("╰ model {}╯", "─".repeat(41))
                } else {
                    format!("╰{}╯", "─".repeat(48))
                };
                let draft = format!("{top}\n│ › hello{}│\n{bottom}\n", " ".repeat(40));
                lock(&worker_shared)
                    .panes
                    .get_mut(&9)
                    .unwrap()
                    .parser
                    .process(
                        format!("\x1b[2J\x1b[H{}\x1b[2;10H", draft.replace('\n', "\r\n"))
                            .as_bytes(),
                    );
            })
            .unwrap()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while bytes.lock().unwrap().len() < b"\x1b[200~hello\x1b[201~\r".len() {
            assert!(Instant::now() < deadline, "Enter not observed");
            std::thread::sleep(Duration::from_millis(5));
        }
        let top = if busy {
            format!("╭ working {}╮", "─".repeat(39))
        } else {
            format!("╭{}╮", "─".repeat(48))
        };
        let bottom = if busy {
            format!("╰ model {}╯", "─".repeat(41))
        } else {
            format!("╰{}╯", "─".repeat(48))
        };
        let clear = format!("{top}\n│ › {}│\n{bottom}\n", " ".repeat(45));
        lock(&shared)
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .process(format!("\x1b[2J\x1b[H{}\x1b[2;5H", clear.replace('\n', "\r\n")).as_bytes());
        let Reply::Json(reply) = worker.join().unwrap() else {
            panic!("expected JSON")
        };
        assert_eq!(reply["status"], "submitted", "busy={busy}: {reply}");
        assert_eq!(reply["evidence"], "composer_cleared_display_heuristic");
        assert_eq!(*bytes.lock().unwrap(), b"\x1b[200~hello\x1b[201~\r");
    }
}

#[test]
fn qa1846_frame_evidence_requires_matched_complete_frame_and_empty_cells() {
    let top = format!("╭{}╮", "─".repeat(18));
    let bottom = format!("╰{}╯", "─".repeat(18));
    let draft = format!("{top}\n│ › hello{}│\n{bottom}\n", " ".repeat(10));
    let before = composer_for_enter(&draft, (1, 9), "hello", false).unwrap();
    let empty = format!("{top}\n│ › {}│\n{bottom}\n", " ".repeat(15));
    assert!(sigma_box_cleared(&empty, (1, 4), &before));
    for invalid in [
        format!("{top}\n│ › │{}│\n{bottom}\n", " ".repeat(14)),
        format!("{top}\n│ › {}││\n{bottom}\n", " ".repeat(14)),
        format!("{top}\n│ › draft{}│\n{bottom}\n", " ".repeat(10)),
        format!("{top}\n│ › {}│\n", " ".repeat(15)),
        format!("│ › {}│\n{bottom}\n", " ".repeat(15)),
        format!("╭{}╮\n│ › {}│\n{bottom}\n", "─".repeat(17), " ".repeat(15)),
        format!("{top}\n│ › {}│\n╰{}╯\n", " ".repeat(15), "─".repeat(17)),
        format!(
            "╭{}╮\n│ › {}│\n╰{}╯\n",
            " ".repeat(18),
            " ".repeat(15),
            " ".repeat(18)
        ),
        format!("{top}\n│ › {}┃\n{bottom}\n", " ".repeat(15)),
    ] {
        assert!(!sigma_box_cleared(&invalid, (1, 4), &before), "{invalid:?}");
    }
    assert!(!sigma_box_cleared(&empty, (1, 5), &before));
    let unboxed = composer_for_enter("› hello\n", (0, 7), "hello", false).unwrap();
    assert!(!sigma_box_cleared(&empty, (1, 4), &unboxed));
    let incomplete = composer_for_enter("│ › hello          │\n", (0, 9), "hello", false).unwrap();
    assert!(!sigma_box_cleared(&empty, (1, 4), &incomplete));

    let multiline = format!(
        "{top}\n│ › hello{}│\n│   world{}│\n{bottom}\n",
        " ".repeat(10),
        " ".repeat(10)
    );
    let before = composer_for_enter(&multiline, (2, 9), "hello\nworld", false).unwrap();
    assert!(sigma_box_cleared(&empty, (1, 4), &before));
}

#[test]
fn qa1846_regular_sigma_top_with_full_instruction_label_is_accepted() {
    let hint = " Enter 送出 · Alt-Enter 換行 · @ 檔案 · ! 指令 ";
    let top = format!("╭{}{}╮", "─".repeat(98 - hint.width()), hint);
    let bottom = format!("╰{}╯", "─".repeat(98));
    let draft = format!("{top}\n│ › hello{}│\n{bottom}\n", " ".repeat(90));
    let clear = format!("{top}\n│ › {}│\n{bottom}\n", " ".repeat(95));
    let before = composer_for_enter(&draft, (1, 9), "hello", false).unwrap();
    assert!(sigma_box_cleared(&clear, (1, 4), &before));
}

#[test]
fn submit_reads_crlf_as_a_newline_and_still_rejects_a_lone_carriage_return() {
    let (mut state, _, _) = crate::server::mock_pane_state();
    let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let pane = state.panes.get_mut(&9).unwrap();
    pane.parser.process("\x1b[?2004h\x1b[2J\x1b[H› ".as_bytes());
    pane.writer = crate::server::input_writer::QueuedWriter::new(Box::new(RecordingWriter {
        inner: Box::new(std::io::sink()),
        bytes: bytes.clone(),
    }))
    .unwrap();
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    for lone in ["first\rsecond", "first\r\r\nsecond", "first\n\r"] {
        assert!(submit_checked(&shared, 9, lone, Some(0)).is_err());
    }
    assert!(bytes.lock().unwrap().is_empty());
    submit_checked(&shared, 9, "first\r\nsecond", Some(0)).expect("CRLF is a newline");
    assert_eq!(*bytes.lock().unwrap(), b"\x1b[200~first\rsecond\x1b[201~");
}
