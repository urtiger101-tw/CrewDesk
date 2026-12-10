use super::super::canvas::{Hit, Pointer};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use crate::desktop_model::{AgentSessionsFrame, accept_agent_sessions};
use acme_core::Scene;
use crewdesk_proto::agent_session::{MAX_ENTRY_BYTES, UsageView};

fn entry(seq: u64, kind: EntryKind, text: &str) -> Entry {
    Entry {
        seq,
        kind,
        ref_id: None,
        name: None,
        text: text.into(),
        status: None,
        partial: false,
    }
}

fn option(id: &str, kind: OptionKind) -> OptionView {
    OptionView {
        id: id.into(),
        label: format!("label {id}"),
        kind,
    }
}

fn request(id: &str) -> PermissionView {
    PermissionView {
        request_id: id.into(),
        questions: Vec::new(),
        tool: "Bash".into(),
        summary: "rm -rf build".into(),
        detail: "rm -rf build\nand then more".into(),
        options: vec![
            option("a", OptionKind::AllowOnce),
            option("aa", OptionKind::AllowAlways),
            option("r", OptionKind::RejectOnce),
            option("ra", OptionKind::RejectAlways),
        ],
    }
}

fn session(id: &str, pane: Option<u64>) -> SessionView {
    SessionView {
        id: id.into(),
        provider: "claude".into(),
        title: Some("Fix the build".into()),
        pane_id: pane,
        cwd: "C:/work".into(),
        state: SessionState::Working,
        session_id: None,
        model: Some("opus".into()),
        enforces_read_only: true,
        approval: "ask".into(),
        can_steer: false,
        can_interrupt: true,
        entries: vec![entry(1, EntryKind::User, "hello")],
        truncated: false,
        pending: vec![],
        usage: Some(UsageView {
            input_tokens: Some(1),
            output_tokens: Some(2),
            cost_usd: None,
        }),
        last_error: None,
    }
}

fn blocked(id: &str, pane: Option<u64>, request_id: &str) -> SessionView {
    SessionView {
        state: SessionState::Blocked,
        pending: vec![request(request_id)],
        ..session(id, pane)
    }
}

fn snapshot(epoch: &str, revision: u64, sessions: Vec<SessionView>) -> Snapshot {
    Snapshot {
        daemon_epoch: epoch.into(),
        revision,
        sessions,
    }
}

fn gui(hub: &str, connection: ConnectionState, snapshot: Snapshot) -> GuiState {
    GuiState {
        active_hub: hub.into(),
        connection,
        agent_sessions: Some(Arc::new(snapshot)),
        ..Default::default()
    }
}

fn local(snapshot: Snapshot) -> GuiState {
    gui("local", ConnectionState::Connected, snapshot)
}

const FRAMES: [(u64, [f32; 4]); 2] = [
    (1, [0.0, 0.0, 900.0, 700.0]),
    (2, [900.0, 0.0, 120.0, 100.0]),
];

/// One frame as the host runs it: take the snapshot, then note what the cards show.
fn resync(cards: &mut Cards, state: &GuiState, now: Instant) {
    cards.sync(state, now);
    cards.track(&FRAMES, Some(1), now);
}

fn cards_with(state: &GuiState, now: Instant) -> Cards {
    let mut cards = Cards::default();
    resync(&mut cards, state, now);
    cards
}

fn later(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

// ── Transcript text ────────────────────────────────────────────────────────────────────

fn tones(lines: &[Line]) -> Vec<Tone> {
    lines.iter().map(|l| l.tone).collect()
}

#[test]
fn every_entry_kind_renders_and_reasoning_is_one_collapsed_line() {
    let long_reasoning = "think ".repeat(300);
    let entries = vec![
        entry(1, EntryKind::User, "do it"),
        entry(2, EntryKind::Reasoning, &long_reasoning),
        Entry {
            name: Some("Bash".into()),
            ..entry(3, EntryKind::Tool, "ls -la")
        },
        Entry {
            status: Some("completed".into()),
            ..entry(4, EntryKind::ToolResult, "a\nb")
        },
        entry(5, EntryKind::Assistant, "done"),
        entry(6, EntryKind::Notice, "heads up"),
        entry(7, EntryKind::Error, "boom"),
        Entry {
            status: Some("completed".into()),
            ..entry(8, EntryKind::TurnEnd, "10 in / 20 out")
        },
    ];
    let lines = transcript_lines(&entries, false, 40, false);
    let of = |seq| lines.iter().filter(|l| l.seq == seq).count();
    assert_eq!(of(2), 1, "reasoning never expands");
    assert!(lines.iter().any(|l| l.seq == 2 && l.text.starts_with("▸ ")));
    assert!(!lines.iter().any(|l| l.text.contains("think think")));
    assert!(lines.iter().any(|l| l.text == "› do it"));
    assert!(lines.iter().any(|l| l.text == "⚙ Bash: ls -la"));
    assert!(lines.iter().any(|l| l.text.starts_with("↳ completed: a")));
    assert!(lines.iter().any(|l| l.text == "• heads up"));
    assert!(lines.iter().any(|l| l.text == "✗ boom"));
    assert!(lines.iter().any(|l| l.text.starts_with("─ turn completed")));
    assert_eq!(
        tones(&lines).iter().filter(|t| **t == Tone::Danger).count(),
        1
    );
}

#[test]
fn partial_entries_stream_and_complete_ones_do_not() {
    let mut partial = entry(1, EntryKind::Assistant, "typing");
    partial.partial = true;
    let lines = transcript_lines(&[partial.clone()], false, 40, false);
    assert!(lines[0].text.ends_with('▍'));
    partial.partial = false;
    let lines = transcript_lines(&[partial], false, 40, false);
    assert_eq!(lines[0].text, "typing");
    let mut thinking = entry(2, EntryKind::Reasoning, "x");
    thinking.partial = true;
    assert!(
        transcript_lines(&[thinking], false, 40, false)[0]
            .text
            .ends_with('▍')
    );
}

#[test]
fn a_truncated_tail_starts_with_the_older_entries_marker() {
    let lines = transcript_lines(&[entry(41, EntryKind::User, "x")], true, 40, false);
    assert_eq!(lines[0].seq, 0);
    assert!(lines[0].text.contains("older entries hidden"));
    let lines = transcript_lines(&[entry(41, EntryKind::User, "x")], false, 40, false);
    assert!(
        !lines
            .iter()
            .any(|l| l.text.contains("older entries hidden"))
    );
}

#[test]
fn long_tool_output_is_capped_and_wide_text_wraps_by_cells() {
    let output = (0..100).map(|i| format!("line {i}\n")).collect::<String>();
    let lines = transcript_lines(
        &[entry(1, EntryKind::ToolResult, &output)],
        false,
        40,
        false,
    );
    assert_eq!(lines.len(), MAX_RESULT_LINES);
    assert!(lines.last().unwrap().text.ends_with('…'));
    let wide = "漢".repeat(30);
    let lines = transcript_lines(&[entry(1, EntryKind::Assistant, &wide)], false, 20, false);
    assert_eq!(lines.len(), 3, "30 double-width cells at 20 columns");
    assert!(lines.iter().all(|l| l.text.chars().count() <= 10));
}

#[test]
fn control_characters_never_reach_the_painter() {
    let lines = transcript_lines(
        &[entry(1, EntryKind::Assistant, "a\u{1b}[31mred\u{7}\tb")],
        false,
        40,
        false,
    );
    assert_eq!(lines[0].text, "a[31mred b");
}

// ── Scrolling ──────────────────────────────────────────────────────────────────────────

fn numbered(count: u64) -> Vec<Line> {
    (1..=count)
        .map(|seq| Line {
            seq,
            tone: Tone::Normal,
            text: format!("entry {seq}"),
        })
        .collect()
}

#[test]
fn the_view_sticks_to_the_bottom_until_the_operator_scrolls_up() {
    let mut lines = numbered(20);
    assert_eq!(window(&lines, 5, None), 15..20);
    lines.extend(numbered(25).split_off(20));
    assert_eq!(window(&lines, 5, None), 20..25, "follows new output");
    let anchor = scrolled(&lines, 5, None, 3).expect("scrolled up leaves the bottom");
    assert_eq!(window(&lines, 5, Some(anchor)), 17..22);
}

#[test]
fn a_scrolled_view_keeps_its_position_when_entries_arrive() {
    let lines = numbered(20);
    let anchor = scrolled(&lines, 5, None, 6);
    let before = window(&lines, 5, anchor);
    assert_eq!(lines[before.start].seq, 10);
    let mut more = lines.clone();
    more.extend(numbered(30).split_off(20));
    let after = window(&more, 5, anchor);
    assert_eq!(more[after.start].seq, 10, "same entry on top");
}

#[test]
fn scrolling_back_to_the_bottom_resumes_following() {
    let lines = numbered(20);
    let up = scrolled(&lines, 5, None, 4);
    assert!(up.is_some());
    assert_eq!(scrolled(&lines, 5, up, -2), scrolled(&lines, 5, None, 2));
    assert_eq!(scrolled(&lines, 5, up, -4), None);
    assert_eq!(scrolled(&lines, 5, up, -100), None);
    assert_eq!(scrolled(&lines, 50, None, 3), None, "everything fits");
}

#[test]
fn an_anchor_inside_a_long_entry_survives_rewrapping_by_its_row_offset() {
    let mut lines = vec![Line {
        seq: 1,
        tone: Tone::Normal,
        text: "first".into(),
    }];
    lines.extend((0..10).map(|i| Line {
        seq: 2,
        tone: Tone::Normal,
        text: format!("long {i}"),
    }));
    lines.push(Line {
        seq: 3,
        tone: Tone::Normal,
        text: "last".into(),
    });
    let anchor = scrolled(&lines, 3, None, 4).expect("scrolled");
    assert_eq!(anchor.seq, 2);
    assert_eq!(anchor.skip, 4);
    assert_eq!(window(&lines, 3, Some(anchor)).start, 5);
}

#[test]
fn an_anchor_whose_entry_was_dropped_falls_back_to_the_oldest_newer_entry() {
    let lines = numbered(30).split_off(10);
    let gone = Anchor { seq: 5, skip: 0 };
    assert_eq!(window(&lines, 4, Some(gone)).start, 0);
    let newer = Anchor { seq: 99, skip: 0 };
    assert_eq!(window(&lines, 4, Some(newer)).start, 16, "bottom");
}

#[test]
fn the_wheel_scrolls_a_card_and_latest_returns() {
    let mut s = session("s1", Some(1));
    s.entries = (1..=40)
        .map(|n| entry(n, EntryKind::Assistant, &format!("m{n}")))
        .collect();
    let state = local(snapshot("e", 1, vec![s]));
    let mut cards = cards_with(&state, Instant::now());
    assert!(cards.scroll("s1", 6, 40, 3));
    assert!(cards.card("s1").unwrap().anchor.is_some());
    assert!(cards.scroll("s1", 6, 40, -3));
    assert!(cards.card("s1").unwrap().anchor.is_none());
    cards.scroll("s1", 6, 40, 5);
    cards.jump_latest("s1");
    assert!(cards.card("s1").unwrap().anchor.is_none());
}

// ── Which session shows where ──────────────────────────────────────────────────────────

fn card_ids(found: &[(u64, &SessionView)]) -> Vec<(u64, String)> {
    found.iter().map(|(p, s)| (*p, s.id.clone())).collect()
}

#[test]
fn one_card_per_pane_and_it_is_the_newest_session() {
    let sessions = vec![
        session("s9", Some(1)),
        session("s10", Some(1)),
        session("s2", Some(2)),
    ];
    let found = newest_per_pane(&sessions, &[1, 2], None);
    assert_eq!(
        card_ids(&found),
        [(1, "s10".to_owned()), (2, "s2".to_owned())],
        "s10 is newer than s9"
    );
    let reversed = vec![sessions[1].clone(), sessions[0].clone()];
    assert_eq!(
        card_ids(&newest_per_pane(&reversed, &[1], None)),
        [(1, "s10".to_owned())]
    );
}

#[test]
fn a_session_without_a_pane_floats_over_the_focused_pane() {
    let sessions = vec![session("s1", None), session("s2", Some(7))];
    let found = newest_per_pane(&sessions, &[3, 7], Some(3));
    assert_eq!(
        card_ids(&found),
        [(3, "s1".to_owned()), (7, "s2".to_owned())]
    );
    assert!(newest_per_pane(&sessions[..1], &[3], None).is_empty());
}

#[test]
fn a_pane_that_is_not_on_screen_shows_no_card() {
    let sessions = vec![session("s1", Some(9))];
    assert!(newest_per_pane(&sessions, &[1, 2], Some(1)).is_empty());
}

// ── Button rules ───────────────────────────────────────────────────────────────────────

#[test]
fn only_the_once_options_become_buttons() {
    let p = request("r1");
    let ids: Vec<&str> = answer_options(&p).iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["a", "r"]);
    let mut only_always = request("r2");
    only_always
        .options
        .retain(|o| matches!(o.kind, OptionKind::AllowAlways | OptionKind::RejectAlways));
    assert!(answer_options(&only_always).is_empty());
}

#[test]
fn buttons_need_a_local_unfocused_armed_unanswered_request() {
    assert!(buttons_enabled(true, false, true, false));
    assert!(
        !buttons_enabled(false, false, true, false),
        "LAN is read-only"
    );
    assert!(
        !buttons_enabled(true, true, true, false),
        "prompt has focus"
    );
    assert!(!buttons_enabled(true, false, false, false), "not armed yet");
    assert!(
        !buttons_enabled(true, false, true, true),
        "already answering"
    );
}

#[test]
fn a_request_arms_300_ms_after_it_first_appears() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    assert!(!cards.armed("s1", "r1", t0));
    assert!(!cards.armed("s1", "r1", later(t0, 299)));
    assert!(cards.armed("s1", "r1", later(t0, 300)));
    assert!(cards.arming_pending(later(t0, 100)));
    assert!(!cards.arming_pending(later(t0, 300)));
    // A later revision with the same request does not restart the delay ...
    let same = local(snapshot("e", 2, vec![blocked("s1", Some(1), "r1")]));
    resync(&mut cards, &same, later(t0, 1000));
    assert!(cards.armed("s1", "r1", later(t0, 1000)));
    // ... a new request does.
    let newer = local(snapshot("e", 3, vec![blocked("s1", Some(1), "r2")]));
    resync(&mut cards, &newer, later(t0, 2000));
    assert!(!cards.armed("s1", "r2", later(t0, 2100)));
    assert!(cards.armed("s1", "r2", later(t0, 2300)));
    assert!(
        !cards.armed("s1", "r1", later(t0, 2300)),
        "the old one is gone"
    );
}

#[test]
fn answering_sends_the_epoch_and_request_id_it_was_shown_for() {
    let t0 = Instant::now();
    let state = local(snapshot("e7", 4, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    assert!(!cards.answer("s1", "r1", "a", later(t0, 100)), "too early");
    assert!(cards.take_outbox().is_empty());
    assert!(cards.answer("s1", "r1", "a", later(t0, 400)));
    let out = cards.take_outbox();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].job, Job::Respond("r1".into()));
    assert_eq!(
        out[0].request,
        Request::Respond {
            session: "s1".into(),
            request_id: "r1".into(),
            decision: RespondDecision::Select {
                option_id: "a".into()
            },
            epoch: Some("e7".into()),
        }
    );
}

#[test]
fn an_answer_is_refused_unless_it_matches_what_is_shown_now() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    let now = later(t0, 400);
    assert!(!cards.answer("s1", "r0", "a", now), "another request id");
    assert!(!cards.answer("s1", "r1", "aa", now), "an always-option");
    assert!(!cards.answer("s1", "r1", "ra", now), "an always-option");
    assert!(!cards.answer("s1", "r1", "nope", now), "not offered");
    assert!(!cards.answer("s9", "r1", "a", now), "no such session");
    assert!(cards.take_outbox().is_empty());
    assert!(cards.answer("s1", "r1", "r", now));
    assert!(
        !cards.answer("s1", "r1", "a", now),
        "one answer per request while it is in flight"
    );
    assert_eq!(cards.take_outbox().len(), 1);
}

#[test]
fn the_newest_pending_request_is_the_one_shown_and_answerable() {
    let t0 = Instant::now();
    let mut s = blocked("s1", Some(1), "old");
    s.pending.push(request("new"));
    let state = local(snapshot("e", 1, vec![s]));
    let mut cards = cards_with(&state, t0);
    let now = later(t0, 400);
    assert!(!cards.answer("s1", "old", "a", now));
    assert!(cards.answer("s1", "new", "a", now));
}

#[test]
fn answers_are_disabled_while_the_prompt_field_has_focus() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    let now = later(t0, 400);
    cards.focus("s1");
    assert!(cards.typing());
    assert!(!cards.answer("s1", "r1", "a", now));
    assert!(cards.blur());
    assert!(cards.answer("s1", "r1", "a", now));
}

#[test]
fn a_lan_or_disconnected_view_cannot_act_at_all() {
    let t0 = Instant::now();
    let snap = snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]);
    for state in [
        gui("lan-1", ConnectionState::Connected, snap.clone()),
        gui("local", ConnectionState::Disconnected, snap.clone()),
    ] {
        let mut cards = cards_with(&state, t0);
        let now = later(t0, 400);
        assert!(!cards.can_act());
        assert!(!cards.answer("s1", "r1", "a", now));
        cards.focus("s1");
        assert!(!cards.typing());
        assert!(!cards.interrupt("s1"));
        assert!(!cards.stop("s1"));
        assert!(cards.take_outbox().is_empty());
    }
}

#[test]
fn losing_the_local_connection_drops_the_prompt_focus() {
    let t0 = Instant::now();
    let snap = snapshot("e", 1, vec![session("s1", Some(1))]);
    let mut cards = cards_with(&local(snap.clone()), t0);
    cards.focus("s1");
    assert!(cards.typing());
    cards.sync(&gui("local", ConnectionState::Disconnected, snap), t0);
    assert!(!cards.typing());
}

#[test]
fn stop_reads_dismiss_on_an_ended_session() {
    assert_eq!(stop_label(false, SessionState::Working), "Stop");
    assert_eq!(stop_label(false, SessionState::Blocked), "Stop");
    assert_eq!(stop_label(false, SessionState::Exited), "Dismiss");
    assert_eq!(stop_label(false, SessionState::Failed), "Dismiss");
}

#[test]
fn prompt_interrupt_and_stop_carry_the_epoch() {
    let t0 = Instant::now();
    let state = local(snapshot("e3", 1, vec![session("s1", Some(1))]));
    let mut cards = cards_with(&state, t0);
    cards.focus("s1");
    assert!(!cards.submit_prompt(), "an empty prompt is not sent");
    cards.field_mut().unwrap().text = "  fix it  ".into();
    assert!(cards.submit_prompt());
    assert!(!cards.submit_prompt(), "one prompt in flight at a time");
    assert!(cards.interrupt("s1"));
    assert!(cards.stop("s1"));
    let out = cards.take_outbox();
    assert_eq!(
        out.iter().map(|o| o.request.clone()).collect::<Vec<_>>(),
        [
            Request::Prompt {
                session: "s1".into(),
                text: "fix it".into(),
                epoch: Some("e3".into())
            },
            Request::Interrupt {
                session: "s1".into(),
                epoch: Some("e3".into())
            },
            Request::Stop {
                session: "s1".into(),
                epoch: Some("e3".into())
            },
        ]
    );
}

#[test]
fn interrupt_needs_a_session_that_can_be_interrupted_and_ended_sessions_have_no_prompt() {
    let t0 = Instant::now();
    let mut idle = session("s1", Some(1));
    idle.can_interrupt = false;
    let mut over = session("s2", Some(2));
    over.state = SessionState::Exited;
    let state = local(snapshot("e", 1, vec![idle, over]));
    let mut cards = cards_with(&state, t0);
    assert!(!cards.interrupt("s1"));
    cards.focus("s2");
    assert!(!cards.typing(), "an ended session takes no prompt");
    assert!(cards.stop("s2"), "stop on an ended session removes it");
}

#[test]
fn action_results_settle_the_card_and_failures_show_inline() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![session("s1", Some(1))]));
    let mut cards = cards_with(&state, t0);
    cards.focus("s1");
    cards.field_mut().unwrap().text = "hello".into();
    cards.field_mut().unwrap().caret = 5;
    cards.submit_prompt();
    let tx = cards.done_sender();
    tx.send(Done {
        session: "s1".into(),
        job: Job::Prompt,
        result: Err(describe("stale_epoch", "stale")),
    })
    .unwrap();
    assert!(cards.poll());
    let card = cards.card("s1").unwrap();
    assert_eq!(card.prompt.text, "hello", "a failed prompt is kept");
    assert!(!card.prompt_busy);
    assert!(card.error.as_deref().unwrap().contains("stale_epoch"));
    assert!(card.error.as_deref().unwrap().contains("restarted"));
    cards.submit_prompt();
    tx.send(Done {
        session: "s1".into(),
        job: Job::Prompt,
        result: Ok(()),
    })
    .unwrap();
    assert!(cards.poll());
    let card = cards.card("s1").unwrap();
    assert_eq!(card.prompt.text, "");
    assert_eq!(card.error, None, "the next action clears the old failure");
    tx.send(Done {
        session: "gone".into(),
        job: Job::Stop,
        result: Err("late".into()),
    })
    .unwrap();
    assert!(
        cards.poll(),
        "a late answer for a removed session is harmless"
    );
}

#[test]
fn a_failed_answer_unlocks_the_buttons_again() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    let now = later(t0, 400);
    assert!(cards.answer("s1", "r1", "a", now));
    let job = cards.take_outbox().pop().unwrap().job;
    cards
        .done_sender()
        .send(Done {
            session: "s1".into(),
            job,
            result: Err("boom".into()),
        })
        .unwrap();
    cards.poll();
    assert_eq!(cards.card("s1").unwrap().error.as_deref(), Some("boom"));
    assert!(cards.answer("s1", "r1", "r", now));
}

#[test]
fn a_new_daemon_epoch_forgets_every_card_state() {
    let t0 = Instant::now();
    let mut cards = cards_with(
        &local(snapshot("e1", 5, vec![blocked("s1", Some(1), "r1")])),
        t0,
    );
    cards.focus("s1");
    cards.card_mut("s1").error = Some("x".into());
    let previous_hub = cards.done_sender();
    resync(
        &mut cards,
        &local(snapshot("e2", 1, vec![blocked("s1", Some(1), "r1")])),
        later(t0, 1000),
    );
    assert!(!cards.typing());
    assert_eq!(cards.card("s1").map(|c| c.error.clone()), None);
    assert!(
        !cards.armed("s1", "r1", later(t0, 1100)),
        "armed again from zero"
    );
    assert_eq!(cards.epoch(), Some("e2"));
    assert!(
        previous_hub
            .send(Done {
                session: "s1".into(),
                job: Job::Respond("r1".into()),
                result: Ok(()),
            })
            .is_err(),
        "a late completion cannot unlock a reused request id in this epoch"
    );
}

#[test]
fn a_hub_without_a_snapshot_shows_nothing() {
    let t0 = Instant::now();
    let mut cards = cards_with(&local(snapshot("e", 1, vec![session("s1", Some(1))])), t0);
    assert!(cards.snapshot().is_some());
    cards.sync(&GuiState::default(), t0);
    assert!(cards.snapshot().is_none());
}

// ── Received snapshots ─────────────────────────────────────────────────────────────────

#[test]
fn an_invalid_snapshot_is_dropped_and_the_previous_one_stays() {
    let mut state = GuiState::default();
    let good = snapshot("e", 1, vec![session("s1", Some(1))]);
    assert_eq!(
        accept_agent_sessions(&mut state, true, good.clone()),
        AgentSessionsFrame::Applied
    );
    let mut bad = snapshot("e", 2, vec![session("s1", Some(1))]);
    bad.sessions[0].entries.push(entry(
        9,
        EntryKind::Assistant,
        &"x".repeat(MAX_ENTRY_BYTES + 1),
    ));
    assert_eq!(
        accept_agent_sessions(&mut state, true, bad),
        AgentSessionsFrame::Invalid
    );
    let mut bad_id = snapshot("e", 3, vec![session("p1", Some(1))]);
    bad_id.sessions[0].id = "p1".into();
    assert_eq!(
        accept_agent_sessions(&mut state, true, bad_id),
        AgentSessionsFrame::Invalid
    );
    assert_eq!(*state.agent_sessions.unwrap(), good);
}

#[test]
fn an_unnegotiated_frame_is_a_protocol_error() {
    let mut state = GuiState::default();
    assert_eq!(
        accept_agent_sessions(&mut state, false, Snapshot::default()),
        AgentSessionsFrame::NotNegotiated
    );
    assert!(state.agent_sessions.is_none());
}

#[test]
fn older_revisions_of_an_epoch_are_ignored_but_a_new_epoch_replaces() {
    let mut state = GuiState::default();
    let take = |state: &mut GuiState, epoch: &str, revision| {
        accept_agent_sessions(state, true, snapshot(epoch, revision, vec![]))
    };
    assert_eq!(take(&mut state, "e1", 5), AgentSessionsFrame::Applied);
    assert_eq!(take(&mut state, "e1", 4), AgentSessionsFrame::Stale);
    assert_eq!(take(&mut state, "e1", 5), AgentSessionsFrame::Applied);
    assert_eq!(take(&mut state, "e1", 6), AgentSessionsFrame::Applied);
    assert_eq!(take(&mut state, "e2", 0), AgentSessionsFrame::Applied);
    assert_eq!(state.agent_sessions.as_ref().unwrap().daemon_epoch, "e2");
    assert_eq!(take(&mut state, "e1", 99), AgentSessionsFrame::Applied);
}

// ── Layout ─────────────────────────────────────────────────────────────────────────────

fn inside(outer: [f32; 4], inner: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.01
        && inner[1] >= outer[1] - 0.01
        && inner[0] + inner[2] <= outer[0] + outer[2] + 0.01
        && inner[1] + inner[3] <= outer[1] + outer[3] + 0.01
}

fn disjoint(a: [f32; 4], b: [f32; 4]) -> bool {
    a[1] + a[3] <= b[1] + 0.01 || b[1] + b[3] <= a[1] + 0.01
}

fn blocks(l: &Layout) -> Vec<[f32; 4]> {
    let mut all = vec![l.header, l.meta];
    all.extend(l.notice);
    all.extend(l.errors.iter().copied());
    all.push(l.transcript);
    all.extend(l.pending.as_ref().map(|p| p.rect));
    all.extend(l.prompt);
    all
}

#[test]
fn the_card_layout_stacks_without_overlap_inside_the_card() {
    let card = [100.0, 50.0, 520.0, 460.0];
    for needs in [
        Needs {
            prompt: true,
            ..Default::default()
        },
        Needs {
            notice: true,
            errors: 2,
            pending: Some(6),
            prompt: true,
        },
        Needs {
            pending: Some(1),
            prompt: false,
            ..Default::default()
        },
    ] {
        let l = layout(card, &needs);
        let all = blocks(&l);
        for (i, a) in all.iter().enumerate() {
            assert!(inside(card, *a), "{a:?} inside {card:?}");
            for b in &all[i + 1..] {
                assert!(disjoint(*a, *b), "{a:?} overlaps {b:?}");
            }
        }
        assert!(l.rows >= MIN_TRANSCRIPT_ROWS, "{needs:?}: {} rows", l.rows);
        if let Some(p) = &l.pending {
            for r in [p.title, p.summary, p.detail, p.hint, p.buttons] {
                assert!(inside(p.rect, r), "{r:?} inside {:?}", p.rect);
            }
            assert!(p.detail_rows <= MAX_DETAIL_ROWS);
        }
    }
}

#[test]
fn a_short_card_gives_up_detail_rows_before_transcript_rows() {
    let tall = layout(
        [0.0, 0.0, 520.0, 460.0],
        &Needs {
            pending: Some(6),
            prompt: true,
            ..Default::default()
        },
    );
    let short = layout(
        [0.0, 0.0, 520.0, 260.0],
        &Needs {
            pending: Some(6),
            prompt: true,
            ..Default::default()
        },
    );
    assert_eq!(tall.pending.as_ref().unwrap().detail_rows, 6);
    assert!(short.pending.as_ref().unwrap().detail_rows < 6);
    assert!(short.rows >= MIN_TRANSCRIPT_ROWS);
}

#[test]
fn the_card_sits_in_the_pane_corner_and_a_tiny_pane_gets_a_pill() {
    let frame = [10.0, 20.0, 800.0, 600.0];
    let rect = card_rect(frame).expect("room for a card");
    assert!(inside(frame, rect));
    assert_eq!(rect[2], CARD_W);
    assert_eq!(rect[0] + rect[2], frame[0] + frame[2] - INSET);
    assert_eq!(rect[1] + rect[3], frame[1] + frame[3] - INSET);
    assert!(card_rect([0.0, 0.0, 250.0, 600.0]).is_none());
    assert!(card_rect([0.0, 0.0, 800.0, 150.0]).is_none());
    let narrow = card_rect([0.0, 0.0, 340.0, 400.0]).expect("fits");
    assert!(narrow[2] <= 340.0 - 2.0 * INSET);
}

// ── Painting and hits ──────────────────────────────────────────────────────────────────

fn painted(cards: &Cards, state: &GuiState, now: Instant) -> (Vec<Hit>, Option<[f32; 4]>) {
    painted_in(cards, state, now, &FRAMES)
}

fn painted_in(
    cards: &Cards,
    state: &GuiState,
    now: Instant,
    frames: &[(u64, [f32; 4])],
) -> (Vec<Hit>, Option<[f32; 4]>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh: false,
        hits: Vec::new(),
    };
    let ime = paint(&mut canvas, cards, state, frames, Some(1), now);
    (canvas.hits, ime)
}

fn card_actions(hits: &[Hit]) -> Vec<CardAction> {
    hits.iter()
        .filter_map(|h| match &h.action {
            UiAction::AgentSession(a) => Some(a.clone()),
            _ => None,
        })
        .collect()
}

fn responds(hits: &[Hit]) -> Vec<String> {
    card_actions(hits)
        .into_iter()
        .filter_map(|a| match a {
            CardAction::Respond { option_id, .. } => Some(option_id),
            _ => None,
        })
        .collect()
}

#[test]
fn an_armed_local_request_paints_exactly_the_two_once_buttons() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let cards = cards_with(&state, t0);
    let (hits, _) = painted(&cards, &state, later(t0, 400));
    assert_eq!(responds(&hits), ["a", "r"]);
    let all = card_actions(&hits);
    assert!(all.contains(&CardAction::Stop("s1".into())));
    assert!(all.contains(&CardAction::Interrupt("s1".into())));
    assert!(all.contains(&CardAction::FocusPrompt("s1".into())));
    assert!(
        matches!(all[0], CardAction::Body { .. }),
        "the body is first, under the controls"
    );
}

#[test]
fn buttons_register_no_answer_before_arming_or_while_the_prompt_has_focus() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    let (hits, _) = painted(&cards, &state, later(t0, 100));
    assert!(responds(&hits).is_empty(), "inside the 300 ms window");
    cards.focus("s1");
    let (hits, ime) = painted(&cards, &state, later(t0, 400));
    assert!(responds(&hits).is_empty(), "prompt field has focus");
    assert!(ime.is_some(), "the IME follows the focused field");
    cards.blur();
    let (hits, ime) = painted(&cards, &state, later(t0, 400));
    assert_eq!(responds(&hits).len(), 2);
    assert!(ime.is_none());
}

#[test]
fn a_lan_card_is_read_only_and_shows_no_controls() {
    let t0 = Instant::now();
    let state = gui(
        "lan-1",
        ConnectionState::Connected,
        snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]),
    );
    let cards = cards_with(&state, t0);
    let (hits, _) = painted(&cards, &state, later(t0, 5000));
    let actions = card_actions(&hits);
    assert!(!actions.is_empty(), "the card is still drawn");
    assert!(
        actions
            .iter()
            .all(|a| matches!(a, CardAction::Body { .. } | CardAction::Latest(_))),
        "{actions:?}"
    );
}

#[test]
fn an_ended_session_offers_dismiss_and_no_prompt_or_interrupt() {
    let t0 = Instant::now();
    let mut s = session("s1", Some(1));
    s.state = SessionState::Failed;
    s.last_error = Some("handshake failed".into());
    let state = local(snapshot("e", 1, vec![s]));
    let cards = cards_with(&state, t0);
    let (hits, _) = painted(&cards, &state, t0);
    let actions = card_actions(&hits);
    assert!(actions.contains(&CardAction::Stop("s1".into())));
    assert!(!actions.contains(&CardAction::FocusPrompt("s1".into())));
}

#[test]
fn the_card_covers_its_rectangle_so_clicks_never_reach_the_pane() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![session("s1", Some(1))]));
    let cards = cards_with(&state, t0);
    let (hits, _) = painted(&cards, &state, t0);
    let rect = card_rect([0.0, 0.0, 900.0, 700.0]).unwrap();
    let centre = (rect[0] + rect[2] / 2.0, rect[1] + 60.0);
    assert!(matches!(
        super::super::canvas::hit_at(&hits, centre).map(|h| &h.action),
        Some(UiAction::AgentSession(CardAction::Body { .. }))
    ));
}

#[test]
fn a_tiny_pane_gets_an_inert_pill_and_a_hidden_tab_nothing() {
    let t0 = Instant::now();
    let state = local(snapshot(
        "e",
        1,
        vec![session("s1", Some(2)), session("s2", Some(99))],
    ));
    let cards = cards_with(&state, t0);
    let (hits, _) = painted(&cards, &state, t0);
    let actions = card_actions(&hits);
    assert_eq!(
        actions.len(),
        1,
        "pane 2 is small, pane 99 is not on screen"
    );
    assert!(matches!(&actions[0], CardAction::Body { session, .. } if session == "s1"));
}

#[test]
fn the_unenforced_read_only_notice_takes_a_row_only_when_needed() {
    let t0 = Instant::now();
    let mut loose = session("s1", Some(1));
    loose.enforces_read_only = false;
    let mut rows = Vec::new();
    for s in [session("s1", Some(1)), loose] {
        let state = local(snapshot("e", 1, vec![s]));
        let cards = cards_with(&state, t0);
        let (hits, _) = painted(&cards, &state, t0);
        let body = card_actions(&hits)
            .into_iter()
            .find_map(|a| match a {
                CardAction::Body { rows, .. } => Some(rows),
                _ => None,
            })
            .unwrap();
        rows.push(body);
    }
    assert_eq!(rows[0], rows[1] + 1);
}

#[test]
fn provider_badges_are_short_and_known() {
    assert_eq!(provider_badge("claude"), "CL");
    assert_eq!(provider_badge("codex"), "CX");
    assert_eq!(provider_badge("agy"), "AG");
    assert_eq!(provider_badge("gemini"), "GM");
    assert_eq!(provider_badge("other"), "OT");
}

// ── Arming counts from when a request is shown ─────────────────────────────────────────

fn two_pending() -> SessionView {
    let mut s = blocked("s1", Some(1), "A");
    s.pending.push(request("B"));
    s
}

#[test]
fn the_request_that_replaces_an_answered_one_is_disarmed_for_300_ms() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![two_pending()]));
    let mut cards = cards_with(&state, t0);
    assert!(
        cards.armed("s1", "B", later(t0, 500)),
        "B is shown and armed"
    );
    assert!(cards.answer("s1", "B", "a", later(t0, 500)));
    // B is answered; the next snapshot shows A, which has been pending all along.
    let next = local(snapshot("e", 2, vec![blocked("s1", Some(1), "A")]));
    resync(&mut cards, &next, later(t0, 600));
    assert!(!cards.armed("s1", "A", later(t0, 600)));
    assert!(!cards.armed("s1", "A", later(t0, 899)));
    assert!(cards.armed("s1", "A", later(t0, 900)));
    assert!(
        !cards.answer("s1", "A", "a", later(t0, 700)),
        "a second click lands on nothing"
    );
    let (hits, _) = painted(&cards, &next, later(t0, 700));
    assert!(responds(&hits).is_empty());
}

#[test]
fn a_card_that_becomes_visible_again_is_disarmed() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    assert!(cards.armed("s1", "r1", later(t0, 400)));
    // The tab is switched away: the pane is not on screen.
    cards.track(&[(7, [0.0, 0.0, 900.0, 700.0])], Some(7), later(t0, 1000));
    assert!(!cards.armed("s1", "r1", later(t0, 1000)));
    // And back.
    cards.track(&FRAMES, Some(1), later(t0, 2000));
    assert!(!cards.armed("s1", "r1", later(t0, 2100)));
    assert!(cards.armed("s1", "r1", later(t0, 2300)));
}

#[test]
fn a_pill_that_grows_into_a_card_is_disarmed_and_a_pill_is_never_armed() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(2), "r1")]));
    let mut cards = cards_with(&state, t0);
    assert!(
        !cards.armed("s1", "r1", later(t0, 5000)),
        "pane 2 shows a pill"
    );
    cards.track(&[(2, [0.0, 0.0, 900.0, 700.0])], Some(1), later(t0, 6000));
    assert!(!cards.armed("s1", "r1", later(t0, 6100)));
    assert!(cards.armed("s1", "r1", later(t0, 6300)));
}

#[test]
fn a_card_following_focus_is_disarmed_when_focus_moves_it() {
    let t0 = Instant::now();
    let frames = [
        (1, [0.0, 0.0, 900.0, 700.0]),
        (3, [900.0, 0.0, 900.0, 700.0]),
    ];
    let state = local(snapshot("e", 1, vec![blocked("s1", None, "r1")]));
    let mut cards = Cards::default();
    cards.sync(&state, t0);
    cards.track(&frames, Some(1), t0);
    assert!(cards.armed("s1", "r1", later(t0, 400)));
    cards.track(&frames, Some(1), later(t0, 400));
    // A click focuses pane 3: the pane-less card moves there under the pointer.
    cards.track(&frames, Some(3), later(t0, 500));
    assert!(
        !cards.armed("s1", "r1", later(t0, 600)),
        "moved to another pane: buttons re-arm"
    );
    cards.track(&frames, Some(3), later(t0, 600));
    assert!(cards.armed("s1", "r1", later(t0, 800)));
}

#[test]
fn allow_once_appearing_or_going_re_arms_the_buttons() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    assert!(cards.armed("s1", "r1", later(t0, 400)));
    // Painting finds the detail no longer fits (an error row took a detail row): the
    // button set changes in that very frame, which must not be armed.
    cards.cut_set().insert(("s1".to_owned(), "r1".to_owned()));
    assert!(!cards.armed("s1", "r1", later(t0, 400)));
    cards.track(&FRAMES, Some(1), later(t0, 450));
    assert!(!cards.armed("s1", "r1", later(t0, 700)));
    assert!(cards.armed("s1", "r1", later(t0, 750)));
    // And back: allow-once reappears where reject was.
    cards.cut_set().clear();
    assert!(!cards.armed("s1", "r1", later(t0, 800)));
    cards.track(&FRAMES, Some(1), later(t0, 800));
    assert!(!cards.armed("s1", "r1", later(t0, 1000)));
    assert!(cards.armed("s1", "r1", later(t0, 1100)));
}

#[test]
fn a_resized_card_re_arms_its_buttons() {
    let t0 = Instant::now();
    let state = local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")]));
    let mut cards = cards_with(&state, t0);
    assert!(cards.armed("s1", "r1", later(t0, 400)));
    cards.track(&[(1, [0.0, 0.0, 700.0, 600.0])], Some(1), later(t0, 500));
    assert!(!cards.armed("s1", "r1", later(t0, 600)));
    assert!(cards.armed("s1", "r1", later(t0, 800)));
}

#[test]
fn staying_shown_across_revisions_keeps_the_card_armed() {
    let t0 = Instant::now();
    let mut cards = cards_with(
        &local(snapshot("e", 1, vec![blocked("s1", Some(1), "r1")])),
        t0,
    );
    for rev in 2..6 {
        let state = local(snapshot("e", rev, vec![blocked("s1", Some(1), "r1")]));
        resync(&mut cards, &state, later(t0, 400 + rev * 20));
        assert!(
            cards.armed("s1", "r1", later(t0, 400 + rev * 20)),
            "revision {rev}"
        );
    }
}

// ── Detail that is not fully shown ─────────────────────────────────────────────────────

fn with_detail(detail: &str) -> GuiState {
    let mut s = blocked("s1", Some(1), "r1");
    s.pending[0].detail = detail.into();
    local(snapshot("e", 1, vec![s]))
}

fn armed_hits(state: &GuiState, frames: &[(u64, [f32; 4])]) -> (Cards, Vec<Hit>) {
    let t0 = Instant::now();
    let mut cards = Cards::default();
    cards.sync(state, t0);
    // Frames as the host runs them: the first paint records whether the detail was cut,
    // which the next frame's `track` takes into what the buttons stand for.
    cards.track(frames, Some(1), t0);
    let _ = painted_in(&cards, state, t0, frames);
    cards.track(frames, Some(1), t0);
    let now = later(t0, 400);
    let (hits, _) = painted_in(&cards, state, now, frames);
    (cards, hits)
}

#[test]
fn a_detail_that_is_cut_withholds_allow_once_but_keeps_reject_once() {
    let long = (0..40).map(|i| format!("line {i}\n")).collect::<String>();
    let state = with_detail(&long);
    let (mut cards, hits) = armed_hits(&state, &FRAMES);
    assert_eq!(responds(&hits), ["r"]);
    let now = Instant::now() + Duration::from_secs(5);
    cards.track(&FRAMES, Some(1), now - Duration::from_secs(4));
    assert!(
        !cards.answer("s1", "r1", "a", now),
        "allow is refused even if sent"
    );
    assert!(cards.take_outbox().is_empty());
    assert!(cards.answer("s1", "r1", "r", now));
}

#[test]
fn a_detail_that_is_fully_painted_offers_both_once_buttons() {
    let state = with_detail("rm -rf build\nand then more");
    let (mut cards, hits) = armed_hits(&state, &FRAMES);
    assert_eq!(responds(&hits), ["a", "r"]);
    let now = Instant::now() + Duration::from_secs(5);
    cards.track(&FRAMES, Some(1), now - Duration::from_secs(4));
    assert!(cards.answer("s1", "r1", "a", now));
}

#[test]
fn six_rows_exactly_fit_and_a_seventh_does_not() {
    let rows = |n: usize| {
        (0..n)
            .map(|i| format!("l{i}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        responds(&armed_hits(&with_detail(&rows(6)), &FRAMES).1),
        ["a", "r"]
    );
    assert_eq!(
        responds(&armed_hits(&with_detail(&rows(7)), &FRAMES).1),
        ["r"]
    );
}

#[test]
fn no_room_for_the_detail_withholds_allow_once() {
    // A short pane plus the unenforced-read-only notice leaves no row for the detail.
    let mut s = blocked("s1", Some(1), "r1");
    s.enforces_read_only = false;
    s.pending[0].detail = "echo hello".into();
    let state = local(snapshot("e", 1, vec![s]));
    let frames = [(1, [0.0, 0.0, 900.0, 262.0])];
    let (_, hits) = armed_hits(&state, &frames);
    assert_eq!(
        responds(&hits),
        ["r"],
        "detail_rows is 0 but the detail is not empty"
    );
    let roomy = [(1, [0.0, 0.0, 900.0, 700.0])];
    assert_eq!(responds(&armed_hits(&state, &roomy).1), ["a", "r"]);
}

#[test]
fn an_empty_detail_is_not_a_cut_detail() {
    let state = with_detail("");
    assert_eq!(responds(&armed_hits(&state, &FRAMES).1), ["a", "r"]);
}

fn question(id: &str) -> QuestionView {
    QuestionView {
        id: id.into(),
        header: "Theme".into(),
        question: "Which theme should we use?".into(),
        options: ["Light", "Dark"]
            .map(|label| crewdesk_proto::agent_session::QuestionOptionView {
                label: label.into(),
                description: String::new(),
            })
            .into(),
        multi_select: false,
        allow_other: true,
        secret: false,
    }
}

fn question_session(questions: Vec<QuestionView>) -> SessionView {
    let mut session = blocked("s3", Some(1), "r7");
    let request = &mut session.pending[0];
    request.options = vec![OptionView {
        id: "r".into(),
        label: "Reject".into(),
        kind: OptionKind::RejectOnce,
    }];
    request.questions = questions;
    session
}

fn question_choices(hits: &[Hit]) -> Vec<String> {
    card_actions(hits)
        .into_iter()
        .filter_map(|action| match action {
            CardAction::AnswerQuestion { label, .. } => Some(label),
            _ => None,
        })
        .collect()
}

#[test]
fn only_an_armed_local_click_queues_one_offered_answer_for_the_shown_question() {
    let t0 = Instant::now();
    let snap = snapshot(
        "epoch-3",
        1,
        vec![question_session(vec![question("theme")])],
    );
    let state = local(snap.clone());
    let mut cards = cards_with(&state, t0);
    let send = |cards: &mut Cards, now| cards.answer_question("s3", "r7", "theme", "Light", now);
    assert!(
        !send(&mut cards, later(t0, 500)),
        "the text has never been painted"
    );
    painted(&cards, &state, t0);
    cards.track(&FRAMES, Some(1), t0);
    assert!(!send(&mut cards, later(t0, 299)));
    let now = t0 + ARM_DELAY;
    assert!(
        cards.arming_pending(now),
        "the host needs one repaint after the delay expires"
    );
    let (hits, _) = painted(&cards, &state, now);
    assert!(
        !cards.arming_pending(now),
        "the enabled hits have now been painted"
    );
    assert_eq!(question_choices(&hits), ["Light", "Dark"]);
    assert_eq!(responds(&hits), ["r"]);
    cards.focus("s3");
    assert!(question_choices(&painted(&cards, &state, now).0).is_empty());
    assert!(!send(&mut cards, now));
    cards.blur();
    assert!(!cards.answer_question("s3", "stale", "theme", "Light", now));
    assert!(!cards.answer_question("s3", "r7", "wrong", "Light", now));
    assert!(!cards.answer_question("s3", "r7", "theme", "unlisted", now));
    assert!(cards.take_outbox().is_empty());
    let hit = hits
        .iter()
        .find(|h| {
            matches!(&h.action,
        UiAction::AgentSession(CardAction::AnswerQuestion { label, .. }) if label == "Dark")
        })
        .unwrap();
    let [x, y, w, h] = hit.rect;
    let UiAction::AgentSession(CardAction::AnswerQuestion {
        session,
        request_id,
        question_id,
        label,
        ..
    }) = &super::super::canvas::hit_at(&hits, (x + w / 2.0, y + h / 2.0))
        .unwrap()
        .action
    else {
        panic!("missing question target")
    };
    assert!(cards.answer_question(session, request_id, question_id, label, now));
    // A different worker can finish late even when its request id was reused.
    cards.finish(Done {
        session: session.clone(),
        job: Job::Respond("r7".into()),
        result: Ok(()),
    });
    assert!(!send(&mut cards, now));
    assert!(!cards.answer("s3", "r7", "r", now));
    assert_eq!(
        cards.take_outbox(),
        [Outgoing {
            session: "s3".into(),
            job: Job::Respond("r7".into()),
            request: Request::Respond {
                session: "s3".into(),
                request_id: "r7".into(),
                epoch: Some("epoch-3".into()),
                decision: RespondDecision::Answer {
                    answers: BTreeMap::from([("theme".into(), vec!["Dark".into()])])
                },
            }
        }]
    );
    for state in [
        gui("lan-1", ConnectionState::Connected, snap.clone()),
        gui("local", ConnectionState::Disconnected, snap),
    ] {
        let (mut cards, hits) = armed_hits(&state, &FRAMES);
        assert!(question_choices(&hits).is_empty() && responds(&hits).is_empty());
        assert!(!send(&mut cards, now + ARM_DELAY));
        assert!(cards.take_outbox().is_empty());
    }
}

#[test]
fn replacing_question_text_with_the_same_ids_and_labels_invalidates_the_old_click() {
    let mut session = question_session(vec![question("theme")]);
    let state = local(snapshot("e", 1, vec![session.clone()]));
    let (mut cards, hits) = armed_hits(&state, &FRAMES);
    assert_eq!(question_choices(&hits), ["Light", "Dark"]);
    session.pending[0].questions[0].question = "Which theme should we remove?".into();
    let changed = local(snapshot("e", 2, vec![session]));
    let now = Instant::now() + Duration::from_secs(1);
    cards.sync(&changed, now);
    assert!(!cards.answer_question("s3", "r7", "theme", "Dark", now));
    cards.track(&FRAMES, Some(1), now);
    painted(&cards, &changed, now);
    cards.track(&FRAMES, Some(1), now);
    assert!(!cards.answer_question("s3", "r7", "theme", "Dark", later(now, 299)));
    let new_hits = painted(&cards, &changed, now + ARM_DELAY).0;
    let dark = |hits: &[Hit]| {
        card_actions(hits)
            .into_iter()
            .find(|a| matches!(a, CardAction::AnswerQuestion {label, ..} if label == "Dark"))
            .unwrap()
    };
    assert_ne!(
        dark(&hits),
        dark(&new_hits),
        "a press held across the change must not match the new release target"
    );
    assert!(cards.answer_question("s3", "r7", "theme", "Dark", now + ARM_DELAY));
}

#[test]
fn complex_secret_free_text_and_cut_questions_only_offer_reject_and_the_terminal_command() {
    let q = question("theme");
    let mut wide_label = q.clone();
    wide_label.options[1].label = "Very wide option ".repeat(10);
    for questions in [
        vec![q.clone(), question("size")],
        vec![QuestionView {
            multi_select: true,
            ..q.clone()
        }],
        vec![QuestionView {
            secret: true,
            ..q.clone()
        }],
        vec![QuestionView {
            options: vec![],
            ..q.clone()
        }],
        vec![QuestionView {
            question: "row\n".repeat(10),
            ..q.clone()
        }],
        vec![QuestionView {
            header: "主題".repeat(100),
            ..q.clone()
        }],
        vec![wide_label],
    ] {
        let state = local(snapshot("e", 1, vec![question_session(questions)]));
        let (mut cards, hits) = armed_hits(&state, &FRAMES);
        assert!(question_choices(&hits).is_empty());
        assert_eq!(responds(&hits), ["r"]);
        assert!(card_actions(&hits).contains(&CardAction::CopyAnswerCommand(
            "crewdesk-hub agent-session respond s3 r7 --answer ID=VALUE".into()
        )));
        let now = Instant::now() + Duration::from_secs(1);
        assert!(!cards.answer_question("s3", "r7", "theme", "Light", now));
        assert!(cards.answer("s3", "r7", "r", now));
    }
}

fn question_scene(
    session: SessionView,
    frame: [f32; 4],
    zh: bool,
    mode: acme_theme::ThemeMode,
) -> Scene {
    let frames = [(1, frame)];
    let state = local(snapshot("e", 1, vec![session]));
    let (cards, _) = armed_hits(&state, &frames);
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(zh));
    painter.begin_frame(1.0);
    let theme = theme::theme_for(mode);
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh,
        hits: vec![],
    };
    paint(
        &mut canvas,
        &cards,
        &state,
        &frames,
        Some(1),
        Instant::now() + Duration::from_secs(2),
    );
    scene
}

#[test]
fn terminal_hint_copies_provider_request_ids_as_single_arguments() {
    assert_eq!(
        answer_command("s3", "a b;$x"),
        "crewdesk-hub agent-session respond s3 'a b;$x' --answer ID=VALUE"
    );
    assert_eq!(
        answer_command("s3", "--flag"),
        "crewdesk-hub agent-session respond --answer ID=VALUE -- s3 --flag"
    );
    #[cfg(windows)]
    assert_eq!(
        answer_command("s3", "it's"),
        "crewdesk-hub agent-session respond s3 'it''s' --answer ID=VALUE"
    );
    #[cfg(not(windows))]
    assert_eq!(
        answer_command("s3", "it's"),
        "crewdesk-hub agent-session respond s3 'it'\\''s' --answer ID=VALUE"
    );
}

#[test]
fn a_secret_question_paints_only_question_metadata_in_both_languages() {
    let mut session = question_session(vec![QuestionView {
        secret: true,
        ..question("theme")
    }]);
    let frame = [0.0, 0.0, 540.0, 520.0];
    for zh in [false, true] {
        let mode = if zh {
            acme_theme::ThemeMode::Light
        } else {
            acme_theme::ThemeMode::Dark
        };
        assert!(
            question_header(&session.pending[0].questions[0], zh).contains(if zh {
                "（機密）"
            } else {
                "(secret)"
            })
        );
        let expected = question_scene(session.clone(), frame, zh, mode);
        let mut poisoned = session.clone();
        let p = &mut poisoned.pending[0];
        p.summary = "previous secret answer".into();
        p.detail = r#"{"answers":{"theme":"private answer"}}"#.into();
        p.questions[0].options[0].description = "private value in provider metadata".into();
        assert!(
            expected == question_scene(poisoned, frame, zh, mode),
            "raw answer-bearing fields changed the painted scene"
        );
        session.pending[0].questions[0].question.push('?');
        assert!(
            expected != question_scene(session.clone(), frame, zh, mode),
            "the question itself must be painted"
        );
    }
}
