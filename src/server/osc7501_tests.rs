use super::*;
use crate::api::{self, AgentInfo, Reply, Request, Status, Target, WaitSpec};
use serde_json::{Value, json};

fn reports(chunks: &[&[u8]]) -> Vec<Value> {
    let mut stream = ProgramOsc::default();
    let mut reports = Vec::new();
    for chunk in chunks {
        stream.process(chunk, |part| {
            if let PaneOutput::Report(value) = part {
                reports.push(json!(value));
            }
        });
    }
    reports
}

#[test]
fn root_states_and_clear_at_every_read_boundary() {
    for (state, expected) in [
        ("idle", "idle"),
        ("done", "idle"),
        ("error", "idle"),
        ("working", "working"),
        ("blocked", "blocked"),
        ("clear", ""),
    ] {
        for end in ["\x07", "\x1b\\"] {
            let wire = format!(
                "\x1b]7501;id=:kind=question:extra=one;two:skip:app=Cursor-Agent.EXE:state={state}{end}"
            );
            let expected = if state == "clear" {
                Value::Null
            } else {
                json!({"state": expected, "agent": "cursor"})
            };
            for split in 0..=wire.len() {
                let (a, b) = wire.as_bytes().split_at(split);
                assert_eq!(
                    reports(&[a, b]),
                    std::slice::from_ref(&expected),
                    "{state} split at {split}"
                );
            }
        }
    }
}

#[test]
fn rejects_invalid_frames_without_applying_a_partial_report() {
    for payload in [
        "state=bad",
        "app=pi",
        "state=clear:id=child:id=",
        "state=blocked:id=worker",
        "state=idle:abcdefghijklmnopq=x",
        "state=idle:app=My\nAgent",
        "state=idle:x=\x7f",
        "state=idle:\0tail",
        "state=idle:x=\x18",
        "state=idle\x1b[0m",
        &format!("app={}:state=idle", "é".repeat(17)),
        &format!("state=idle:x={}", "a".repeat(4096)),
        &format!("state=idle:x={}:id=child", ";".repeat(32)),
    ] {
        let frame = format!("\x1b]7501;{payload}\x07");
        assert!(reports(&[frame.as_bytes()]).is_empty(), "{payload:?}");
    }
    assert!(reports(&[b"\x1b]7501;state=idle:app=\xff\x07"]).is_empty());
    let mut boundary = b"\x1b]7501;state=idle:abcdefghijklmnop=".to_vec();
    boundary.resize(4094, b'x');
    assert_eq!(
        reports(&[&boundary, b"\x1b\\"]),
        [json!({"state":"idle","agent":null})]
    );
    assert!(reports(&[&boundary, b"x\x1b\\"]).is_empty());
    for (payload, agent) in [
        ("state=idle", Value::Null),
        ("state=idle:app=My;APP", json!("my;app")),
        ("state=idle:app= My\u{202e}Tool ", json!("mytool")),
        ("state=idle:app=KIRO-CLI", json!("kiro")),
        ("state=idle:app=CODEX.EXE", json!("codex")),
        ("state=idle:app=Custom.EXE", json!("custom.exe")),
        (
            &format!("state=idle:app={}", "é".repeat(16)),
            json!("é".repeat(16)),
        ),
    ] {
        let frame = format!("\x1b]7501;{payload}\x07");
        assert_eq!(
            reports(&[frame.as_bytes()]),
            [json!({"state":"idle","agent":agent})]
        );
    }
    let mut stream = ProgramOsc::default();
    stream.process(b"\x1b]7501;state=working:extra=", |_| {});
    for _ in 0..64 {
        stream.process(&[b'x'; 4096], |_| panic!("unterminated oversized report"));
    }
    let mut result = Vec::new();
    stream.process(b"\x1b\\\x1b]7501;state=idle\x07", |part| {
        if let PaneOutput::Report(value) = part {
            result.push(json!(value));
        }
    });
    assert_eq!(result, [json!({"state":"idle","agent":null})]);
}

#[test]
fn other_terminal_strings_do_not_create_reports() {
    for (start, end) in [
        ("\x1b]2;title", "\x07"),
        ("\x1bPdata", "\x1b\\"),
        ("\x1b_private", "\x1b\\"),
        ("\x1b^message", "\x1b\\"),
    ] {
        let wire = format!("{start}\x1b]7501;state=blocked\x07{end}\x1b]7501;state=working\x07");
        assert_eq!(
            reports(&[wire.as_bytes()]),
            [json!({"state":"working","agent":null})]
        );
    }
}

#[test]
fn legacy_terminal_bytes_and_callbacks_survive_framing() {
    let wire = b"ab\x1b[34mc\x1b[0m\x1b]2;a;title\x1b\\\x1b]133;D;23\x07\x1b]52;c;YWJj\x07d";
    for split in 0..=wire.len() {
        let mut stream = ProgramOsc::default();
        let mut vt = PaneParser::new_with_callbacks(4, 20, 0, Default::default());
        let (a, b) = wire.split_at(split);
        for chunk in [a, b] {
            stream.process(chunk, |part| match part {
                PaneOutput::Terminal(data) => vt.process(data),
                _ => panic!("unexpected 7501 message"),
            });
        }
        assert_eq!(vt.screen().contents(), "abcd");
        assert_eq!(vt.callbacks().terminal_title.as_deref(), Some("a;title"));
        assert_eq!(vt.callbacks().command_finished, [Some(23)]);
        assert_eq!(vt.callbacks().clipboard.as_deref(), Some("abc"));
    }
}

#[test]
fn cancelled_report_preserves_following_output_and_new_sequences() {
    for abort in ["\x18", "\x1a", "\x1b[0m"] {
        let wire = format!("\x1b]7501;state=blocked{abort}hello\r\n\x1b]7501;state=working\x07");
        for split in 0..=wire.len() {
            let mut stream = ProgramOsc::default();
            let mut vt = PaneParser::new_with_callbacks(4, 20, 0, Default::default());
            let mut states = Vec::new();
            let (a, b) = wire.as_bytes().split_at(split);
            for chunk in [a, b] {
                stream.process(chunk, |part| match part {
                    PaneOutput::Terminal(data) => vt.process(data),
                    PaneOutput::Report(value) => states.push(value.unwrap().state),
                    PaneOutput::ProgramStart => {}
                    PaneOutput::Query(_) => panic!("unexpected query"),
                });
            }
            assert_eq!(vt.screen().contents(), "hello");
            assert_eq!(states, [Status::Working]);
        }
    }
    assert_eq!(
        reports(&[b"\x1b]7501;state=idle\x1b]7501;state=blocked\x07"]),
        [json!({"state":"blocked","agent":null})]
    );
}

struct Capture(mpsc::Sender<Vec<u8>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.send(bytes.to_vec()).unwrap();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn queued_writer_replies_in_output_order_with_original_terminators() {
    let (mut st, _, _) = mock_pane_state();
    let (tx, rx) = mpsc::channel();
    st.panes.get_mut(&9).unwrap().writer =
        input_writer::QueuedWriter::new(Box::new(Capture(tx))).unwrap();
    let mut stream = ProgramOsc::default();
    process_pane_output(&mut st, 9, &mut stream, b"\x1b[c\x1b]7501;?\x1b");
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        b"\x1b[?62;22c"
    );
    process_pane_output(&mut st, 9, &mut stream, b"\\\x1b[5n\x1b]7501;?\x07");
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\\x1b[0n\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x07");
    assert!(st.panes[&9].program_status().is_none());
}

fn response(shared: &Shared, req: Request) -> Value {
    let Reply::Json(value) = api::handle(shared, req).unwrap() else {
        panic!("expected JSON");
    };
    value
}

#[test]
fn pane_api_precedence_events_and_instance_isolation() {
    let (mut st, input, _) = mock_pane_state();
    let pane = st.panes.get_mut(&9).unwrap();
    let quiet = Instant::now() - Duration::from_secs(30);
    pane.last_output = quiet;
    pane.attention = true;
    pane.detected_agent = Some(crate::agent_detection::Detection {
        agent: "gemini".into(),
        executable: "gemini".into(),
        process_id: 101,
        evidence: "test",
    });
    pane.prompt_hint = Some(crate::attention::PromptHint {
        rule: "allow",
        output_mark: quiet,
    });
    assert_eq!(api::agent::status(pane, &st.cfg), Status::Blocked);
    let mut stream = ProgramOsc::default();
    process_pane_output(
        &mut st,
        9,
        &mut stream,
        b"\x1b]7501;state=working:app=PI\x07",
    );
    assert_eq!(st.panes[&9].last_output, quiet);
    assert_eq!(api::agent::status(&st.panes[&9], &st.cfg), Status::Working);
    let shared = Arc::new(Mutex::new(st));
    let pane = response(&shared, Request::PaneGet { pane: 9 })["pane"].clone();
    assert_eq!(
        pane["program_status"],
        json!({"state":"working","agent":"pi"})
    );
    assert_eq!(pane["status"], "working");
    assert_eq!(pane["display"]["agent"], "pi");
    assert_eq!(pane["display"]["kind_source"], "program-status");
    assert_eq!(pane["detected_agent"]["agent"], "gemini");
    assert!(pane["agent"].is_null());
    assert!(pane["attention_hint"].is_null());
    let list = response(&shared, Request::PaneList { session: None });
    let panes = list["panes"].as_array().unwrap();
    assert_eq!(
        panes.iter().find(|p| p["pane_id"] == "p9").unwrap()["program_status"],
        pane["program_status"]
    );
    assert!(
        !panes
            .iter()
            .find(|p| p["pane_id"] == "p3")
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("program_status")
    );
    for req in [
        Request::AgentWait {
            target: Target::Pane(9),
            wait: WaitSpec {
                until: vec![],
                timeout_ms: Some(1),
            },
        },
        Request::AgentPrompt {
            target: Target::Pane(9),
            text: "hello".into(),
            wait: None,
        },
    ] {
        assert_eq!(
            api::handle(&shared, req).err().unwrap().code,
            "agent_not_found"
        );
    }
    assert_eq!(input.load(std::sync::atomic::Ordering::SeqCst), 0);
    {
        let mut st = api::lock(&shared);
        process_pane_output(
            &mut st,
            9,
            &mut stream,
            b"visible output\x1b]7501;state=blocked\x07",
        );
        assert_eq!(api::agent::status(&st.panes[&9], &st.cfg), Status::Blocked);
        process_pane_output(&mut st, 9, &mut stream, b"\x1b]7501;state=blocked\x07");
        st.panes.get_mut(&9).unwrap().agent = Some(AgentInfo {
            instance: 17,
            source: "hook".into(),
            agent: "claude".into(),
            state: Status::Idle,
            message: None,
            seq: Some(42),
            name: None,
            resume: vec![],
        });
        process_pane_output(
            &mut st,
            9,
            &mut stream,
            b"\x1b]7501;state=working:app=codex\x07",
        );
        let p = &st.panes[&9];
        assert_eq!(api::agent::status(p, &st.cfg), Status::Done);
        let explicit = p.agent.as_ref().unwrap();
        assert_eq!(
            (explicit.instance, explicit.seq, explicit.agent.as_str()),
            (17, Some(42), "claude")
        );
        assert_eq!(p.program_status().unwrap().agent.as_deref(), Some("codex"));
        let pane = api::pane_json(&st, 9).unwrap();
        assert_eq!(pane["display"]["agent"], "claude");
        assert_eq!(pane["display"]["kind_source"], "explicit-report");
    }
    assert_eq!(
        response(
            &shared,
            Request::PaneReleaseAgent {
                pane: 9,
                source: "hook".into(),
                agent: "claude".into(),
                seq: Some(43),
            }
        )["released"],
        true
    );
    {
        let mut st = api::lock(&shared);
        assert_eq!(api::agent::status(&st.panes[&9], &st.cfg), Status::Working);
        process_pane_output(&mut st, 9, &mut stream, b"\x1b]7501;state=done\x07");
        assert_eq!(api::agent::status(&st.panes[&9], &st.cfg), Status::Idle);
        process_pane_output(&mut st, 9, &mut stream, b"\x1b]7501;state=clear\x07");
        assert_eq!(api::agent::status(&st.panes[&9], &st.cfg), Status::Working);
        assert!(
            api::pane_json(&st, 9)
                .unwrap()
                .get("program_status")
                .is_none()
        );
    }
    let events = response(
        &shared,
        Request::Events(crate::events::Request::Read {
            after: 0,
            limit: 32,
            epoch: None,
            timeout_ms: 0,
            kinds: vec!["agent.status".into()],
            pane: Some(9),
        }),
    );
    let states: Vec<_> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            assert!(e["data"].get("instance").is_none());
            e["data"]["state"].as_str().unwrap()
        })
        .collect();
    assert_eq!(states, ["working", "blocked", "working", "idle", "working"]);
}

#[test]
fn retained_pane_loses_root_authority_and_new_pane_starts_empty() {
    let (mut st, _, _) = mock_pane_state();
    let mut stream = ProgramOsc::default();
    process_pane_output(&mut st, 9, &mut stream, b"\x1b]7501;state=blocked\x07");
    assert!(st.panes[&9].program_status().is_some());
    st.pane_root_exited(9);
    if st.panes.contains_key(&9) {
        assert!(st.panes[&9].root_exited.is_some());
        process_pane_output(&mut st, 9, &mut stream, b"\x1b]7501;state=working\x07");
        assert!(
            api::pane_json(&st, 9)
                .unwrap()
                .get("program_status")
                .is_none()
        );
    }
    let (fresh, _, _) = mock_pane_state();
    assert!(fresh.panes[&9].program_status().is_none());
}

// Only Windows keeps a pane whose root exited: the mock has no process identity, so
// its tree cannot be verified and the pane stays as if programs survived.
#[cfg(windows)]
#[test]
fn root_exit_with_survivors_announces_the_cleared_program_status() {
    let (mut st, _, _) = mock_pane_state();
    st.panes.get_mut(&9).unwrap().last_output = Instant::now() - Duration::from_secs(30);
    let mut stream = ProgramOsc::default();
    process_pane_output(
        &mut st,
        9,
        &mut stream,
        b"\x1b]7501;state=blocked:app=codex\x07",
    );
    st.pane_root_exited(9);
    assert!(st.panes[&9].root_exited.is_some());
    // The later EOF clears again, which must not announce anything twice.
    st.clear_program_status(9);
    let shared = Arc::new(Mutex::new(st));
    let events = response(
        &shared,
        Request::Events(crate::events::Request::Read {
            after: 0,
            limit: 32,
            epoch: None,
            timeout_ms: 0,
            kinds: vec!["agent.status".into()],
            pane: Some(9),
        }),
    );
    let seen: Vec<_> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["data"]["state"].clone(), e["data"]["agent"].clone()))
        .collect();
    assert_eq!(
        seen,
        [
            (json!("blocked"), json!("codex")),
            (json!("idle"), Value::Null)
        ]
    );
}

#[test]
fn program_app_names_the_pane_title_and_sidebar() {
    let (mut st, _, _) = mock_pane_state();
    st.panes.get_mut(&9).unwrap().label = Some("build".into());
    let display =
        |st: &State| crate::metadata::display::pane(st, 9, crate::i18n::Lang::En).unwrap();
    assert_eq!(display(&st).title, "build");
    let mut stream = ProgramOsc::default();
    process_pane_output(
        &mut st,
        9,
        &mut stream,
        b"\x1b]7501;state=working:app=codex\x07",
    );
    let shown = display(&st);
    assert_eq!(
        (shown.title.as_str(), shown.sidebar.as_str()),
        ("codex", "codex")
    );
    assert_eq!(shown.agent.as_deref(), Some("codex"));
    assert_eq!(shown.kind_source, "program-status");
    // Process detection is the weaker source.
    st.panes.get_mut(&9).unwrap().detected_agent = Some(crate::agent_detection::Detection {
        agent: "gemini".into(),
        executable: "gemini".into(),
        process_id: 101,
        evidence: "test",
    });
    assert_eq!(display(&st).title, "codex");
    process_pane_output(&mut st, 9, &mut stream, b"\x1b]7501;state=clear\x07");
    let shown = display(&st);
    assert_eq!(
        (shown.title.as_str(), shown.kind_source),
        ("gemini", "process-detection")
    );
}

#[test]
fn a_terminal_query_split_across_reads_is_answered_once() {
    // The 7501 support query closes each round: its reply ends what is under test.
    const MARK: &[u8] = b"\x1b]7501;?\x07";
    let mark_reply = [PROGRAM_REPLY, b"\x07"].concat();
    let (mut st, _, _) = mock_pane_state();
    let (tx, rx) = mpsc::channel();
    st.panes.get_mut(&9).unwrap().writer =
        input_writer::QueuedWriter::new(Box::new(Capture(tx))).unwrap();
    let mut stream = ProgramOsc::default();
    let mut answers = |chunks: &[&[u8]]| {
        for chunk in chunks {
            process_pane_output(&mut st, 9, &mut stream, chunk);
        }
        process_pane_output(&mut st, 9, &mut stream, MARK);
        let mut got = Vec::new();
        while !got.ends_with(&mark_reply) {
            got.extend(rx.recv_timeout(Duration::from_secs(2)).unwrap());
        }
        got.truncate(got.len() - mark_reply.len());
        String::from_utf8(got).unwrap()
    };
    for (query, reply) in [
        ("\x1b[6n", "\x1b[10;1R"),
        ("\x1b[5n", "\x1b[0n"),
        ("\x1b[c", "\x1b[?62;22c"),
        ("\x1b[0c", "\x1b[?62;22c"),
        ("\x1b[>0c", "\x1b[>0;10;1c"),
    ] {
        for split in 0..=query.len() {
            let (a, b) = query.as_bytes().split_at(split);
            assert_eq!(answers(&[a, b]), reply, "{query:?} split at {split}");
        }
        let bytes: Vec<_> = query.as_bytes().chunks(1).collect();
        assert_eq!(answers(&bytes), reply, "{query:?} byte by byte");
    }
    // Complete queries ahead of a cut-off one are not answered again.
    assert_eq!(
        answers(&[b"\x1b[5n\x1b[c\x1b[", b"5n"]),
        "\x1b[0n\x1b[?62;22c\x1b[0n"
    );
    assert_eq!(answers(&[b"\x1b[5", b"\x1b[5n"]), "\x1b[0n");
    // A cut-off query that turns out to be something else gets no reply.
    for chunks in [
        [b"\x1b[5".as_slice(), b"h n".as_slice()],
        [b"\x1b[5", b"\x1b]2;title\x07n"],
        [b"\x1b[5", b"\x1b]7501;state=idle\x07n"],
        [b"\x1b[123", b"4n"],
        [b"\x1b[?2", b"5n"],
    ] {
        assert_eq!(answers(&chunks), "", "{chunks:?}");
    }
}

#[test]
fn program_status_does_not_change_saved_layout() {
    // RuntimePaths is initialized once. Scope the production save to a fresh path in
    // a child test process, without changing the environment of parallel tests.
    use std::{env, fs, process};
    const FIXTURE: &str = "OSC7501_SNAPSHOT_PARENT_PID";
    let parent = env::var(FIXTURE).ok().map(|v| v.parse::<u32>().unwrap());
    let dir = env::temp_dir().join(format!(
        "crewdesk-osc7501-snapshot-{}",
        parent.unwrap_or_else(process::id)
    ));
    let path = dir.join("layout.json");
    if parent.is_some() {
        let (mut st, _, _) = mock_pane_state();
        assert_eq!(
            crate::persist::state_path()
                .unwrap()
                .parent()
                .unwrap()
                .canonicalize()
                .unwrap(),
            dir.canonicalize().unwrap()
        );
        assert_eq!(
            crate::persist::state_path().unwrap().file_name(),
            path.file_name()
        );
        assert!(!path.exists());
        crate::persist::save_now(&st).unwrap();
        let baseline = fs::read(&path).unwrap();
        process_pane_output(
            &mut st,
            9,
            &mut ProgramOsc::default(),
            b"\x1b]7501;state=blocked:app=runtime-only\x07",
        );
        assert!(st.panes[&9].program_status().is_some());
        crate::persist::save_now(&st).unwrap();
        assert_eq!(baseline, fs::read(&path).unwrap());
        return;
    }
    fs::create_dir(&dir).unwrap();
    let output = process::Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--nocapture",
        ])
        .env(FIXTURE, process::id().to_string())
        .env("CREWDESK_STATE", &path)
        .output()
        .unwrap();
    let saved = path.is_file();
    if saved {
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(dir).unwrap();
    assert!(output.status.success() && saved, "{output:?}");
}

#[test]
#[ignore = "native PTY transport probe; some console hosts filter private OSCs"]
fn native_program_status_transport() {
    let command: Vec<String> = if cfg!(windows) {
        ["powershell.exe", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
         "[Console]::Write(\"$([char]27)]7501;state=blocked:app=probe$([char]7)osc7501-native-end\"); Start-Sleep -Seconds 5"].as_slice()
    } else {
        ["/bin/sh", "-c", "printf '\\033]7501;state=blocked:app=probe\\007osc7501-native-end'; sleep 5"].as_slice()
    }.iter().map(|s| s.to_string()).collect();
    let st = Arc::new(Mutex::new(test_state()));
    let id = api::lock(&st)
        .spawn_pane_with_shell(&st, 16, 100, None, &BTreeMap::new(), Some(&command), None)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let observed = loop {
        let state = api::lock(&st);
        let Some(p) = state.panes.get(&id) else {
            break None;
        };
        if p.parser.screen().contents().contains("osc7501-native-end") {
            break Some(json!(p.program_status()));
        }
        drop(state);
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    api::lock(&st).kill_pane(id);
    let actual = observed.expect("missing trailing visible marker from fixture");
    assert_eq!(
        actual,
        json!({"state":"blocked","agent":"probe"}),
        "visible marker arrived; private OSC did not reach the pane"
    );
}

#[test]
#[ignore = "local sampling; timings depend on the machine and build profile"]
fn compare_terminal_processing_cost() {
    for line in [
        b"0123456789abcdef\r\n".as_slice(),
        b"\x1b[31mred\x1b[0m text\r\n",
    ] {
        let chunk = line.repeat(16_384 / line.len());
        let run = |framed: bool| {
            let mut vt = PaneParser::new_with_callbacks(24, 80, 100, PaneCallbacks::default());
            let mut stream = ProgramOsc::default();
            let start = Instant::now();
            for _ in 0..16 {
                if framed {
                    stream.process(&chunk, |part| match part {
                        PaneOutput::Terminal(bytes) => vt.process(bytes),
                        _ => panic!("unexpected protocol message"),
                    });
                } else {
                    vt.process(&chunk);
                }
            }
            (start.elapsed().as_micros(), vt.screen().contents())
        };
        let mut baseline = Vec::new();
        let mut candidate = Vec::new();
        for i in 0..7 {
            let first = run(i % 2 != 0);
            let second = run(i % 2 == 0);
            assert_eq!(first.1, second.1);
            let (a, b) = if i % 2 == 0 {
                (first.0, second.0)
            } else {
                (second.0, first.0)
            };
            baseline.push(a);
            candidate.push(b);
        }
        baseline.sort_unstable();
        candidate.sort_unstable();
        println!(
            "ANSI={} bytes={} samples=7 median_us direct={} framed={}",
            line.contains(&0x1b),
            chunk.len() * 16,
            baseline[3],
            candidate[3]
        );
    }
}
