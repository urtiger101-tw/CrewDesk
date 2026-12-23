use super::{TitleMode, contain_vt, wants_title};

#[test]
fn aurora_runtime_theme_updates_only_default_bindings() {
    use crate::commands::Cmd;
    let mut st = super::test_state();
    st.exec_global(Cmd::Set("theme_preset".into(), "aurora".into()))
        .unwrap();
    assert_eq!(
        st.bindings.get("n").map(String::as_str),
        Some("next-attention")
    );
    assert_eq!(
        st.bindings.get("N").map(String::as_str),
        Some("next-window")
    );
    assert_eq!(st.bindings["b"], "toggle-workspace-tree");
    assert_eq!(st.bindings["B"], "toggle-sidebar");
    st.exec_global(Cmd::Set("theme".into(), "studio".into()))
        .unwrap();
    assert_eq!(
        st.bindings.get("n").map(String::as_str),
        Some("next-window")
    );
    assert!(!st.bindings.contains_key("N"));
    assert_eq!(st.bindings["b"], "toggle-sidebar");
    assert!(!st.bindings.contains_key("B"));
    st.bindings.insert("n".into(), "display custom".into());
    st.bindings.insert("b".into(), "display custom tree".into());
    st.exec_global(Cmd::Set("theme".into(), "aurora".into()))
        .unwrap();
    assert_eq!(
        st.bindings.get("n").map(String::as_str),
        Some("display custom")
    );
    assert_eq!(st.bindings["b"], "display custom tree");
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(crate::property_tests::config())]

    /// ANSI clients cannot resize a session outside the supported grid bounds (fd2afb0).
    #[test]
    fn prop_tui_resize_clamps_client_dimensions(
        cols in prop_oneof![0u16..550, any::<u16>()],
        rows in prop_oneof![0u16..280, any::<u16>()],
    ) {
        let mut state = super::test_state();
        state.sessions.push(super::test_session("mock", 80, 24, 7));
        state.clients.insert(1, super::test_client("mock"));
        let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
        let mut state = shared.lock().unwrap();
        state.handle_event(&shared, 1, crossterm::event::Event::Resize(cols, rows));
        prop_assert_eq!((state.sessions[0].cols, state.sessions[0].rows), (cols.clamp(10, 512), rows.clamp(3, 256)));
    }

    /// A reused workspace ID can only be resolved against the current daemon
    /// lifetime, including after a rename (413c095).
    #[test]
    fn prop_federation_attachment_rejects_reused_ids_from_stale_epochs(
        id in 1usize..500,
        name in "[a-z]{1,20}",
        other in "[a-z]{1,20}",
    ) {
        let mut state = super::test_state();
        let mut session = super::test_session(&name, 80, 24, 7);
        session.id = id;
        state.sessions.push(session);
        let old = state.events.epoch().to_owned();
        state.sessions[0].name = other.clone();
        prop_assert_eq!(super::workspace_attach_name(&state, id, Some(&old)).unwrap(), other.as_str());
        state.events = crate::events::Journal::default();
        prop_assert!(super::workspace_attach_name(&state, id, Some(&old)).is_err());
        prop_assert_eq!(super::workspace_attach_name(&state, id, Some(state.events.epoch())).unwrap(), other);
    }
}

#[test]
fn tui_resize_is_clamped_to_grid_limits() {
    use crossterm::event::Event;
    let mut st = super::test_state();
    st.sessions.push(super::test_session("t", 120, 30, 7));
    st.clients.insert(1, super::test_client("t"));
    let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
    {
        let mut st = shared.lock().unwrap();
        st.handle_event(&shared, 1, Event::Resize(u16::MAX, u16::MAX));
        assert_eq!((st.sessions[0].cols, st.sessions[0].rows), (512, 256));
        st.handle_event(&shared, 1, Event::Resize(0, 0));
        assert_eq!((st.sessions[0].cols, st.sessions[0].rows), (10, 3));
    }
}

#[test]
fn bracketed_paste_cannot_be_ended_by_its_payload() {
    let mut parser =
        super::PaneParser::new_with_callbacks(4, 80, 0, super::PaneCallbacks::default());
    assert!(!parser.screen().bracketed_paste());
    parser.process(b"\x1b[?2004h");
    let bracketed = parser.screen().bracketed_paste();
    assert!(bracketed);
    let data = super::pane_io::frame_paste("a\x1b[201~\nrm -rf x\x1b[20\x1b[201~1~", bracketed);
    assert_eq!(data, "\x1b[200~a\rrm -rf x\x1b[201~");
    assert_eq!(data.matches("\x1b[201~").count(), 1);
    // an unbracketed pane gets the text unchanged apart from line endings
    assert_eq!(
        super::pane_io::frame_paste("a\x1b[201~\n", false),
        "a\x1b[201~\r"
    );
}

#[test]
fn ordinary_input_and_key_release_do_not_prepare_plugin_paths() {
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    };
    let mut state = super::test_state();
    state.sessions.push(super::test_session("t", 120, 30, 7));
    state.clients.insert(1, super::test_client("t"));
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let before = super::plugin_paths::prepare_count();
    assert!(super::handle_client_event(
        &shared,
        1,
        Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE))
    ));
    assert!(super::handle_client_event(
        &shared,
        1,
        Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        })
    ));
    {
        let mut state = shared.lock().unwrap();
        state.clients.get_mut(&1).unwrap().prefix = true;
    }
    assert!(super::handle_client_event(
        &shared,
        1,
        Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char('c'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ))
    ));
    assert_eq!(super::plugin_paths::prepare_count(), before);
    let state = shared.lock().unwrap();
    assert!(super::event_may_spawn(
        &state,
        1,
        &Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE))
    ));
}

#[test]
fn confirm_binding_prepares_only_when_it_can_immediately_spawn() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    let mut state = super::test_state();
    state.cfg.confirm_close = false;
    state.sessions.push(super::test_session("t", 120, 30, 7));
    state.clients.insert(1, super::test_client("t"));
    state.clients.get_mut(&1).unwrap().prefix = true;
    let event = Event::Key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    for line in [
        "confirm-before new-window",
        "confirm-before split-window -h",
        "confirm-before 'confirm-before new-window'",
    ] {
        state.bindings.insert("n".into(), line.into());
        assert!(super::event_may_spawn(&state, 1, &event), "{line}");
    }
    state
        .bindings
        .insert("n".into(), "confirm-before kill-pane".into());
    assert!(!super::event_may_spawn(&state, 1, &event));
    state
        .bindings
        .insert("n".into(), "confirm-before new-window".into());
    state.cfg.confirm_close = true;
    assert!(!super::event_may_spawn(&state, 1, &event));
    state.clients.get_mut(&1).unwrap().prompt = Some(super::Prompt::confirm(
        "Create window?".into(),
        "new-window".into(),
    ));
    let yes = Event::Key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    assert!(super::event_may_spawn(&state, 1, &yes));
}

#[test]
fn status_chip_click_does_not_prepare_plugin_paths() {
    use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mut state = super::test_state();
    state.cfg.mouse = true;
    state.sessions.push(super::test_session("t", 120, 30, 7));
    state.clients.insert(1, super::test_client("t"));
    let region = crate::render::status_regions(&state, &state.clients[&1], &state.sessions[0])
        .session
        .expect("session chip");
    let event = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: region.0,
        row: 29,
        modifiers: KeyModifiers::NONE,
    });
    let shared = std::sync::Arc::new(std::sync::Mutex::new(state));
    let before = super::plugin_paths::prepare_count();
    assert!(super::handle_client_event(&shared, 1, event));
    assert_eq!(super::plugin_paths::prepare_count(), before);
    assert!(shared.lock().unwrap().clients[&1].chooser.is_some());
}

#[test]
fn epoch_attachment_rejects_reused_ids_and_preserves_same_daemon_ids() {
    let mut st = super::test_state();
    let epoch = st.events.epoch().to_owned();
    st.sessions.push(super::Session {
        id: 1,
        name: "original".into(),
        windows: vec![],
        active: 0,
        cols: 80,
        rows: 24,
        sidebar: false,
        cwd: None,
        env: Default::default(),
        last_used: std::time::Instant::now(),
    });
    assert_eq!(
        super::workspace_attach_name(&st, 1, Some(&epoch)).unwrap(),
        "original"
    );
    st.sessions[0].name = "renamed".into();
    assert_eq!(
        super::workspace_attach_name(&st, 1, Some(&epoch)).unwrap(),
        "renamed"
    );
    assert!(super::workspace_attach_name(&st, 2, Some(&epoch)).is_err());

    // A new daemon can have the same ID and name; neither makes an old
    // cached selection valid in the new lifetime.
    st.events = crate::events::Journal::default();
    st.sessions[0].name = "original".into();
    assert_ne!(st.events.epoch(), epoch);
    let error = super::workspace_attach_name(&st, 1, Some(&epoch)).unwrap_err();
    assert!(error.to_string().contains("server changed since selection"));
    assert!(st.clients.is_empty());
    assert_eq!(
        super::workspace_attach_name(&st, 1, Some(st.events.epoch())).unwrap(),
        "original"
    );
    // Explicit legacy ID attachment retains its existing contract.
    assert_eq!(
        super::workspace_attach_name(&st, 1, None).unwrap(),
        "original"
    );
}

#[test]
fn pane_area_leaves_row_zero_to_the_toolbar() {
    use crate::layout::Rect;
    let mut st = super::test_state();
    let s = super::test_session("t", 80, 24, 7);
    // test_state keeps the legacy geometry
    assert!(!st.toolbar_shown(&s));
    assert_eq!(
        st.pane_area(&s),
        Rect {
            x: 0,
            y: 0,
            w: 80,
            h: 23
        }
    );
    st.cfg.toolbar = true;
    assert!(st.toolbar_shown(&s));
    assert_eq!(
        st.pane_area(&s),
        Rect {
            x: 0,
            y: 2,
            w: 80,
            h: 21
        }
    );
    let rects = st.visible_rects(&s, &s.windows[0]);
    assert_eq!(
        rects,
        vec![(
            7,
            Rect {
                x: 0,
                y: 3,
                w: 80,
                h: 20
            }
        )]
    );
    // the sidebar keeps its columns; the pane area (and toolbar) narrows
    let mut side = super::test_session("t", 80, 24, 7);
    side.sidebar = true;
    assert_eq!(
        st.pane_area(&side),
        Rect {
            x: 0,
            y: 2,
            w: 52,
            h: 21
        }
    );
}

#[test]
fn toolbar_needs_five_rows() {
    use crate::layout::Rect;
    let mut st = super::test_state();
    st.cfg.toolbar = true;
    let s = super::test_session("t", 40, 5, 1);
    assert_eq!(
        st.pane_area(&s),
        Rect {
            x: 0,
            y: 2,
            w: 40,
            h: 2
        }
    );
    let s = super::test_session("t", 40, 4, 1);
    assert!(!st.toolbar_shown(&s));
    assert_eq!(
        st.pane_area(&s),
        Rect {
            x: 0,
            y: 0,
            w: 40,
            h: 3
        }
    );
}

#[test]
fn sidebar_side_keeps_panes_and_auxiliary_rails_in_disjoint_columns() {
    use crate::config::SidebarSide;
    let mut state = super::test_state();
    state.cfg.theme.preset = "aurora".into();
    state.cfg.workspace_tree = true;
    state.cfg.changed_files = true;
    let mut session = super::test_session("sides", 200, 30, 7);
    session.sidebar = true;
    for side in [SidebarSide::Left, SidebarSide::Right] {
        state.cfg.sidebar_side = side;
        let pane = state.pane_area(&session);
        let sidebar_x = state.sidebar_x(&session);
        let sidebar_end = sidebar_x + state.sidebar_width(&session);
        let files_x = state.files_x(&session);
        assert!(pane.x >= state.tree_width(&session));
        assert!(pane.x >= sidebar_end || pane.x + pane.w <= sidebar_x);
        assert_eq!(pane.x + pane.w, files_x);
        assert!(files_x + state.files_width(&session) <= session.cols);
        if side == SidebarSide::Left {
            assert_eq!(sidebar_x, state.tree_width(&session));
        } else {
            assert_eq!(sidebar_end, session.cols);
        }
    }
}

#[test]
fn split_layout_starts_below_the_toolbar() {
    use crate::layout::{Dir, Node, Rect};
    let mut st = super::test_state();
    st.cfg.toolbar = true;
    let mut s = super::test_session("t", 80, 24, 1);
    s.windows[0].layout = Node::Split {
        dir: Dir::V,
        ratio: 0.5,
        a: Box::new(Node::Leaf(1)),
        b: Box::new(Node::Leaf(2)),
    };
    let rects = st.visible_rects(&s, &s.windows[0]);
    assert_eq!(
        rects[0],
        (
            1,
            Rect {
                x: 0,
                y: 3,
                w: 80,
                h: 9
            }
        )
    );
    assert_eq!(
        rects[1],
        (
            2,
            Rect {
                x: 0,
                y: 14,
                w: 80,
                h: 9
            }
        )
    );
    assert_eq!(rects[1].1.y + rects[1].1.h, 23, "the status row stays free");
}

#[test]
fn title_policy_auto_needs_split_height_and_info() {
    // auto: split, unzoomed, >= 6 rows, and an agent report or label
    assert!(wants_title(TitleMode::Auto, true, false, 6, true));
    assert!(
        !wants_title(TitleMode::Auto, true, false, 5, true),
        "too short"
    );
    assert!(
        !wants_title(TitleMode::Auto, true, false, 20, false),
        "plain pane"
    );
    assert!(
        !wants_title(TitleMode::Auto, false, false, 20, true),
        "single pane"
    );
    assert!(
        !wants_title(TitleMode::Auto, true, true, 20, true),
        "zoomed"
    );
}

#[test]
fn title_policy_always_and_off() {
    assert!(wants_title(TitleMode::Always, true, false, 2, false));
    assert!(
        !wants_title(TitleMode::Always, true, false, 1, true),
        "no room for content"
    );
    assert!(wants_title(TitleMode::Always, false, false, 20, true));
    assert!(wants_title(TitleMode::Always, true, true, 20, false));
    assert!(!wants_title(TitleMode::Off, true, false, 20, true));
}

#[test]
fn vt100_wide_char_resize_preserves_text_without_a_parser_reset() {
    let mut p = vt100::Parser::new(5, 4, 0);
    p.process("中中中中".as_bytes());
    p.screen_mut().set_size(5, 3);
    let r = contain_vt(&mut p, 5, 3, 0, |vt| vt.process("x中y".as_bytes()));
    assert_eq!(r, Some(()));
    assert_eq!(p.screen().size(), (5, 3));
    assert_eq!(
        p.screen().contents().replace(['\n', '\r', ' '], ""),
        "中中中中x中y"
    );
}

#[test]
fn vt_panic_guard_still_recovers_from_an_unexpected_parser_panic() {
    let mut p = vt100::Parser::new(5, 3, 0);
    p.process(b"before");
    let r: Option<()> = contain_vt(&mut p, 5, 3, 0, |_| panic!("synthetic parser failure"));
    assert!(r.is_none());
    assert_eq!(p.screen().size(), (5, 3));
    assert!(p.screen().contents().is_empty());
    p.process(b"ok");
    assert!(p.screen().contents().contains("ok"));
    assert_eq!(contain_vt(&mut p, 5, 3, 0, |_| 7), Some(7));
}

#[test]
fn terminal_title_callbacks_receive_chunked_osc_without_changing_screen_text() {
    let mut parser =
        super::PaneParser::new_with_callbacks(4, 80, 0, super::PaneCallbacks::default());
    parser.process(b"screen text\x1b]2;Review collab");
    assert_eq!(parser.callbacks().terminal_title, None);
    parser.process(b"oration task\x07");
    assert_eq!(
        parser.callbacks().terminal_title.as_deref(),
        Some("Review collaboration task")
    );
    assert_eq!(parser.screen().contents(), "screen text");
    parser.process("\x1b]0;協作修正\x1b\\".as_bytes());
    assert_eq!(
        parser.callbacks().terminal_title.as_deref(),
        Some("協作修正")
    );
    assert_eq!(parser.screen().contents(), "screen text");
    parser.process(b"\x1b]2;Review;collab;");
    assert_eq!(
        parser.callbacks().terminal_title.as_deref(),
        Some("協作修正")
    );
    parser.process(b"task\x07");
    assert_eq!(
        parser.callbacks().terminal_title.as_deref(),
        Some("Review;collab;task")
    );
    parser.process("\x1b]0;修正;;驗證;\x1b\\".as_bytes());
    assert_eq!(
        parser.callbacks().terminal_title.as_deref(),
        Some("修正;;驗證;")
    );
    parser.process(b"\x1b]52;c;ignored\x07");
    assert_eq!(
        parser.callbacks().terminal_title.as_deref(),
        Some("修正;;驗證;")
    );
    assert_eq!(parser.screen().contents(), "screen text");
    parser.process(b"\x1b]2;\x07");
    assert_eq!(parser.callbacks().terminal_title, None);
}

#[test]
fn terminal_title_callbacks_sanitize_and_bound_untrusted_display_text() {
    use vt100::Callbacks;
    let mut parser =
        super::PaneParser::new_with_callbacks(4, 80, 0, super::PaneCallbacks::default());
    let mut callbacks = super::PaneCallbacks::default();
    callbacks.set_window_title(
        parser.screen_mut(),
        "  Review\n\t\u{202e}修正\u{2066}  ".as_bytes(),
    );
    assert_eq!(callbacks.terminal_title.as_deref(), Some("Review修正"));
    callbacks.set_window_title(parser.screen_mut(), "界".repeat(100).as_bytes());
    assert_eq!(
        callbacks.terminal_title.as_deref().unwrap().chars().count(),
        80
    );
    callbacks.set_window_title(parser.screen_mut(), b" \t\r\n ");
    assert_eq!(callbacks.terminal_title, None);
}

#[test]
fn osc52_writes_are_captured_for_the_clipboard_and_reads_are_ignored() {
    let mut parser =
        super::PaneParser::new_with_callbacks(4, 80, 0, super::PaneCallbacks::default());
    let encoded = crate::copy::base64("選取 text\n".as_bytes());
    // Split across reads, as a pane reader may deliver it.
    let seq = format!("before\x1b]52;c;{encoded}\x07after");
    let (head, tail) = seq.split_at(12);
    parser.process(head.as_bytes());
    assert_eq!(parser.callbacks().clipboard, None);
    parser.process(tail.as_bytes());
    assert_eq!(
        parser.callbacks_mut().clipboard.take().as_deref(),
        Some("選取 text\n")
    );
    assert_eq!(parser.screen().contents(), "beforeafter");
    // A read request never produces clipboard text.
    parser.process(b"\x1b]52;c;?\x07");
    assert_eq!(parser.callbacks().clipboard, None);
    // An oversized payload is dropped.
    let huge = "A".repeat(super::model::OSC52_MAX_ENCODED + 4);
    parser.process(format!("\x1b]52;c;{huge}\x07").as_bytes());
    assert_eq!(parser.callbacks().clipboard, None);
}

#[test]
fn osc133_marks_survive_chunked_input() {
    use super::model::{ShellMark, ShellPhase};
    let mut parser =
        super::PaneParser::new_with_callbacks(4, 80, 0, super::PaneCallbacks::default());
    assert_eq!(parser.callbacks().shell, None);
    assert!(parser.callbacks().command_finished.is_empty());

    // Split 133;A across chunks (BEL terminator).
    parser.process(b"prompt\x1b]13");
    assert_eq!(parser.callbacks().shell, None);
    parser.process(b"3;A\x07$ ");
    assert_eq!(
        parser.callbacks().shell,
        Some(ShellMark {
            phase: ShellPhase::Prompt,
            exit_code: None,
        })
    );
    assert_eq!(parser.screen().contents(), "prompt$ ");

    // 133;B with ST terminator (\x1b\\), split mid-sequence across reads.
    parser.process(b"\x1b]133;");
    assert_eq!(
        parser.callbacks().shell.map(|m| m.phase),
        Some(ShellPhase::Prompt)
    );
    parser.process(b"B\x1b\\ls");
    assert_eq!(
        parser.callbacks().shell,
        Some(ShellMark {
            phase: ShellPhase::Input,
            exit_code: None,
        })
    );
    assert_eq!(parser.screen().contents(), "prompt$ ls");

    // 133;C with extra shell metadata parameter.
    parser.process(b"\x1b]133;C;aid=42\x07");
    assert_eq!(
        parser.callbacks().shell,
        Some(ShellMark {
            phase: ShellPhase::Running,
            exit_code: None,
        })
    );

    // 133;D;0 chunked across multiple reads.
    parser.process(b"\x1b]133;D;");
    assert!(parser.callbacks().command_finished.is_empty());
    parser.process(b"0\x07");
    assert_eq!(
        parser.callbacks().shell,
        Some(ShellMark {
            phase: ShellPhase::Finished,
            exit_code: Some(0),
        })
    );
    assert_eq!(parser.callbacks().command_finished, vec![Some(0)]);
}

#[test]
fn osc133_d_parses_exit_code_and_rejects_garbage() {
    use super::model::{ShellMark, ShellPhase};
    let mut parser =
        super::PaneParser::new_with_callbacks(4, 80, 0, super::PaneCallbacks::default());

    // 133;D without an exit code.
    parser.process(b"\x1b]133;D\x07");
    assert_eq!(
        parser.callbacks().shell,
        Some(ShellMark {
            phase: ShellPhase::Finished,
            exit_code: None,
        })
    );
    assert_eq!(
        std::mem::take(&mut parser.callbacks_mut().command_finished),
        vec![None]
    );

    // Positive, negative (Windows NTSTATUS), and trailing metadata exit codes.
    parser.process(b"\x1b]133;D;127\x07");
    assert_eq!(
        parser.callbacks().shell,
        Some(ShellMark {
            phase: ShellPhase::Finished,
            exit_code: Some(127),
        })
    );
    parser.process(b"\x1b]133;D;-1073741510;aid=9\x07");
    let expected = Some(ShellMark {
        phase: ShellPhase::Finished,
        exit_code: Some(-1073741510),
    });
    assert_eq!(parser.callbacks().shell, expected);
    assert_eq!(
        std::mem::take(&mut parser.callbacks_mut().command_finished),
        vec![Some(127), Some(-1073741510)]
    );

    // Garbage exit codes and unknown OSC 133 phases are ignored without clobbering state.
    for garbage in [
        b"\x1b]133;D;abc\x07".as_slice(),
        b"\x1b]133;D;12abc\x07",
        b"\x1b]133;D;+1\x07",
        b"\x1b]133;D;-\x07",
        b"\x1b]133;D;99999999999999999\x07",
        b"\x1b]133;D;0x10\x07",
        b"\x1b]133;Z\x07",
        b"\x1b]133;a\x07",
        b"\x1b]133\x07",
    ] {
        parser.process(garbage);
        assert_eq!(
            parser.callbacks().shell,
            expected,
            "garbage mutated shell: {garbage:?}"
        );
        assert!(
            parser.callbacks().command_finished.is_empty(),
            "garbage queued command_finished: {garbage:?}"
        );
    }

    // Verify pane_json serializes shell as {"phase", "exit_code"} | null and
    // draining command_finished emits pane.command_finished {pane, exit_code}.
    let (mut st, _, _) = super::mock_pane_state();
    assert_eq!(
        crate::api::pane_json(&st, 9).unwrap()["shell"],
        serde_json::Value::Null
    );
    st.panes
        .get_mut(&9)
        .unwrap()
        .parser
        .process(b"\x1b]133;D;42\x07\x1b]133;D\x07");
    let finished = std::mem::take(
        &mut st
            .panes
            .get_mut(&9)
            .unwrap()
            .parser
            .callbacks_mut()
            .command_finished,
    );
    assert_eq!(finished, vec![Some(42), None]);
    super::spawn::record_command_finished(&mut st, 9, finished);
    assert_eq!(
        crate::api::pane_json(&st, 9).unwrap()["shell"],
        serde_json::json!({"phase": "finished", "exit_code": null})
    );
    let shared = std::sync::Arc::new(std::sync::Mutex::new(st));
    let crate::api::Reply::Json(reply) = crate::events::handle(
        &shared,
        crate::events::Request::Read {
            after: 0,
            limit: 10,
            epoch: None,
            timeout_ms: 0,
            kinds: vec!["pane.command_finished".into()],
            pane: Some(9),
        },
    )
    .unwrap() else {
        panic!("expected JSON reply");
    };
    let events = reply["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[0]["data"],
        serde_json::json!({"pane": "p9", "exit_code": 42})
    );
    assert_eq!(
        events[1]["data"],
        serde_json::json!({"pane": "p9", "exit_code": null})
    );
}

#[test]
fn app_clipboard_never_reaches_terminal_clients_or_background_panes() {
    let mut st = super::test_state();
    let mut shown = super::test_session("shown", 80, 24, 1);
    // A second, inactive window holds pane 2.
    shown.windows.push(super::Window {
        id: 2,
        name: "w2".into(),
        manual_name: true,
        layout: crate::layout::Node::Leaf(2),
        active: 2,
        zoomed: false,
        layout_preset: None,
    });
    st.sessions.push(shown);
    st.clients.insert(1, super::test_client("shown"));

    // No desktop client is subscribed, and terminal clients are never written from
    // here (that would be I/O under the server lock), so nobody receives it.
    assert_eq!(st.app_clipboard(1, "active pane".into()), 0);
    assert_eq!(st.app_clipboard(2, "inactive window".into()), 0);
    assert_eq!(st.app_clipboard(99, "unknown pane".into()), 0);
    st.cfg.osc52 = false;
    assert_eq!(st.app_clipboard(1, "osc52 is off".into()), 0);
}

#[test]
fn agent_session_vars_are_not_inherited_by_panes() {
    for name in [
        "CLAUDECODE",
        "CLAUDE_CODE_CHILD_SESSION",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "claude_code_entrypoint",
        "CLAUDE_PID",
        "CLAUDE_EFFORT",
    ] {
        assert!(super::is_agent_session_var(name), "{name}");
    }
    for name in [
        "CLAUDE_CONFIG_DIR",
        "ANTHROPIC_API_KEY",
        "PATH",
        "CLAUDE",
        "CODEX_HOME",
    ] {
        assert!(
            !super::is_agent_session_var(name),
            "{name} is user configuration"
        );
    }
}

#[test]
fn pane_user_env_drops_retired_tmuxlike_names_from_restored_or_supplied_env() {
    let env = std::collections::BTreeMap::from([
        ("TMUXLIKE_PANE_ID".to_string(), "9".to_string()),
        ("TMUXLIKE".to_string(), "x".to_string()),
        ("FOO".to_string(), "1".to_string()),
        ("CREW_KEEP".to_string(), "2".to_string()),
        ("CREWDESK_KEEP".to_string(), "3".to_string()),
    ]);
    let kept: Vec<&str> = super::pane_user_env(&env)
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(kept, vec!["CREWDESK_KEEP", "FOO"]);
}

#[test]
fn original_product_vars_are_stripped_and_crewdesk_vars_are_kept() {
    for name in [
        "TMUXLIKE",
        "TMUXLIKE_PANE_ID",
        "TMUXLIKE_SOCKET",
        "tmuxlike_state",
        "CREW",
        "CREW_PANE_ID",
        "CREW_SOCKET",
    ] {
        assert!(crate::brand::is_legacy_env_name(name), "{name}");
    }
    for name in [
        "CREWDESK",
        "CREWDESK_PANE_ID",
        "CREWDESK_SOCKET",
        "TMUXLIKEX",
        "PATH",
    ] {
        assert!(!crate::brand::is_legacy_env_name(name), "{name}");
    }
}
