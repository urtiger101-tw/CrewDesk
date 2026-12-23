use super::*;

fn field(text: &str) -> RenameField {
    RenameField {
        text: text.into(),
        caret: text.chars().count(),
        ..RenameField::default()
    }
}

#[test]
fn rename_edits_by_char_not_byte() {
    let mut f = field("注音ab");
    rename_key(&mut f, PlatformKey::Backspace, None);
    assert_eq!((f.text.as_str(), f.caret), ("注音a", 3));
    rename_key(&mut f, PlatformKey::Home, None);
    rename_key(&mut f, PlatformKey::Delete, None);
    assert_eq!((f.text.as_str(), f.caret), ("音a", 0));
    rename_key(&mut f, PlatformKey::ArrowRight, None);
    rename_key(&mut f, PlatformKey::Other, Some("新"));
    assert_eq!((f.text.as_str(), f.caret), ("音新a", 2));
    rename_key(&mut f, PlatformKey::Other, Some("\u{3}"));
    assert_eq!(f.text, "音新a", "control characters are not inserted");
    rename_key(&mut f, PlatformKey::End, None);
    rename_key(&mut f, PlatformKey::ArrowRight, None);
    assert_eq!(f.caret, 3);
}

#[test]
fn machines_field_reuses_char_editor_and_ime_without_terminal_input() {
    let (mut host, sent) = host();
    host.set_dialog(Dialog::Machines(lan::MachinesDialog {
        field: field("a"),
        ..Default::default()
    }));
    host.event(ime_preedit("ni"));
    let Dialog::Machines(state) = &host.dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.field.preedit, "ni");
    host.event(ime_commit("你"));
    host.dialog_key(PlatformKey::ArrowLeft, None, None, false);
    host.dialog_key(PlatformKey::Backspace, None, None, false);
    host.dialog_key(PlatformKey::Other, Some("b"), None, false);
    let Dialog::Machines(state) = &host.dialog else {
        panic!("wrong dialog")
    };
    assert_eq!(state.field.text, "b你");
    assert_eq!(state.field.caret, 1);
    assert!(state.field.preedit.is_empty());
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn busy_machines_field_ignores_editing_ime_and_connect() {
    let (mut host, sent) = host();
    let state = lan::MachinesDialog {
        field: field("connection secret"),
        busy: true,
        ..Default::default()
    };
    host.set_dialog(Dialog::Machines(state.clone()));
    host.dialog_key(PlatformKey::Backspace, None, None, false);
    host.dialog_key(PlatformKey::Other, Some("x"), None, false);
    host.event(ime_preedit("ni"));
    host.event(ime_commit("你"));
    host.run_action(UiAction::Lan(lan::Action::Join));
    assert_eq!(host.dialog, Dialog::Machines(state));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn closing_machines_discards_connection_field_and_ime() {
    let (mut host, sent) = host();
    host.set_dialog(Dialog::Machines(lan::MachinesDialog {
        field: field("lan://192.168.1.2:7420#012345#secret"),
        ..Default::default()
    }));
    host.event(ime_preedit("ni"));
    assert!(!format!("{:?}", host.dialog).contains("012345"));
    host.run_action(UiAction::CloseDialog);
    assert_eq!(host.dialog, Dialog::None);
    host.run_action(UiAction::OpenMachines);
    assert_eq!(host.dialog, Dialog::Machines(Default::default()));
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn named_keys_cover_navigation_and_function_keys() {
    assert_eq!(Host::named(PlatformKey::ArrowUp), Some(TerminalKey::Up));
    assert_eq!(
        Host::named(PlatformKey::Function(12)),
        Some(TerminalKey::Function(12))
    );
    assert_eq!(Host::named(PlatformKey::Insert), Some(TerminalKey::Insert));
    assert_eq!(Host::named(PlatformKey::Space), None);
    assert_eq!(Host::named(PlatformKey::Other), None);
}

/// First point on the titlebar's middle row that the drag area (and nothing above it) owns.
fn blank_titlebar_point(host: &Host) -> (f32, f32) {
    (0..1280)
        .step_by(2)
        .map(|x| (x as f32, 16.0))
        .find(|&p| canvas::hit_at(&host.hits, p).map(|h| &h.action) == Some(&UiAction::TitleDrag))
        .expect("the titlebar has a blank drag area")
}

pub(super) fn key_event(key: PlatformKey) -> PlatformEvent {
    PlatformEvent::Key {
        window: WindowId(1),
        key,
        pressed: true,
        shift: false,
        ctrl: false,
        alt: false,
        meta: false,
        repeat: false,
        text: None,
        character: None,
    }
}

#[test]
fn caption_actions_map_to_their_window_requests() {
    let (mut host, _) = host();
    host.run_action(UiAction::WindowMinimize);
    host.run_action(UiAction::WindowToggleMaximize);
    host.run_action(UiAction::WindowClose);
    assert_eq!(
        host.requests,
        vec![
            WindowRequest::Minimize,
            WindowRequest::ToggleMaximize,
            WindowRequest::Close,
        ]
    );
}

#[test]
fn a_titlebar_press_moves_the_window_only_past_the_threshold_and_only_once() {
    let (mut host, _) = host();
    host.paint(1280.0, 800.0);
    let p = blank_titlebar_point(&host);
    // A small wobble before release is a click, never a move.
    let wobble = (p.0 + 2.0, p.1);
    host.pointer_button(true, p, 0);
    host.pointer_moved(wobble);
    host.pointer_button(false, wobble, 0);
    assert!(!host.requests.contains(&WindowRequest::DragMove));
    // Past the threshold: one move request, and the press is consumed.
    host.pointer_button(true, p, 0);
    host.pointer_moved((p.0 + 10.0, p.1));
    host.pointer_moved((p.0 + 20.0, p.1));
    let moves = host
        .requests
        .iter()
        .filter(|r| **r == WindowRequest::DragMove)
        .count();
    assert_eq!(moves, 1);
    assert!(host.press.is_none());
}

#[test]
fn a_double_click_on_the_titlebar_requests_a_maximize_toggle() {
    let (mut host, _) = host();
    host.paint(1280.0, 800.0);
    let p = blank_titlebar_point(&host);
    for _ in 0..2 {
        host.pointer_button(true, p, 0);
        host.pointer_button(false, p, 0);
    }
    assert_eq!(host.requests, vec![WindowRequest::ToggleMaximize]);
}

#[test]
fn a_right_click_on_the_titlebar_requests_the_system_menu_at_that_point() {
    let (mut host, _) = host();
    host.paint(1280.0, 800.0);
    let p = blank_titlebar_point(&host);
    host.pointer_button(true, p, 1);
    assert_eq!(
        host.requests,
        vec![WindowRequest::ShowSystemMenu { x: p.0, y: p.1 }]
    );
}

#[cfg(windows)]
#[test]
fn a_press_on_the_window_edge_requests_a_resize_and_leaves_no_press_behind() {
    let (mut host, _) = host();
    host.size = (1280.0, 800.0);
    host.paint(1280.0, 800.0);
    host.pointer_button(true, (2.0, 300.0), 0);
    assert_eq!(
        host.requests,
        vec![WindowRequest::DragResize(acme_platform::ResizeEdge::West)]
    );
    assert!(host.press.is_none());
    assert!(!host.pointer.pressed);
}

#[cfg(windows)]
#[test]
fn hovering_a_window_corner_shows_the_diagonal_resize_cursor() {
    let (mut host, _) = host();
    host.size = (1280.0, 800.0);
    host.paint(1280.0, 800.0);
    host.pointer_moved((2.0, 2.0));
    assert_eq!(host.cursor, CursorIcon::ResizeNwSe);
}

#[test]
fn maximized_changed_events_update_the_glyph_state() {
    let (mut host, _) = host();
    let event = |maximized| PlatformEvent::MaximizedChanged {
        window: WindowId(1),
        maximized,
    };
    assert!(host.event(event(true)));
    assert!(host.maximized);
    assert!(host.event(event(false)));
    assert!(!host.maximized);
}

#[test]
fn an_open_menu_takes_every_key_and_escape_closes_it() {
    let (mut host, sent) = host();
    host.menu = Some(MenuState {
        kind: MenuKind::NewTab,
        selected: 0,
    });
    host.event(key_event(PlatformKey::Other));
    assert!(host.menu.is_some(), "a letter keeps the menu open");
    host.event(key_event(PlatformKey::Escape));
    assert!(host.menu.is_none());
    assert!(
        sent.lock().unwrap().is_empty(),
        "nothing reaches the terminal"
    );
}

#[test]
fn new_tab_menu_runs_only_the_enabled_default_shell_row() {
    let (mut host, sent) = host();
    host.run_action(UiAction::ToggleNewTabMenu);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RefreshHubs]
    ));
    sent.lock().unwrap().clear();
    assert_eq!(host.menu.map(|m| m.kind), Some(MenuKind::NewTab));
    host.run_action(UiAction::NewTabFrom("local:claude".into()));
    assert!(host.menu.is_none());
    assert!(sent.lock().unwrap().is_empty());
    host.run_action(UiAction::ToggleNewTabMenu);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::RefreshHubs]
    ));
    sent.lock().unwrap().clear();
    host.run_action(UiAction::NewTabFrom("local:default".into()));
    assert!(host.menu.is_none());
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::NewTab]
    ));
}

#[test]
fn closing_a_tab_asks_first_and_then_sends_a_confirmed_close() {
    let (mut host, sent) = host();
    host.run_action(UiAction::CloseTab(1));
    assert!(matches!(host.dialog, Dialog::CloseTab { tab_id: 1, .. }));
    assert!(sent.lock().unwrap().is_empty());
    host.run_action(UiAction::ConfirmCloseTab(1));
    assert_eq!(host.dialog, Dialog::None);
    assert!(matches!(
        sent.lock().unwrap().as_slice(),
        [GuiAction::CloseTab {
            tab_id: 1,
            confirmed: true
        }]
    ));
}

#[test]
fn middle_click_on_a_tab_asks_to_close_that_tab() {
    let (mut host, _) = host();
    host.paint(1280.0, 800.0);
    let (tab_id, rect) = host
        .hits
        .iter()
        .find_map(|h| match h.action {
            UiAction::SwitchTab(id) => Some((id, h.rect)),
            _ => None,
        })
        .expect("the sample frame has a tab");
    let p = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    host.pointer_button(true, p, 2);
    assert!(matches!(
        host.dialog,
        Dialog::CloseTab { tab_id: id, .. } if id == tab_id
    ));
    host.pointer_button(false, p, 2);
    assert!(host.press.is_none());
}

#[test]
fn losing_focus_drops_a_titlebar_press_and_closes_the_menu() {
    let (mut host, _) = host();
    host.paint(1280.0, 800.0);
    let p = blank_titlebar_point(&host);
    host.pointer_button(true, p, 0);
    host.menu = Some(MenuState {
        kind: MenuKind::Overflow,
        selected: 0,
    });
    host.event(PlatformEvent::FocusChanged {
        window: WindowId(1),
        gained: false,
        node_id: 0,
    });
    assert!(host.press.is_none());
    assert!(host.menu.is_none());
}

pub(super) fn ime_commit(text: &str) -> PlatformEvent {
    PlatformEvent::ImeCommit {
        window: WindowId(1),
        text: text.into(),
    }
}

fn ime_preedit(text: &str) -> PlatformEvent {
    PlatformEvent::ImePreedit {
        window: WindowId(1),
        text: text.into(),
        cursor: acme_core::PreeditCursor::Hidden,
    }
}

#[test]
fn an_ime_cursor_in_graphemes_becomes_a_byte_range() {
    let (mut host, _) = host();
    // One Bopomofo letter, an accented e, a family emoji of five code points, then x.
    let (first, second, third) = ("ㄋ", "e\u{301}", "👨\u{200d}👩\u{200d}👧");
    let text = format!("{first}{second}{third}x");
    let mut send = |cursor| {
        host.event(PlatformEvent::ImePreedit {
            window: WindowId(1),
            text: text.clone(),
            cursor,
        });
        host.preedit_cursor
    };
    let range = |start, end| acme_core::PreeditCursor::Range { start, end };
    assert_eq!(
        send(range(1, 3)),
        Some((first.len(), text.len() - 1)),
        "graphemes, not chars or bytes"
    );
    assert_eq!(
        send(range(9, 0)),
        Some((text.len(), 0)),
        "reversed and past the end"
    );
    assert_eq!(
        send(range(2, 2)).map(|(a, b)| a == b),
        Some(true),
        "a caret"
    );
    assert_eq!(send(acme_core::PreeditCursor::Hidden), None);
}

#[test]
fn ime_input_reaches_the_pane_when_no_menu_is_open() {
    let (mut host, sent) = host();
    host.event(ime_preedit("ni"));
    assert_eq!(host.preedit, "ni");
    host.event(ime_commit("你"));
    assert!(host.preedit.is_empty());
    assert!(!sent.lock().unwrap().is_empty(), "control: text is sent");
}

#[test]
fn a_subagent_card_keeps_focus_and_pointer_input_away_from_the_terminal() {
    use crate::subagent::{ChildState, ChildView, Snapshot};
    let (mut host, sent) = host();
    host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
    host.app.state.subagents = Some(Arc::new(Snapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        children: vec![ChildView {
            pane_id: 1,
            source: "claude:s".into(),
            child: "a".into(),
            agent: None,
            label: "Explore".into(),
            state: ChildState::Running,
            message: None,
            content: "reading".into(),
            truncated: false,
            stop_reported: false,
        }],
    }));
    host.size = (1800.0, 1200.0);
    host.paint(1800.0, 1200.0);
    let focused = host.active_pane();
    let card = host
        .hits
        .iter()
        .rev()
        .find(|h| matches!(h.action, UiAction::SubagentCard { .. }))
        .expect("painted card")
        .rect;
    let point = (card[0] + card[2] / 2.0, card[1] + card[3] / 2.0);
    // The first paint legitimately publishes the viewport; only what follows counts.
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_button(false, point, 0);
    host.scroll(point, 32.0);
    assert!(
        sent.lock().unwrap().is_empty(),
        "the card sent input or focus to a pane: {:?}",
        sent.lock().unwrap()
    );
    assert_eq!(host.active_pane(), focused);
    host.event(ime_commit("x"));
    assert!(
        matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::TextCommit { .. }]
        ),
        "typing must still reach the parent terminal"
    );
}

#[test]
fn an_image_preview_card_keeps_focus_and_pointer_input_away_from_the_terminal() {
    use crate::desktop_model::{DecodedImagePreview, ImagePreviewSnapshot};
    use acme_core::{ImageKey, Rgba8Image};
    let (mut host, sent) = host();
    host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
    let key = ImageKey::new(1);
    let pixels: Arc<[u8]> = vec![255u8; 100 * 100 * 4].into();
    let img = Rgba8Image::new(key, 1, 100, 100, pixels).expect("rgba8 image");
    host.app.state.image_previews = Some(Arc::new(ImagePreviewSnapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        previews: vec![DecodedImagePreview {
            pane_id: 1,
            id: 1,
            revision: 1,
            width: 100,
            height: 100,
            sha256: "0".repeat(64),
            image: img,
        }],
    }));
    host.size = (1800.0, 1200.0);
    host.paint(1800.0, 1200.0);
    let focused = host.active_pane();
    let card = host
        .hits
        .iter()
        .rev()
        .find(|h| matches!(h.action, UiAction::ImagePreviewCard { .. }))
        .expect("painted image preview card")
        .rect;
    let point = (card[0] + card[2] / 2.0, card[1] + card[3] / 2.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, point, 0);
    host.pointer_button(false, point, 0);
    host.scroll(point, 32.0);
    assert!(
        sent.lock().unwrap().is_empty(),
        "the card sent input or focus to a pane: {:?}",
        sent.lock().unwrap()
    );
    assert_eq!(host.active_pane(), focused);

    let close = host
        .hits
        .iter()
        .rev()
        .find(|h| matches!(h.action, UiAction::DismissImagePreview { .. }))
        .expect("close button")
        .rect;
    let close_point = (close[0] + close[2] / 2.0, close[1] + close[3] / 2.0);
    sent.lock().unwrap().clear();
    host.pointer_button(true, close_point, 0);
    host.pointer_button(false, close_point, 0);
    assert!(sent.lock().unwrap().is_empty());
    assert_eq!(host.active_pane(), focused);

    host.event(ime_commit("x"));
    assert!(
        matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::TextCommit { .. }]
        ),
        "typing must still reach the parent terminal"
    );
}

#[test]
fn focus_loss_escape_and_a_second_button_end_an_image_card_drag() {
    use crate::desktop_acme::image_float::Part;
    use crate::desktop_model::{DecodedImagePreview, ImagePreviewSnapshot};
    use acme_core::{ImageKey, Rgba8Image};
    let (mut host, _) = host();
    host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
    let pixels: Arc<[u8]> = vec![255u8; 100 * 100 * 4].into();
    let img = Rgba8Image::new(ImageKey::new(1), 1, 100, 100, pixels).expect("rgba8 image");
    host.app.state.image_previews = Some(Arc::new(ImagePreviewSnapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        previews: vec![DecodedImagePreview {
            pane_id: 1,
            id: 1,
            revision: 1,
            width: 100,
            height: 100,
            sha256: "0".repeat(64),
            image: img,
        }],
    }));
    host.size = (1800.0, 1200.0);
    host.paint(1800.0, 1200.0);
    let card = host
        .hits
        .iter()
        .rev()
        .find(|h| matches!(h.action, UiAction::ImagePreviewCard { .. }))
        .expect("painted image preview card")
        .rect;
    let x = card[0] + card[2] / 2.0;
    let header = (0..card[3] as i32)
        .map(|dy| (x, card[1] + dy as f32))
        .find(|&p| matches!(host.image_floats.part_at(p), Some((_, Part::Header))))
        .expect("card header");

    host.pointer_button(true, header, 0);
    assert!(host.image_floats.is_interacting());
    host.event(PlatformEvent::FocusChanged {
        window: WindowId(1),
        gained: false,
        node_id: 0,
    });
    assert!(!host.image_floats.is_interacting(), "focus loss");

    host.pointer_button(true, header, 0);
    assert!(host.image_floats.is_interacting());
    host.event(key_event(PlatformKey::Escape));
    assert!(!host.image_floats.is_interacting(), "Escape");

    host.pointer_button(true, header, 0);
    assert!(host.image_floats.is_interacting());
    host.pointer_button(true, header, 1);
    assert!(!host.image_floats.is_interacting(), "second button");
    assert!(host.press.is_none(), "the second button starts nothing");
}

#[test]
fn paging_to_the_last_subagent_never_touches_the_terminal() {
    use crate::subagent::{ChildState, ChildView, Snapshot};
    let (mut host, sent) = host();
    host.app.state.connection = crate::desktop_model::ConnectionState::Connected;
    let child = |index: usize| ChildView {
        pane_id: 1,
        source: "claude:s".into(),
        child: format!("c{index}"),
        agent: None,
        label: "Explore".into(),
        state: ChildState::Running,
        message: None,
        content: (0..40)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n"),
        truncated: false,
        stop_reported: false,
    };
    host.app.state.subagents = Some(Arc::new(Snapshot {
        daemon_epoch: "e".into(),
        revision: 1,
        children: (0..16).map(child).collect(),
    }));
    host.size = (1800.0, 1200.0);
    host.paint(1800.0, 1200.0);
    let focused = host.active_pane();
    sent.lock().unwrap().clear();
    let shown = |host: &Host| -> Vec<String> {
        host.hits
            .iter()
            .filter_map(|h| match &h.action {
                UiAction::SubagentCard { key, .. } => Some(key.child.clone()),
                _ => None,
            })
            .collect()
    };
    let centre = |rect: [f32; 4]| (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    let mut reached = 0;
    for _ in 0..16 {
        let next = host.hits.iter().rev().find_map(|h| match h.action {
            UiAction::SubagentPage { start, .. } if start > reached => Some((start, h.rect)),
            _ => None,
        });
        let Some((start, rect)) = next else { break };
        reached = start;
        let point = centre(rect);
        host.pointer_button(true, point, 0);
        host.pointer_button(false, point, 0);
        host.paint(1800.0, 1200.0);
    }
    assert!(
        shown(&host).contains(&"c15".to_owned()),
        "the last child must be reachable: {:?}",
        shown(&host)
    );
    let point = host
        .hits
        .iter()
        .rev()
        .find_map(|h| matches!(h.action, UiAction::SubagentCard { .. }).then_some(h.rect))
        .map(centre)
        .unwrap();
    assert!(host.scroll(point, 32.0), "the wheel moves the card's text");
    assert!(
        sent.lock().unwrap().is_empty(),
        "paging sent input to a pane: {:?}",
        sent.lock().unwrap()
    );
    assert_eq!(host.active_pane(), focused);
}

fn offline_controller(host: &mut Host) {
    let dir = std::env::temp_dir().join(format!(
        "crew-host-controller-absent-{}",
        std::process::id()
    ));
    host.controller_jobs = controller::Jobs::with_store(controller::Store::new(dir));
}

fn settle_controller(host: &mut Host) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        host.wake();
        let Dialog::Controller(panel) = &host.dialog else {
            panic!("the controller dialog is open");
        };
        if !panel.busy {
            return;
        }
        assert!(Instant::now() < deadline, "controller load timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_controller_is_optional_and_closing_it_keeps_the_draft() {
    let (mut host, sent) = host();
    offline_controller(&mut host);
    host.run_action(UiAction::OpenController);
    settle_controller(&mut host);
    host.event(ime_commit("整理解析器"));
    let Dialog::Controller(panel) = &host.dialog else {
        panic!("the controller dialog is open");
    };
    assert_eq!(panel.objective.text, "整理解析器");
    assert!(
        sent.lock().unwrap().is_empty(),
        "typing stayed in the dialog"
    );

    host.run_action(UiAction::CloseDialog);
    assert!(!host.modal());
    host.event(ime_commit("x"));
    assert!(
        matches!(
            sent.lock().unwrap().as_slice(),
            [GuiAction::TextCommit { .. }]
        ),
        "the terminal works with the controller closed"
    );

    host.run_action(UiAction::OpenController);
    settle_controller(&mut host);
    let Dialog::Controller(panel) = &host.dialog else {
        panic!("the controller dialog is open");
    };
    assert_eq!(panel.objective.text, "整理解析器", "the draft survived");
}

#[test]
fn tab_moves_between_controller_fields_without_reaching_a_pane() {
    let (mut host, sent) = host();
    offline_controller(&mut host);
    host.run_action(UiAction::OpenController);
    settle_controller(&mut host);
    host.event(key_event(PlatformKey::Tab));
    let Dialog::Controller(panel) = &host.dialog else {
        panic!("the controller dialog is open");
    };
    assert_eq!(panel.active, controller::FieldId::Cwd);
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn an_invalid_launch_stays_in_the_dialog_and_starts_nothing() {
    let (mut host, sent) = host();
    host.run_action(UiAction::OpenLaunch);
    let Dialog::Launch(state) = &host.dialog else {
        panic!("the launch dialog is open");
    };
    assert_eq!(state.parent, host.active_pane());
    host.run_action(UiAction::SubmitLaunch);
    let Dialog::Launch(state) = &host.dialog else {
        panic!("the launch dialog stays open");
    };
    assert!(!state.message.is_empty());
    assert!(host.launches.keys().is_empty());
    assert!(sent.lock().unwrap().is_empty());
}

#[test]
fn launch_is_unavailable_on_a_remote_hub() {
    let (mut host, _sent) = host();
    host.app.state.active_hub = "lan-machine".into();
    host.run_action(UiAction::OpenLaunch);
    let Dialog::Launch(state) = &mut host.dialog else {
        panic!("the launch dialog is open");
    };
    assert!(state.unavailable);
    state.field.text = "agy -p hello".into();
    host.run_action(UiAction::SubmitLaunch);
    assert!(host.launches.keys().is_empty(), "nothing ran");
}

#[test]
fn ime_input_is_ignored_while_a_menu_is_open() {
    let (mut host, sent) = host();
    host.menu = Some(MenuState {
        kind: MenuKind::Overflow,
        selected: 0,
    });
    host.event(ime_preedit("ni"));
    assert!(
        host.preedit.is_empty(),
        "no composition starts under a menu"
    );
    host.event(ime_commit("你"));
    assert!(
        sent.lock().unwrap().is_empty(),
        "committed text never reaches the pane"
    );
    assert!(host.menu.is_some(), "IME input does not close the menu");
}

pub(super) fn open_new_tab_menu(host: &mut Host) {
    host.paint(1280.0, 800.0);
    host.run_action(UiAction::ToggleNewTabMenu);
    host.paint(1280.0, 800.0);
}

/// Centre of the painted hit that runs `action`.
fn hit_centre(host: &Host, action: &UiAction) -> (f32, f32) {
    let rect = host
        .hits
        .iter()
        .find(|h| &h.action == action)
        .unwrap_or_else(|| panic!("no hit for {action:?}"))
        .rect;
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

#[test]
fn hovering_a_new_tab_settings_row_selects_it_so_enter_opens_settings() {
    let (mut host, sent) = host();
    open_new_tab_menu(&mut host);
    let settings = host.chrome_model(false).new_tab_menu.entries.len();
    host.pointer_moved(hit_centre(&host, &UiAction::SelectMenuItem(settings)));
    assert_eq!(host.menu.map(|m| m.selected), Some(settings));
    host.event(key_event(PlatformKey::Enter));
    assert!(host.menu.is_none());
    assert_eq!(host.dialog, Dialog::Settings);
    // Painting may send viewport updates; only a NewTab would mean Enter ran row 0.
    assert!(
        !sent
            .lock()
            .unwrap()
            .iter()
            .any(|a| matches!(a, GuiAction::NewTab)),
        "Enter did not run the default shell row"
    );
}

#[test]
fn hovering_a_disabled_new_tab_row_leaves_the_selection_alone() {
    let (mut host, _) = host();
    host.app.state.hubs = vec![crate::desktop_model::HubInfo {
        id: "m1".into(),
        label: "offline".into(),
        lan: true,
        connection: crate::desktop_model::ConnectionState::Unavailable,
        profiles: vec![],
        accounts: Vec::new(),
    }];
    open_new_tab_menu(&mut host);
    // The remote default row is disabled after its machine heading.
    let (x, y) = hit_centre(&host, &UiAction::SelectMenuItem(0));
    host.pointer_moved((
        x,
        y + crate::desktop_acme::menu::MENU_ROW_H + crate::desktop_acme::menu::MENU_HEADER_H,
    ));
    assert_eq!(host.menu.map(|m| m.selected), Some(0));
}

#[test]
fn closing_the_only_tab_flags_the_last_tab_and_reports_known_panes() {
    let (mut host, _) = host();
    host.run_action(UiAction::CloseTab(1));
    assert!(matches!(
        host.dialog,
        Dialog::CloseTab {
            tab_id: 1,
            panes: Some(2),
            is_last: false,
            ..
        }
    ));
    // Tab 2 is not the active tab, so the frame does not give its pane count.
    host.run_action(UiAction::CloseTab(2));
    assert!(matches!(
        host.dialog,
        Dialog::CloseTab {
            tab_id: 2,
            panes: None,
            is_last: false,
            ..
        }
    ));
    let mut only = crate::desktop_acme::snapshot::sample_frame();
    only.tabs.truncate(1);
    host.app.state.frame = Some(Arc::new(only));
    host.run_action(UiAction::CloseTab(1));
    assert!(matches!(
        host.dialog,
        Dialog::CloseTab {
            tab_id: 1,
            panes: Some(2),
            is_last: true,
            ..
        }
    ));
}

#[test]
fn enter_still_cancels_the_last_tab_dialog() {
    let (mut host, sent) = host();
    let mut only = crate::desktop_acme::snapshot::sample_frame();
    only.tabs.truncate(1);
    host.app.state.frame = Some(Arc::new(only));
    host.run_action(UiAction::CloseTab(1));
    host.event(key_event(PlatformKey::Enter));
    assert_eq!(host.dialog, Dialog::None);
    assert!(sent.lock().unwrap().is_empty(), "no close is sent");
}

#[test]
fn with_native_decorations_the_titlebar_drag_area_does_nothing() {
    let (mut host, _) = host();
    host.own_caption = false;
    host.paint(1280.0, 800.0);
    let p = blank_titlebar_point(&host);
    // Drag past the threshold, a double click and a right click: none is ours to handle.
    host.pointer_button(true, p, 0);
    host.pointer_moved((p.0 + 20.0, p.1));
    host.pointer_button(false, p, 0);
    for _ in 0..2 {
        host.pointer_button(true, p, 0);
        host.pointer_button(false, p, 0);
    }
    host.pointer_button(true, p, 1);
    host.pointer_button(false, p, 1);
    assert!(host.requests.is_empty(), "{:?}", host.requests);
    assert!(host.press.is_none());
}

#[test]
fn the_window_outline_is_drawn_only_with_the_custom_caption() {
    let (mut host, _) = host();
    let window = crate::desktop_acme::paint::rect([0.0, 0.0, 1280.0, 800.0]);
    let has_outline = |host: &mut Host| {
        host.paint(1280.0, 800.0).commands().iter().any(|cmd| {
            matches!(cmd, acme_core::DrawCommand::Quad(q)
                if q.border_width == 1.0 && q.rect == window)
        })
    };
    assert!(has_outline(&mut host), "custom caption draws the outline");
    host.own_caption = false;
    assert!(!has_outline(&mut host), "native frame draws no outline");
}
