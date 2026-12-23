use super::*;
use serde_json::json;

const SESSION: &str = "8f0c7c1e-1111-4222-8333-000000000001";
const NEXT: &str = "8f0c7c1e-1111-4222-8333-000000000002";

/// A documented payload: the common fields plus the event's own.
fn payload(session: &str, turn: &str, name: &str, extra: Value) -> Value {
    let mut input = json!({
        "session_id": session,
        "prompt_id": turn,
        "transcript_path": "C:/Users/u/.claude/projects/x/s.jsonl",
        "cwd": "C:/work",
        "permission_mode": "default",
        "hook_event_name": name,
    });
    input
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    input
}

fn tool(id: &str, name: &str, input: &str) -> Value {
    json!({"tool_name": name, "tool_input": {"command": input}, "tool_use_id": id})
}

/// `PermissionRequest` names no call id.
fn permission(name: &str, input: &str) -> Value {
    json!({"tool_name": name, "tool_input": {"command": input}, "permission_suggestions": []})
}

fn child(mut extra: Value) -> Value {
    extra["agent_id"] = json!("a1b2c3");
    extra["agent_type"] = json!("Explore");
    extra
}

fn background(tasks: Value) -> Value {
    json!({"stop_hook_active": false, "background_tasks": tasks, "session_crons": []})
}

struct Claude {
    tracker: Tracker,
    clock: u64,
    session: &'static str,
    turn: &'static str,
}

impl Claude {
    fn new() -> Self {
        Self {
            tracker: Tracker::default(),
            clock: 0,
            session: SESSION,
            turn: "turn-1",
        }
    }

    /// A hook that started at `at`.
    fn at(&mut self, at: u64, name: &str, extra: Value) -> Option<Update> {
        from_hook(&payload(self.session, self.turn, name, extra), at)
            .and_then(|event| self.tracker.apply(&event))
    }

    /// The next hook in order.
    fn hook(&mut self, name: &str, extra: Value) -> Option<Update> {
        self.clock += 10;
        self.at(self.clock, name, extra)
    }

    fn state(&mut self, name: &str, extra: Value) -> Status {
        match self.hook(name, extra) {
            Some(Update::Report { state, .. }) => state,
            other => panic!("{name}: {other:?}"),
        }
    }

    fn prompt(&mut self, turn: &'static str) -> Status {
        self.turn = turn;
        self.state("UserPromptSubmit", json!({"prompt": "fix the bug"}))
    }

    fn stop(&mut self) -> Status {
        self.state("Stop", background(json!([])))
    }
}

fn report(state: Status, session: &str) -> Option<Update> {
    Some(Update::Report {
        state,
        session: session.into(),
    })
}

#[test]
fn a_turn_works_until_stop_and_session_end_releases() {
    let mut claude = Claude::new();
    assert_eq!(
        claude.hook("SessionStart", json!({"source": "startup"})),
        report(Status::Idle, SESSION)
    );
    assert_eq!(claude.prompt("turn-1"), Status::Working);
    assert_eq!(claude.stop(), Status::Idle);
    assert_eq!(
        claude.hook("SessionEnd", json!({"reason": "prompt_input_exit"})),
        Some(Update::Release)
    );
    assert_eq!(claude.hook("Stop", background(json!([]))), None);
}

#[test]
fn a_permission_request_blocks_until_its_call_ends() {
    for end in ["PostToolUse", "PostToolUseFailure"] {
        let mut claude = Claude::new();
        claude.prompt("turn-1");
        assert_eq!(
            claude.state("PreToolUse", tool("t1", "Bash", "make")),
            Status::Working
        );
        assert_eq!(
            claude.state("PermissionRequest", permission("Bash", "make")),
            Status::Blocked
        );
        assert_eq!(
            claude.state(end, tool("t1", "Bash", "make")),
            Status::Working
        );
    }
}

#[test]
fn a_parallel_tool_does_not_clear_a_waiting_question() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    let question = || tool("q1", "AskUserQuestion", "which one");
    assert_eq!(claude.state("PreToolUse", question()), Status::Blocked);
    let read = || tool("r1", "Read", "a.rs");
    assert_eq!(claude.state("PreToolUse", read()), Status::Blocked);
    assert_eq!(
        claude.state(
            "PermissionRequest",
            permission("AskUserQuestion", "which one")
        ),
        Status::Blocked
    );
    assert_eq!(claude.state("PostToolUse", read()), Status::Blocked);
    assert_eq!(claude.state("PostToolUse", question()), Status::Working);
}

#[test]
fn a_sibling_call_of_the_same_tool_does_not_answer_a_permission() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.hook("PreToolUse", tool("b1", "Bash", "ls"));
    claude.hook("PreToolUse", tool("b2", "Bash", "rm x"));
    claude.hook("PermissionRequest", permission("Bash", "rm x"));
    assert_eq!(
        claude.state("PostToolUse", tool("b1", "Bash", "ls")),
        Status::Blocked
    );
    assert_eq!(
        claude.state("PostToolUse", tool("b2", "Bash", "rm x")),
        Status::Working
    );
    // Claude can ask about a rewritten input: the request then stays on its own until no
    // call of that tool is left.
    claude.hook("PreToolUse", tool("b3", "Bash", "ls"));
    claude.hook("PreToolUse", tool("b4", "Bash", "rm y"));
    claude.hook("PermissionRequest", permission("Bash", "rm ./y"));
    assert_eq!(
        claude.state("PostToolUse", tool("b3", "Bash", "ls")),
        Status::Blocked
    );
    assert_eq!(
        claude.state("PostToolUse", tool("b4", "Bash", "rm y")),
        Status::Working
    );
}

#[test]
fn a_denied_call_stops_waiting_when_its_batch_resolves() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.hook("PreToolUse", tool("w1", "Write", "a"));
    claude.hook("PermissionRequest", permission("Write", "a"));
    assert_eq!(
        claude.state("PostToolBatch", json!({"tool_calls": []})),
        Status::Working
    );
}

#[test]
fn subagent_events_leave_the_parent_state_but_its_request_blocks() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.stop();
    let bash = || child(tool("s1", "Bash", "make"));
    let ask = || child(permission("Bash", "make"));
    assert_eq!(claude.state("PreToolUse", bash()), Status::Idle);
    assert_eq!(claude.state("PermissionRequest", ask()), Status::Blocked);
    assert_eq!(claude.state("PostToolUse", bash()), Status::Idle);
    // A child that stops takes its own open request with it.
    claude.hook("PreToolUse", bash());
    assert_eq!(claude.state("PermissionRequest", ask()), Status::Blocked);
    assert_eq!(claude.state("SubagentStop", child(json!({}))), Status::Idle);
    assert_eq!(claude.hook("Stop", child(background(json!([])))), None);

    claude.prompt("turn-2");
    assert_eq!(claude.state("PreToolUse", bash()), Status::Working);
    assert_eq!(claude.state("PostToolUse", bash()), Status::Working);
    assert_eq!(
        claude.state("SubagentStop", child(json!({}))),
        Status::Working
    );
    // A new prompt of the parent does not answer a child's request.
    claude.hook("PreToolUse", bash());
    claude.hook("PermissionRequest", ask());
    assert_eq!(claude.prompt("turn-3"), Status::Blocked);
}

#[test]
fn stop_with_running_background_work_is_not_done() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    let shell = json!([{"id": "1", "type": "shell", "status": "running", "command": "npm test"}]);
    assert_eq!(
        claude.state("Stop", background(shell.clone())),
        Status::Working
    );
    for finished in [
        json!([{"id": "1", "type": "shell", "status": "completed"}]),
        json!([{"id": "2", "type": "teammate", "status": "idle"}]),
        json!([{"id": "3", "type": "monitor", "status": "running",
            "description": "live updates for artifact \"Plan\""}]),
    ] {
        assert_eq!(claude.state("Stop", background(finished)), Status::Idle);
    }
    // A scheduled wake-up is not running work.
    assert_eq!(
        claude.state(
            "Stop",
            json!({"background_tasks": [], "session_crons": [{"id": "c", "schedule": "* * * * *"}]})
        ),
        Status::Idle
    );
    // A background subagent may still be asking.
    claude.prompt("turn-2");
    claude.hook("PreToolUse", child(tool("s1", "Bash", "make")));
    claude.hook("PermissionRequest", child(permission("Bash", "make")));
    assert_eq!(claude.state("Stop", background(shell)), Status::Blocked);
}

#[test]
fn late_events_of_an_earlier_turn_or_session_are_ignored() {
    let mut claude = Claude::new();
    claude.clock = 100;
    claude.prompt("turn-1");
    claude.clock = 200;
    claude.prompt("turn-2");
    claude.turn = "turn-1";
    // Started before the new prompt, or after it but for the turn that ended.
    assert_eq!(claude.at(150, "Interrupt", json!({"reason": "stop"})), None);
    assert_eq!(claude.at(250, "Interrupt", json!({"reason": "stop"})), None);
    assert_eq!(
        claude.at(260, "PreToolUse", tool("q", "AskUserQuestion", "old")),
        None
    );
    claude.turn = "turn-2";
    claude.clock = 290;
    assert_eq!(claude.stop(), Status::Idle);
    assert_eq!(claude.at(280, "PreToolUse", tool("t", "Bash", "x")), None);

    claude.session = NEXT;
    assert_eq!(
        claude.at(400, "SessionStart", json!({"source": "clear"})),
        report(Status::Idle, NEXT)
    );
    claude.session = SESSION;
    assert_eq!(
        claude.at(390, "SessionEnd", json!({"reason": "clear"})),
        None
    );
    assert_eq!(
        claude.at(500, "SessionEnd", json!({"reason": "other"})),
        None
    );
    assert_eq!(claude.at(510, "Stop", background(json!([]))), None);
    assert_eq!(
        claude.at(520, "UserPromptSubmit", json!({"prompt": "x"})),
        None
    );
    assert_eq!(
        claude.at(100, "SessionStart", json!({"source": "startup"})),
        None
    );

    // A request whose hook lost the race with the end of its call.
    claude.session = NEXT;
    claude.clock = 600;
    claude.prompt("turn-3");
    claude.at(620, "PreToolUse", tool("b", "Bash", "make"));
    claude.at(640, "PostToolUse", tool("b", "Bash", "make"));
    assert_eq!(
        claude.at(630, "PermissionRequest", permission("Bash", "make")),
        None
    );
}

#[test]
fn a_session_without_a_start_takes_over_only_with_a_prompt() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.session = NEXT;
    assert_eq!(claude.hook("Stop", background(json!([]))), None);
    claude.turn = "turn-2";
    assert_eq!(
        claude.hook("UserPromptSubmit", json!({"prompt": "x"})),
        report(Status::Working, NEXT)
    );
}

#[test]
fn a_resumed_session_is_accepted_again() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.hook("SessionEnd", json!({"reason": "resume"}));
    assert_eq!(
        claude.hook("SessionStart", json!({"source": "resume"})),
        report(Status::Idle, SESSION)
    );
}

#[test]
fn a_blocked_stop_continues_the_turn_but_a_plugin_call_does_not() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.stop();
    // Continuing takes another model request first.
    claude.clock += 2 * SETTLE_MICROS;
    assert_eq!(
        claude.state("PreToolUse", tool("toolu_plugin_1", "Bash", "x")),
        Status::Idle
    );
    assert_eq!(
        claude.state("PreToolUse", tool("toolu_2", "Bash", "x")),
        Status::Working
    );
}

#[test]
fn a_compaction_continuation_is_not_a_new_prompt() {
    let continuation = "This session is being continued from a previous conversation that ran \
                        out of context.";
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.hook("PreToolUse", tool("q1", "AskUserQuestion", "go on?"));
    claude.turn = "turn-2";
    assert_eq!(
        claude.hook("UserPromptSubmit", json!({"prompt": continuation})),
        None
    );
    assert_eq!(
        claude.state("SessionStart", json!({"source": "compact"})),
        Status::Blocked
    );
    assert_eq!(claude.hook("PostCompact", json!({"trigger": "auto"})), None);
    // Only a manual `/compact` ends without a `Stop`.
    assert_eq!(
        claude.state("PostCompact", json!({"trigger": "manual"})),
        Status::Idle
    );
}

#[test]
fn an_interrupt_or_api_failure_ends_the_turn() {
    for (name, extra) in [
        (
            "Interrupt",
            json!({"source": "user", "reason": "permission_denied"}),
        ),
        ("StopFailure", json!({"error": "rate_limit"})),
    ] {
        let mut claude = Claude::new();
        claude.prompt("turn-1");
        claude.hook("PreToolUse", tool("t", "Bash", "x"));
        claude.hook("PermissionRequest", permission("Bash", "x"));
        assert_eq!(claude.state(name, extra), Status::Idle);
    }
}

#[test]
fn a_process_scan_releases_only_a_claude_it_saw_and_lost() {
    let mut claude = Claude::new();
    assert!(!claude.tracker.process_gone(None));
    claude.prompt("turn-1");
    // Never seen: detection cannot speak for this pane.
    for _ in 0..3 {
        assert!(!claude.tracker.process_gone(None));
    }
    assert!(!claude.tracker.process_gone(Some("claude")));
    assert!(!claude.tracker.process_gone(None));
    assert!(!claude.tracker.process_gone(Some("claude")));
    assert!(!claude.tracker.process_gone(None));
    assert!(claude.tracker.process_gone(None));
    assert!(!claude.tracker.process_gone(None));
    // A wrong scan is repaired by the next event.
    assert_eq!(
        claude.state("PreToolUse", tool("t", "Bash", "x")),
        Status::Working
    );
}

// The per-call hooks run in the background, so they can be delivered in any order.

#[test]
fn a_permission_request_that_overtakes_its_tool_start_is_the_same_call() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    for (id, name) in [("t1", "Bash"), ("q1", "AskUserQuestion")] {
        assert_eq!(
            claude.state("PermissionRequest", permission(name, "go")),
            Status::Blocked
        );
        assert_eq!(
            claude.state("PreToolUse", tool(id, name, "go")),
            Status::Blocked
        );
        // An answered question's result carries the answers, so its input differs.
        assert_eq!(
            claude.state("PostToolUse", tool(id, name, "go, answered")),
            Status::Working
        );
    }
    // Beside a sibling of the same tool.
    claude.hook("PreToolUse", tool("b1", "Bash", "ls"));
    assert_eq!(
        claude.state("PermissionRequest", permission("Bash", "rm x")),
        Status::Blocked
    );
    assert_eq!(
        claude.state("PreToolUse", tool("b2", "Bash", "rm x")),
        Status::Blocked
    );
    assert_eq!(
        claude.state("PostToolUse", tool("b1", "Bash", "ls")),
        Status::Blocked
    );
    assert_eq!(
        claude.state("PostToolUse", tool("b2", "Bash", "rm x")),
        Status::Working
    );
    // The sibling ends before the asking call's own start is delivered.
    claude.hook("PreToolUse", tool("b3", "Bash", "ls"));
    claude.hook("PermissionRequest", permission("Bash", "rm y"));
    claude.hook("PostToolUse", tool("b3", "Bash", "ls"));
    assert_eq!(
        claude.state("PreToolUse", tool("b4", "Bash", "rm y")),
        Status::Blocked
    );
    assert_eq!(
        claude.state("PostToolUse", tool("b4", "Bash", "rm y")),
        Status::Working
    );
}

#[test]
fn a_tool_end_that_overtakes_its_start_leaves_nothing_open() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    // A fast tool.
    assert_eq!(
        claude.state("PostToolUse", tool("r1", "Read", "a")),
        Status::Working
    );
    assert_eq!(claude.hook("PreToolUse", tool("r1", "Read", "a")), None);
    // An answered question must not wait again, with or without its request between.
    let answered = tool("q1", "AskUserQuestion", "which, answered");
    assert_eq!(claude.state("PostToolUse", answered), Status::Working);
    assert_eq!(
        claude.hook("PreToolUse", tool("q1", "AskUserQuestion", "which")),
        None
    );
    claude.hook("PermissionRequest", permission("AskUserQuestion", "again"));
    let answered = tool("q2", "AskUserQuestion", "again, answered");
    assert_eq!(claude.state("PostToolUse", answered), Status::Working);
    assert_eq!(
        claude.hook("PreToolUse", tool("q2", "AskUserQuestion", "again")),
        None
    );
    // A call that only its batch reports, such as a denied one.
    claude.hook(
        "PostToolBatch",
        json!({"tool_calls": [{"tool_use_id": "q3"}]}),
    );
    assert_eq!(
        claude.hook("PreToolUse", tool("q3", "AskUserQuestion", "denied")),
        None
    );
    // An end never claims an empty pane: it can be late.
    let mut fresh = Claude::new();
    assert_eq!(fresh.hook("PostToolUse", tool("r1", "Read", "a")), None);
    assert_eq!(fresh.hook("PostToolBatch", json!({"tool_calls": []})), None);
}

#[test]
fn hooks_that_the_end_of_a_turn_overtook_do_not_restart_it() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.hook("PreToolUse", tool("t0", "Bash", "x"));
    claude.hook("PostToolUse", tool("t0", "Bash", "x"));
    claude.clock = 10 * SETTLE_MICROS;
    assert_eq!(claude.stop(), Status::Idle);
    let stopped = claude.clock;
    for late in [stopped - 5, stopped + 5, stopped + SETTLE_MICROS - 1] {
        for call in [tool("t1", "Bash", "x"), tool("q1", "AskUserQuestion", "x")] {
            assert_eq!(claude.at(late, "PreToolUse", call), None, "{late}");
        }
        let batch = claude.at(
            late,
            "PostToolBatch",
            json!({"tool_calls": [{"tool_use_id": "t2"}]}),
        );
        assert!(
            batch.is_none() || batch == report(Status::Idle, SESSION),
            "{late}: {batch:?}"
        );
    }
    // A call known to be over is late however late it is.
    assert_eq!(
        claude.at(
            stopped + 9 * SETTLE_MICROS,
            "PreToolUse",
            tool("t0", "Bash", "x")
        ),
        None
    );
    claude.clock = stopped + 10 * SETTLE_MICROS;
    claude.prompt("turn-2");
    claude.hook("Interrupt", json!({"source": "user"}));
    assert_eq!(claude.hook("PreToolUse", tool("t3", "Bash", "x")), None);
    // A call of another turn is not the ended turn's.
    claude.turn = "turn-3";
    assert_eq!(
        claude.state("PreToolUse", tool("t4", "Bash", "x")),
        Status::Working
    );
}

#[test]
fn a_late_batch_end_leaves_the_next_call_waiting() {
    let mut claude = Claude::new();
    claude.prompt("turn-1");
    claude.hook("PreToolUse", tool("r1", "Read", "a"));
    claude.hook("PreToolUse", tool("q1", "AskUserQuestion", "which"));
    let ended = |id: &str| json!({"tool_calls": [{"tool_use_id": id}]});
    // The first batch's hook, stamped after the next call opened.
    assert_eq!(claude.state("PostToolBatch", ended("r1")), Status::Blocked);
    assert_eq!(claude.state("PostToolBatch", ended("q1")), Status::Working);
    // A listed call ends even when its start was stamped after the batch.
    claude.at(500, "PreToolUse", tool("q2", "AskUserQuestion", "x"));
    assert_eq!(
        claude.at(490, "PostToolBatch", ended("q2")),
        report(Status::Working, SESSION)
    );
    // An unlisted call that is clearly older lost its own end.
    claude.at(600, "PreToolUse", tool("q3", "AskUserQuestion", "y"));
    assert_eq!(
        claude.at(600 + 2 * SETTLE_MICROS, "PostToolBatch", ended("zz")),
        report(Status::Working, SESSION)
    );
}

#[test]
fn events_carry_no_prompt_or_tool_input() {
    for (name, extra) in [
        ("UserPromptSubmit", json!({"prompt": "SECRET"})),
        ("PreToolUse", tool("t", "Bash", "SECRET")),
        ("PermissionRequest", permission("Bash", "SECRET")),
        (
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_input": {"command": "SECRET"},
                "tool_response": {"stdout": "SECRET"}, "tool_use_id": "t"}),
        ),
        (
            "PostToolBatch",
            json!({"tool_calls": [{"tool_name": "Bash", "tool_use_id": "t",
                "tool_input": {"command": "SECRET"}, "tool_response": "SECRET"}]}),
        ),
        (
            "Stop",
            json!({"last_assistant_message": "SECRET",
            "background_tasks": [{"status": "running", "command": "SECRET"}]}),
        ),
    ] {
        let event = from_hook(&payload(SESSION, "turn-1", name, extra), 1).unwrap();
        let sent = serde_json::to_string(&event).unwrap();
        assert!(!sent.contains("SECRET"), "{name}: {sent}");
    }
}

#[test]
fn unusable_session_ids_and_outside_panes_are_ignored() {
    for session in ["", "--dangerously-skip-permissions", "a b", "x;rm"] {
        assert_eq!(
            from_hook(&payload(session, "t", "Stop", json!({})), 1),
            None,
            "{session:?}"
        );
        let event = HookEvent {
            session: session.into(),
            turn: None,
            agent: None,
            at: 1,
            kind: Kind::Prompt,
        };
        assert_eq!(Tracker::default().apply(&event), None, "{session:?}");
    }
    let stop = payload(SESSION, "t", "Stop", json!({}));
    assert!(request(&stop, None, 1).is_none());
    assert!(request(&stop, Some(3), 1).is_some());
}
