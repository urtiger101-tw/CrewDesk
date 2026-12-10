//! Reducer, snapshot and CLI tests. Pump and handler tests: `pump_tests.rs`.
use super::store::{Effects, Flags, NewRecord, Record};
use super::*;
use crate::api::ApiError;
use crewdesk_agent_protocol::{
    Event, PermissionKind, PermissionOption, PermissionRequest, Provider, ToolStatus, TurnOutcome,
    Usage,
};
use crewdesk_proto::agent_session::{
    EntryKind, MAX_DETAIL_BYTES, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_LABEL_CHARS, MAX_OPTIONS,
    MAX_PENDING, MAX_SESSION_BYTES, MAX_SESSIONS, MAX_SNAPSHOT_ENTRIES, MIN_FRAME_BYTES,
    SNAPSHOT_BUDGET_BYTES, SessionView,
};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub(super) fn record(id: u64, provider: Provider) -> Record {
    let caps = crewdesk_agent_protocol::codec(provider).capabilities();
    Record::new(NewRecord {
        id,
        provider,
        pane: Some(9),
        cwd: "C:/work".into(),
        approval: Approval::ReadOnly,
        model: None,
        enforces_read_only: caps.enforces_read_only,
        steer_supported: caps.steer_mid_turn,
        interrupt_supported: caps.interrupt,
        commands: None,
        stop: Arc::new(AtomicBool::new(false)),
    })
}

const READY: Flags = Flags {
    ready: true,
    running: false,
    hold_idle: false,
};
const RUNNING: Flags = Flags {
    ready: true,
    running: true,
    hold_idle: false,
};

fn feed(record: &mut Record, events: Vec<Event>) -> Effects {
    let mut effects = Effects::default();
    for event in events {
        record.apply(event, false, &mut effects);
    }
    effects
}

fn view(record: &Record) -> SessionView {
    record.view(usize::MAX)
}

fn journal_kinds(record: &mut Record) -> Vec<&'static str> {
    record.journal.drain(..).map(|(kind, _)| kind).collect()
}

pub(super) fn permission(id: &str) -> Event {
    Event::PermissionRequest(PermissionRequest {
        request_id: id.into(),
        questions: Vec::new(),
        tool: "Bash".into(),
        summary: "rm -rf target".into(),
        input: json!({"command": "rm -rf target"}),
        options: vec![
            PermissionOption {
                id: "allow_once".into(),
                label: "Allow once".into(),
                kind: PermissionKind::AllowOnce,
            },
            PermissionOption {
                id: "reject_once".into(),
                label: "Reject".into(),
                kind: PermissionKind::RejectOnce,
            },
        ],
    })
}

pub(super) fn turn_completed() -> Event {
    Event::TurnCompleted {
        turn_id: None,
        outcome: TurnOutcome::Completed,
        usage: Some(Usage {
            input_tokens: Some(10),
            output_tokens: Some(5),
            cost_usd: Some(0.01),
        }),
    }
}

fn delta(item: Option<&str>, text: &str) -> Event {
    Event::AssistantText {
        item_id: item.map(str::to_owned),
        text: text.into(),
        delta: true,
    }
}

fn complete(item: Option<&str>, text: &str) -> Event {
    Event::AssistantText {
        item_id: item.map(str::to_owned),
        text: text.into(),
        delta: false,
    }
}

#[test]
fn state_follows_protocol_events_only() {
    let mut r = record(1, Provider::Claude);
    assert_eq!(r.state, SessionState::Starting);
    assert!(!r.refresh(Flags::default()), "silence changes nothing");
    r.refresh(Flags {
        hold_idle: true,
        ..READY
    });
    assert_eq!(r.state, SessionState::Starting, "a first prompt holds idle");
    r.refresh(READY);
    assert_eq!(r.state, SessionState::Idle);
    feed(&mut r, vec![Event::TurnStarted { turn_id: None }]);
    assert_eq!(r.state, SessionState::Working);
    feed(&mut r, vec![permission("r1")]);
    assert_eq!(r.state, SessionState::Blocked);
    assert_eq!(view(&r).pending.len(), 1);
    feed(
        &mut r,
        vec![Event::PermissionResolved {
            request_id: "r1".into(),
        }],
    );
    assert_eq!(r.state, SessionState::Working);
    assert!(view(&r).pending.is_empty());
    feed(&mut r, vec![permission("r2")]);
    r.answered(
        "r2",
        "allow_once",
        &crewdesk_agent_protocol::Decision::Select {
            option_id: "allow_once".into(),
        },
    );
    assert_eq!(r.state, SessionState::Working);
    feed(&mut r, vec![turn_completed()]);
    assert_eq!(r.state, SessionState::Idle);
    let v = view(&r);
    let usage = v.usage.unwrap();
    assert_eq!(usage.input_tokens, Some(10));
    assert_eq!(v.entries.last().unwrap().kind, EntryKind::TurnEnd);
    assert_eq!(
        v.entries.last().unwrap().status.as_deref(),
        Some("completed")
    );
    let kinds = journal_kinds(&mut r);
    for kind in [
        "agent_session.started",
        "agent_session.state",
        "agent_session.permission",
        "agent_session.permission_answered",
        "agent_session.turn",
    ] {
        assert!(kinds.contains(&kind), "{kind}: {kinds:?}");
    }
    feed(
        &mut r,
        vec![Event::Error {
            message: "boom".into(),
            fatal: true,
        }],
    );
    assert_eq!(r.state, SessionState::Failed);
    assert_eq!(r.last_error.as_deref(), Some("boom"));
    assert!(journal_kinds(&mut r).contains(&"agent_session.ended"));
    // Terminal: later events change nothing.
    let before = view(&r);
    feed(
        &mut r,
        vec![Event::TurnStarted { turn_id: None }, delta(None, "x")],
    );
    assert_eq!(view(&r), before);
}

#[test]
fn journal_carries_identity_and_outcome_never_text() {
    let mut r = record(4, Provider::Claude);
    r.refresh(READY);
    r.user_prompt("secret prompt", false);
    feed(
        &mut r,
        vec![
            complete(None, "secret reply"),
            permission("r1"),
            turn_completed(),
        ],
    );
    for (kind, data) in r.journal.drain(..) {
        let text = data.to_string();
        assert!(!text.contains("secret"), "{kind}: {text}");
        assert!(!text.contains("rm -rf"), "{kind}: {text}");
        assert_eq!(data["session"], "s4", "{kind}");
    }
}

#[test]
fn eof_errors_describe_the_exit_without_failing_a_live_session() {
    let mut r = record(1, Provider::Codex);
    r.refresh(READY);
    let mut effects = Effects::default();
    r.apply(
        Event::Error {
            message: "agent closed its output".into(),
            fatal: true,
        },
        true,
        &mut effects,
    );
    assert_eq!(r.state, SessionState::Idle);
    assert_eq!(r.last_error.as_deref(), Some("agent closed its output"));
}

#[test]
fn deltas_merge_into_one_partial_entry_that_the_complete_message_replaces() {
    let mut r = record(1, Provider::Codex);
    feed(
        &mut r,
        vec![delta(Some("m1"), "Hel"), delta(Some("m1"), "lo")],
    );
    let v = view(&r);
    assert_eq!(v.entries.len(), 1);
    assert!(v.entries[0].partial);
    assert_eq!(v.entries[0].text, "Hello");
    let seq = v.entries[0].seq;
    // Reasoning streams separately and does not take over the assistant entry.
    feed(
        &mut r,
        vec![Event::Reasoning {
            item_id: Some("m1".into()),
            text: "thinking".into(),
            delta: true,
        }],
    );
    feed(&mut r, vec![complete(Some("m1"), "Hello, world")]);
    let v = view(&r);
    assert_eq!(v.entries.len(), 2);
    assert_eq!(v.entries[0].seq, seq, "the complete message keeps its seq");
    assert_eq!(v.entries[0].text, "Hello, world");
    assert!(!v.entries[0].partial);
    assert_eq!(v.entries[1].kind, EntryKind::Reasoning);
    assert!(v.entries[1].partial);
    // A complete message without earlier deltas is a new entry; seqs only grow.
    feed(&mut r, vec![complete(Some("m2"), "second")]);
    let v = view(&r);
    assert_eq!(v.entries.len(), 3);
    assert!(v.entries[2].seq > v.entries[1].seq);
    // Item-less deltas (Claude) merge too, and a turn end closes open streams.
    feed(
        &mut r,
        vec![delta(None, "a"), delta(None, "b"), turn_completed()],
    );
    let v = view(&r);
    let last_text = &v.entries[v.entries.len() - 2];
    assert_eq!(last_text.text, "ab");
    assert!(!last_text.partial);
    assert!(v.entries.iter().all(|e| !e.partial));
}

#[test]
fn blank_blocks_add_no_entry_and_never_blank_a_streamed_one() {
    let mut r = record(1, Provider::Claude);
    // A redacted thinking block: complete, empty text.
    feed(
        &mut r,
        vec![Event::Reasoning {
            item_id: None,
            text: String::new(),
            delta: false,
        }],
    );
    feed(&mut r, vec![complete(None, "  \n")]);
    assert!(view(&r).entries.is_empty());
    feed(
        &mut r,
        vec![delta(Some("m1"), "Hello"), complete(Some("m1"), "")],
    );
    let v = view(&r);
    assert_eq!(v.entries.len(), 1);
    assert_eq!(v.entries[0].text, "Hello");
    assert!(!v.entries[0].partial);
}

#[test]
fn transcript_is_bounded_and_sanitized() {
    let mut r = record(1, Provider::Claude);
    for n in 0..(MAX_ENTRIES + 25) {
        r.notice(EntryKind::Notice, &format!("note {n}"));
    }
    let v = view(&r);
    assert_eq!(v.entries.len(), MAX_ENTRIES);
    assert!(v.truncated);
    assert_eq!(v.entries[0].text, "note 25");
    assert!(v.entries.windows(2).all(|w| w[0].seq < w[1].seq));

    let mut r = record(2, Provider::Claude);
    let big = "界".repeat(MAX_ENTRY_BYTES);
    feed(&mut r, vec![complete(None, &big)]);
    let text = &view(&r).entries[0].text;
    assert!(text.len() <= MAX_ENTRY_BYTES);
    assert!(text.ends_with('…'));
    for _ in 0..(MAX_SESSION_BYTES / MAX_ENTRY_BYTES + 3) {
        feed(&mut r, vec![complete(None, &big)]);
    }
    let v = view(&r);
    let total: usize = v.entries.iter().map(|e| e.text.len()).sum();
    assert!(total <= MAX_SESSION_BYTES);
    assert!(v.truncated);

    let mut r = record(3, Provider::Claude);
    feed(
        &mut r,
        vec![
            complete(None, "a\u{1b}[31mred\u{1b}[0m\r\nb\tc\u{7}\u{202e}d"),
            Event::ToolCall {
                call_id: "c1".into(),
                name: "Ba\nsh\u{0}".into(),
                summary: "ls".into(),
                input: json!({}),
            },
            Event::ToolResult {
                call_id: "c1".into(),
                status: ToolStatus::Failed,
                output: Some("err".into()),
            },
            Event::SessionInfo {
                title: Some(format!("{}\nsecond", "t".repeat(500))),
            },
        ],
    );
    let v = view(&r);
    assert_eq!(v.entries[0].text, "ared\nb\tcd");
    assert_eq!(v.entries[1].name.as_deref(), Some("Ba…"));
    assert_eq!(v.entries[2].status.as_deref(), Some("failed"));
    let title = v.title.unwrap();
    assert!(title.chars().count() <= crewdesk_proto::agent_session::MAX_TITLE_CHARS);
    assert!(!title.contains('\n'));
}

#[test]
fn pending_permissions_options_and_detail_are_bounded() {
    let mut r = record(1, Provider::Codex);
    let mut events: Vec<Event> = (0..MAX_PENDING)
        .map(|n| permission(&format!("r{n}")))
        .collect();
    events.push(permission("extra"));
    let effects = feed(&mut r, events);
    assert_eq!(effects.deny, vec!["extra".to_owned()]);
    let v = view(&r);
    assert_eq!(v.pending.len(), MAX_PENDING);
    assert!(
        v.entries
            .iter()
            .any(|e| e.kind == EntryKind::Error && e.text.contains("Denied Bash")),
        "{:?}",
        v.entries
    );

    let mut r = record(2, Provider::Codex);
    let mut options: Vec<PermissionOption> = (0..10)
        .map(|n| PermissionOption {
            id: format!("o{n}"),
            label: "x".repeat(MAX_LABEL_CHARS * 2),
            kind: PermissionKind::AllowOnce,
        })
        .collect();
    options.insert(
        0,
        PermissionOption {
            id: "i".repeat(200),
            label: "too long id".into(),
            kind: PermissionKind::RejectOnce,
        },
    );
    feed(
        &mut r,
        vec![Event::PermissionRequest(PermissionRequest {
            request_id: "big".into(),
            questions: Vec::new(),
            tool: "commandExecution".into(),
            summary: "s".repeat(1000),
            input: json!({"command": "x".repeat(10_000)}),
            options,
        })],
    );
    let p = &view(&r).pending[0];
    assert_eq!(p.options.len(), MAX_OPTIONS);
    assert_eq!(
        p.options[0].id, "o0",
        "an id too long to pass back is dropped"
    );
    assert!(p.options[0].label.chars().count() <= MAX_LABEL_CHARS);
    assert!(p.summary.chars().count() <= MAX_LABEL_CHARS);
    assert!(p.detail.len() <= MAX_DETAIL_BYTES);
    assert!(p.detail.starts_with("{\n"), "pretty JSON");
    let snap = Snapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        sessions: vec![view(&r)],
    };
    assert!(snap.validate());
}

#[test]
fn steer_and_interrupt_reflect_what_the_codec_accepts_now() {
    let mut codex = record(1, Provider::Codex);
    codex.refresh(READY);
    codex.user_prompt("go", false);
    codex.refresh(RUNNING);
    let v = view(&codex);
    assert!(!v.can_steer && !v.can_interrupt, "turn id not known yet");
    feed(
        &mut codex,
        vec![Event::TurnStarted {
            turn_id: Some("t1".into()),
        }],
    );
    codex.refresh(RUNNING);
    let v = view(&codex);
    assert!(v.can_steer && v.can_interrupt);
    feed(&mut codex, vec![turn_completed()]);
    codex.refresh(READY);
    let v = view(&codex);
    assert!(!v.can_steer && !v.can_interrupt);

    let mut claude = record(2, Provider::Claude);
    claude.refresh(READY);
    claude.user_prompt("go", false);
    claude.refresh(RUNNING);
    let v = view(&claude);
    assert!(!v.can_steer, "claude has no mid-turn steer");
    assert!(v.can_interrupt);
}

fn store_with(records: Vec<Record>) -> Store {
    let last_id = records.iter().map(|r| r.id).max().unwrap_or(0);
    Store {
        revision: 1,
        published: 0,
        last_id,
        sessions: records,
    }
}

fn snapshot_size(snapshot: &Snapshot) -> usize {
    serde_json::to_vec(snapshot).unwrap().len()
}

#[test]
fn snapshot_is_a_bounded_valid_tail_and_read_keeps_everything() {
    let records: Vec<Record> = (1..=MAX_SESSIONS as u64)
        .map(|id| {
            let mut r = record(id, Provider::Codex);
            // Quotes and backslashes double when escaped: the budget counts serialized bytes.
            let chunk = "\"\\".repeat(MAX_ENTRY_BYTES / 4);
            for n in 0..MAX_ENTRIES {
                if n % 3 == 0 {
                    r.notice(EntryKind::Notice, &chunk);
                } else {
                    r.notice(EntryKind::Notice, &format!("short {n}"));
                }
            }
            for n in 0..MAX_PENDING {
                feed(&mut r, vec![permission(&format!("r{n}"))]);
            }
            r
        })
        .collect();
    let store = store_with(records);
    let newest = store.get(1).unwrap().view(1).entries[0].seq;
    for frame in [usize::MAX, SNAPSHOT_BUDGET_BYTES, MIN_FRAME_BYTES, 4096] {
        let snap = store.snapshot("epoch-1", frame);
        assert!(snap.validate(), "frame {frame}");
        assert!(
            snapshot_size(&snap) <= frame.min(SNAPSHOT_BUDGET_BYTES),
            "frame {frame}: {} bytes",
            snapshot_size(&snap)
        );
        assert_eq!(snap.daemon_epoch, "epoch-1");
        assert_eq!(snap.revision, store.revision());
        for s in &snap.sessions {
            assert!(s.entries.len() <= MAX_SNAPSHOT_ENTRIES);
            assert!(s.truncated);
            // A tail: the newest entry survives longest.
            if let Some(last) = s.entries.last() {
                assert_eq!(last.seq, newest);
            }
        }
        if frame >= MIN_FRAME_BYTES {
            assert_eq!(snap.sessions.len(), MAX_SESSIONS, "frame {frame}");
        }
    }
    let full = store.get(3).unwrap().view(usize::MAX);
    // `read` is not a snapshot: every kept entry (here the 512 KiB text cap dropped some).
    let kept: usize = full.entries.iter().map(|e| e.text.len()).sum();
    assert!(kept <= MAX_SESSION_BYTES && kept > MAX_SESSION_BYTES - MAX_ENTRY_BYTES);
    assert!(full.entries.len() > MAX_SNAPSHOT_ENTRIES);
    assert!(full.truncated);
}

#[test]
fn small_stores_are_not_trimmed() {
    let mut r = record(1, Provider::Claude);
    r.notice(EntryKind::Notice, "hello");
    let store = store_with(vec![r]);
    let snap = store.snapshot("e", SNAPSHOT_BUDGET_BYTES);
    assert_eq!(snap.sessions[0].entries.len(), 1);
    assert!(!snap.sessions[0].truncated);
}

#[test]
fn pane_removed_and_stop_all_mark_sessions_without_waiting() {
    let mut other = record(2, Provider::Codex);
    other.pane = Some(4);
    let mut paneless = record(3, Provider::Codex);
    paneless.pane = None;
    let mut store = store_with(vec![record(1, Provider::Claude), other, paneless]);
    let before = store.revision();
    store.pane_removed(9);
    assert!(store.revision() > before);
    let first = store.get(1).unwrap();
    assert_eq!(first.state, SessionState::Exited);
    assert!(
        first
            .control
            .stop
            .load(std::sync::atomic::Ordering::Acquire)
    );
    assert_eq!(store.get(2).unwrap().state, SessionState::Starting);
    let revision = store.revision();
    store.pane_removed(9);
    assert_eq!(store.revision(), revision, "already ended: no change");
    store.stop_all();
    assert!(
        store
            .sessions
            .iter()
            .all(|r| r.state == SessionState::Exited)
    );
    let journal = store.take_journal();
    assert!(
        journal
            .iter()
            .any(|(kind, pane, _)| *kind == "agent_session.ended" && *pane == Some(4))
    );
}

// --- CLI ---------------------------------------------------------------------------------

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn parse(list: &[&str]) -> Result<Request, ApiError> {
    cli::parse(list[0], &words(&list[1..]), "C:/base")
}

fn parse_err(list: &[&str]) -> ApiError {
    match parse(list) {
        Ok(request) => panic!("{list:?} should fail, got {request:?}"),
        Err(error) => error,
    }
}

#[test]
fn cli_parses_every_subcommand() {
    assert_eq!(
        parse(&["start", "codex"]).unwrap(),
        Request::Start {
            provider: "codex".into(),
            cwd: "C:/base".into(),
            model: None,
            approval: Approval::ReadOnly,
            pane: None,
            prompt: None,
            accept_unenforced: false,
        }
    );
    let Request::Start {
        cwd,
        model,
        approval,
        pane,
        prompt,
        accept_unenforced,
        ..
    } = parse(&[
        "start",
        "agy",
        "--cwd",
        "sub",
        "--model",
        "m-1",
        "--approval",
        "ask",
        "--allow-unenforced",
        "--pane",
        "p3",
        "--prompt",
        "-h is text here",
        "--json",
    ])
    .unwrap()
    else {
        panic!("start");
    };
    assert_eq!(
        std::path::Path::new(&cwd),
        std::path::Path::new("C:/base").join("sub")
    );
    assert_eq!(model.as_deref(), Some("m-1"));
    assert_eq!(approval, Approval::Ask);
    assert_eq!(pane, Some(3));
    assert_eq!(prompt.as_deref(), Some("-h is text here"));
    assert!(accept_unenforced);
    assert_eq!(parse(&["list", "--json"]).unwrap(), Request::List);
    assert_eq!(
        parse(&["read", "s2"]).unwrap(),
        Request::Read {
            session: "s2".into()
        }
    );
    assert_eq!(
        parse(&["prompt", "s1", "hello", "--epoch", "E1"]).unwrap(),
        Request::Prompt {
            session: "s1".into(),
            text: "hello".into(),
            epoch: Some("E1".into()),
        }
    );
    assert_eq!(
        parse(&["steer", "s1", "--", "--not an option"]).unwrap(),
        Request::Steer {
            session: "s1".into(),
            text: "--not an option".into(),
            epoch: None,
        }
    );
    assert_eq!(
        parse(&["respond", "s1", "r1", "--option", "allow_once"]).unwrap(),
        Request::Respond {
            session: "s1".into(),
            request_id: "r1".into(),
            decision: RespondDecision::Select {
                option_id: "allow_once".into()
            },
            epoch: None,
        }
    );
    assert_eq!(
        parse(&[
            "respond",
            "s1",
            "r1",
            "--deny",
            "--message",
            "no",
            "--epoch=E"
        ])
        .unwrap(),
        Request::Respond {
            session: "s1".into(),
            request_id: "r1".into(),
            decision: RespondDecision::Deny {
                message: Some("no".into())
            },
            epoch: Some("E".into()),
        }
    );
    assert_eq!(
        parse(&["respond", "s1", "r1", "--cancel"]).unwrap(),
        Request::Respond {
            session: "s1".into(),
            request_id: "r1".into(),
            decision: RespondDecision::Cancel,
            epoch: None,
        }
    );
    assert_eq!(
        parse(&["interrupt", "s1", "--epoch", "E"]).unwrap(),
        Request::Interrupt {
            session: "s1".into(),
            epoch: Some("E".into()),
        }
    );
    assert_eq!(
        parse(&["stop", "s7"]).unwrap(),
        Request::Stop {
            session: "s7".into(),
            epoch: None,
        }
    );
    assert_eq!(
        parse(&[
            "wait",
            "s1",
            "--state",
            "idle",
            "--state",
            "blocked",
            "--state",
            "idle",
            "--timeout",
            "250"
        ])
        .unwrap(),
        Request::Wait {
            session: "s1".into(),
            states: vec![SessionState::Idle, SessionState::Blocked],
            timeout_ms: 250,
        }
    );
    assert_eq!(
        parse(&["wait", "s1"]).unwrap(),
        Request::Wait {
            session: "s1".into(),
            states: vec![],
            timeout_ms: cli::DEFAULT_WAIT_MS,
        }
    );
}

#[test]
fn cli_answer_prefixes_use_pending_ids_and_preserve_repeated_values() {
    let q = |id: &str| crewdesk_agent_protocol::Question {
        id: id.into(),
        header: String::new(),
        question: id.into(),
        options: vec![],
        multi_select: true,
        allow_other: true,
        secret: false,
    };
    let both = [q("color"), q("size")];
    let resolved = |args: &[&str], questions: &[_]| {
        let Request::RespondAnswers {
            session,
            request_id,
            values,
            ..
        } = parse(args)?
        else {
            panic!("expected answer flags");
        };
        cli::resolve_answers(&session, &request_id, questions, values)
    };
    let expected = |v| RespondDecision::Answer {
        answers: serde_json::from_value(v).unwrap(),
    };
    assert_eq!(
        resolved(
            &[
                "respond",
                "s3",
                "r7",
                "--answer",
                "size=L",
                "--answer=color=b=lue",
                "--answer",
                "size=S"
            ],
            &both
        )
        .unwrap(),
        expected(json!({"color":["b=lue"],"size":["L","S"]}))
    );
    for value in ["blue", "unknown=blue", "=blue"] {
        assert_eq!(
            resolved(&["respond", "s3", "r7", "--answer", value], &both[..1]).unwrap(),
            expected(json!({"color":[value]}))
        );
        let err = resolved(&["respond", "s3", "r7", "--answer", value], &both).unwrap_err();
        assert_eq!(err.code, "invalid_argument");
        assert_eq!(
            err.message,
            "s3 r7 is waiting on 2 questions (color, size); give --answer ID=VALUE for each"
        );
    }
    for other in [
        "--option=allow_once",
        "--cancel",
        "--deny",
        "--message=reason",
    ] {
        assert!(parse(&["respond", "s1", "r1", "--answer=blue", other]).is_err());
    }
}

#[test]
fn cli_rejects_bad_usage_and_recognizes_help() {
    for bad in [
        &["start"][..],
        &["start", "nope"],
        &["start", "claude", "codex"],
        &["start", "claude", "--approval", "yolo"],
        &["start", "claude", "--pane", "x1"],
        &["start", "claude", "--prompt", " "],
        &["start", "claude", "--cwd", ""],
        &["start", "claude", "--model"],
        &["start", "claude", "--bogus"],
        &["start", "claude", "--allow-unenforced=yes"],
        &["list", "extra"],
        &["read"],
        &["read", "p1"],
        &["read", "s0x"],
        &["prompt", "s1"],
        &["prompt", "s1", "  "],
        &["prompt", "s1", "a", "b"],
        &["prompt", "s1", "a", "--epoch", "x", "--epoch", "y"],
        &["steer", "x", "a"],
        &["respond", "s1", "r1"],
        &["respond", "s1", "r1", "--deny", "--cancel"],
        &["respond", "s1", "r1", "--option", "a", "--deny"],
        &["respond", "s1", "r1", "--cancel", "--message", "m"],
        &["respond", "s1", "--option", "a"],
        &["interrupt"],
        &["stop", "s1", "s2"],
        &["wait", "s1", "--state", "done"],
        &["wait", "s1", "--timeout", "-1"],
        &["wait", "s1", "--timeout", "99999999999"],
        &["frobnicate"],
    ] {
        let error = parse_err(bad);
        assert_eq!(error.code, "invalid_argument", "{bad:?}: {error:?}");
    }
    for help in [
        &["help"][..],
        &["--help"],
        &["start", "--help"],
        &["respond", "s1", "-h"],
    ] {
        assert_eq!(parse_err(help).code, cli::HELP_CODE, "{help:?}");
    }
}

#[test]
fn api_cli_routes_agent_session_and_localizes_the_cwd() {
    let args = words(&["agent-session", "start", "codex", "--cwd", "rel"]);
    let request = crate::api::cli::parse(&args, None).unwrap();
    let crate::api::Request::AgentSession(Request::Start { cwd, .. }) = &request else {
        panic!("{request:?}");
    };
    assert_eq!(cwd, "rel", "the shared parser is pure");
    let here = std::env::temp_dir();
    let crate::api::Request::AgentSession(Request::Start { cwd, .. }) =
        cli::localize(request, &here)
    else {
        panic!("localize keeps the request");
    };
    assert_eq!(std::path::Path::new(&cwd), here.join("rel"));
    let missing = crate::api::cli::parse(&words(&["agent-session", "start", "codex"]), None)
        .map(|r| cli::localize(r, &here))
        .unwrap();
    let crate::api::Request::AgentSession(Request::Start { cwd, .. }) = missing else {
        panic!("start");
    };
    assert_eq!(std::path::Path::new(&cwd), here);
    for help in [
        &["agent-session"][..],
        &["agent-session", "--help"],
        &["agent-session", "wait", "s1", "--help"],
    ] {
        assert_eq!(
            crate::api::cli::parse(&words(help), None).unwrap_err(),
            crate::api::cli::HELP,
            "{help:?}"
        );
    }
    let usage = crate::api::cli::parse(&words(&["agent-session", "read"]), None).unwrap_err();
    assert!(usage.contains("agent-session read sN"), "{usage}");
}
