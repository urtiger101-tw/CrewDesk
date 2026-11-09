//! Tests for `chrome.rs`.
use super::super::canvas::{Hit, Pointer, contains};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use crate::desktop_protocol::PaneState;
use acme_core::{Color, DrawCommand, Scene};

const WINDOW: [f32; 4] = [0.0, 0.0, 800.0, 600.0];
const TITLEBAR: [f32; 4] = [10.0, 10.0, 1180.0, 46.0];

/// Draws with a fresh canvas and returns the scene and the registered hits.
fn run(zh: bool, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    run_at(zh, Pointer::default(), draw)
}

/// Like [`run`], with the pointer at `pointer`.
fn run_at(zh: bool, pointer: Pointer, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(zh));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer,
        zh,
        hits: Vec::new(),
    };
    draw(&mut canvas);
    let hits = std::mem::take(&mut canvas.hits);
    (scene, hits)
}

fn actions(hits: &[Hit]) -> Vec<UiAction> {
    hits.iter().map(|h| h.action.clone()).collect()
}

fn tab(id: u64, title: &str, active: bool) -> TabModel {
    TabModel {
        tab_id: id,
        title: title.into(),
        state: Some(PaneState::Working),
        active,
        host: None,
    }
}

#[test]
fn layout_keeps_panes_between_bars_and_never_negative() {
    let l = layout(1200.0, 800.0, false);
    assert_eq!(l.titlebar, [10.0, 10.0, 1180.0, 46.0]);
    assert_eq!(l.sidebar, None);
    assert_eq!(l.statusbar, [10.0, 760.0, 1180.0, 30.0]);
    assert_eq!(l.panes, [10.0, 64.0, 1180.0, 688.0]);

    let open = layout(1200.0, 800.0, true);
    assert_eq!(open.sidebar, Some([10.0, 64.0, 280.0, 688.0]));
    assert_eq!(open.panes[0], 298.0, "sidebar plus spacing");
    assert_eq!(open.panes[2], 892.0);

    for (w, h, sidebar) in [
        (200.0, 120.0, false),
        (200.0, 120.0, true),
        (0.0, 0.0, true),
        (-5.0, -5.0, true),
    ] {
        let l = layout(w, h, sidebar);
        for r in [l.titlebar, l.panes, l.statusbar]
            .into_iter()
            .chain(l.sidebar)
        {
            assert!(
                r[2] >= 0.0 && r[3] >= 0.0,
                "negative size {r:?} for {w}x{h}"
            );
        }
    }
    let tiny = layout(200.0, 120.0, false);
    assert!(tiny.panes[1] >= tiny.titlebar[1] + tiny.titlebar[3]);
    assert!(tiny.panes[1] + tiny.panes[3] <= tiny.statusbar[1]);
}

#[test]
fn titlebar_registers_every_action_and_one_hit_per_tab() {
    let model = ChromeModel {
        autofocus: "tabs".into(),
        tabs: vec![tab(1, "alpha", true), tab(2, "beta", false)],
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    let got = actions(&hits);
    for expected in [
        UiAction::ToggleSidebar,
        UiAction::NewTab,
        UiAction::NewPane,
        UiAction::ToggleAutofocus,
        UiAction::ToggleLanguage,
        UiAction::OpenAbout,
        UiAction::OpenQuit,
        UiAction::SwitchTab(1),
        UiAction::SwitchTab(2),
    ] {
        assert!(got.contains(&expected), "missing {expected:?} in {got:?}");
    }
    let switches = got
        .iter()
        .filter(|a| matches!(a, UiAction::SwitchTab(_)))
        .count();
    assert_eq!(switches, 2);
    assert!(scene.validate().is_ok());
}

#[test]
fn titlebar_drops_tabs_that_do_not_fit() {
    let tabs: Vec<TabModel> = (0..40)
        .map(|i| tab(i, &format!("a long tab title number {i}"), false))
        .collect();
    let model = ChromeModel {
        tabs,
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| titlebar(c, [10.0, 10.0, 900.0, 46.0], &model));
    let new_tab = hits
        .iter()
        .find(|h| h.action == UiAction::NewTab)
        .expect("new tab button");
    let switches: Vec<&Hit> = hits
        .iter()
        .filter(|h| matches!(h.action, UiAction::SwitchTab(_)))
        .collect();
    assert!(
        !switches.is_empty() && switches.len() < 40,
        "{} tabs kept",
        switches.len()
    );
    assert!(
        switches
            .iter()
            .all(|h| h.rect[0] + h.rect[2] <= new_tab.rect[0]),
        "tabs stay left of the actions"
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn titlebar_labels_follow_the_language() {
    let zh = titlebar_actions(true, "off");
    let en = titlebar_actions(false, "off");
    let zh_texts: Vec<&str> = zh.iter().map(|b| b.text.as_str()).collect();
    let en_texts: Vec<&str> = en.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(
        zh_texts,
        ["+ 分頁", "+ 窗格", "自動焦點：off", "EN", "ⓘ", "⏏"]
    );
    assert_eq!(
        en_texts,
        ["+ Tab", "+ Pane", "AutoFocus: off", "中", "ⓘ", "⏏"]
    );
    assert_eq!(zh[2].kind, ButtonKind::Ghost, "off is not an accent toggle");
    assert_eq!(titlebar_actions(false, "tabs")[2].kind, ButtonKind::Accent);
}

#[test]
fn agent_tab_chips_keep_their_switch_hit_clear_of_ghost_tools() {
    let model = ChromeModel {
        tabs: vec![tab(1, "a long agent task title", true)],
        agents: vec![AgentModel {
            pane_id: 1,
            tab_id: 1,
            agent: Some("claude".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    for width in [800.0, 1280.0, 1920.0] {
        let (scene, hits) = run(false, |c| {
            titlebar(c, [10.0, 10.0, width - 20.0, 46.0], &model)
        });
        let tab = hits
            .iter()
            .find(|h| h.action == UiAction::SwitchTab(1))
            .unwrap();
        assert_eq!(
            hit_at(
                &hits,
                (
                    tab.rect[0] + tab.rect[2] / 2.0,
                    tab.rect[1] + tab.rect[3] / 2.0
                )
            )
            .unwrap()
            .action,
            UiAction::SwitchTab(1)
        );
        assert!(
            hits.iter()
                .filter(|h| matches!(h.action, UiAction::NewTab | UiAction::NewPane))
                .all(|h| tab.rect[0] + tab.rect[2] <= h.rect[0])
        );
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn statusbar_draws_visible_state_dots_without_adding_input_hits() {
    let mut model = ChromeModel {
        connection: "connected",
        autofocus: "off".into(),
        font_size: FONT_DEFAULT,
        ..Default::default()
    };
    let area = [10.0, 760.0, 1180.0, 30.0];
    let (base, _) = run(false, |c| statusbar(c, area, &model));
    for state in [PaneState::Working, PaneState::Blocked, PaneState::Done] {
        model.agents.push(AgentModel {
            state,
            ..Default::default()
        });
    }
    let (scene, hits) = run(false, |c| statusbar(c, area, &model));
    let quads = |scene: &Scene| {
        scene
            .commands()
            .iter()
            .filter(|cmd| matches!(cmd, DrawCommand::Quad(_)))
            .count()
    };
    assert_eq!(quads(&scene), quads(&base) + 3);
    assert!(
        hits.is_empty(),
        "decorative states do not intercept terminal input"
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn status_dots_are_bounded_and_yield_space_to_a_notice() {
    let mut model = ChromeModel {
        connection: "connected",
        autofocus: "off".into(),
        font_size: FONT_DEFAULT,
        agents: vec![
            AgentModel {
                state: PaneState::Blocked,
                ..Default::default()
            };
            100
        ],
        ..Default::default()
    };
    let warning = theme::to_color(theme::theme().colors.warning);
    for width in [420.0, 720.0, 1280.0] {
        for notice in ["", "No image or files could be read"] {
            model.notice = notice.into();
            let (scene, hits) = run(false, |c| statusbar(c, [10.0, 760.0, width, 30.0], &model));
            let dots: Vec<_> = scene
                .commands()
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCommand::Quad(q) if q.color == warning => Some(q),
                    _ => None,
                })
                .collect();
            if !notice.is_empty() {
                assert!(dots.is_empty(), "notice gets all remaining space");
            }
            for dot in dots {
                assert!(
                    dot.rect.origin.x.get() >= 10.0
                        && dot.rect.origin.x.get() + dot.rect.size.width.get()
                            <= 10.0 + width - PAD
                );
                assert!(
                    dot.rect.origin.y.get() >= 760.0
                        && dot.rect.origin.y.get() + dot.rect.size.height.get() <= 790.0
                );
            }
            assert!(hits.is_empty());
            assert!(scene.validate().is_ok());
        }
    }
}

#[test]
fn statusbar_has_no_hits_and_a_valid_scene() {
    let model = ChromeModel {
        connection: "connected",
        autofocus: "off".into(),
        notice: "warning text".into(),
        ..Default::default()
    };
    let (scene, hits) = run(true, |c| statusbar(c, [10.0, 760.0, 1180.0, 30.0], &model));
    assert!(hits.is_empty());
    assert!(!scene.commands().is_empty());
    assert!(scene.validate().is_ok());
}

#[test]
fn empty_panes_message_depends_on_connection_and_language() {
    assert_eq!(empty_panes_message(false, true), "No panes in this tab");
    assert_eq!(empty_panes_message(true, true), "此分頁沒有窗格");
    assert_eq!(
        empty_panes_message(false, false),
        "Connecting to the CrewDesk daemon…"
    );
    assert_eq!(
        empty_panes_message(true, false),
        "正在連線 CrewDesk 常駐程式…"
    );
    let model = ChromeModel {
        connection: "connecting",
        ..Default::default()
    };
    let (scene, _) = run(false, |c| empty_panes(c, WINDOW, &model));
    assert!(!scene.commands().is_empty());
}

#[test]
fn quit_dialog_registers_cancel_then_quit_all() {
    let model = ChromeModel {
        dialog: Dialog::Quit,
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| assert!(dialog(c, WINDOW, &model).is_none()));
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog,
            UiAction::QuitAll
        ]
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn about_dialog_registers_close_after_the_card() {
    let model = ChromeModel {
        dialog: Dialog::About,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| {
        dialog(c, WINDOW, &model);
    });
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog
        ]
    );
}

#[test]
fn rename_dialog_returns_an_ime_rect_inside_the_card() {
    let field = RenameField {
        text: "分頁一".into(),
        caret: 1,
        preedit: "ni".into(),
        error: "name taken".into(),
    };
    let model = ChromeModel {
        dialog: Dialog::Rename(field),
        ..Default::default()
    };
    let (_, hits) = run(true, |c| {
        let caret = dialog(c, WINDOW, &model).expect("rename returns a caret");
        let card = c.hits[1].rect;
        assert!(
            contains(card, (caret[0], caret[1])),
            "caret {caret:?} outside {card:?}"
        );
        assert!(caret[0] + caret[2] <= card[0] + card[2]);
    });
    assert_eq!(
        actions(&hits),
        [
            UiAction::CloseDialog,
            UiAction::Swallow,
            UiAction::CloseDialog,
            UiAction::SubmitRename
        ]
    );
}

#[test]
fn rename_caret_counts_chars_not_bytes() {
    let at = |caret: usize| {
        let field = RenameField {
            text: "分頁".into(),
            caret,
            ..Default::default()
        };
        let model = ChromeModel {
            dialog: Dialog::Rename(field),
            ..Default::default()
        };
        let mut x = 0.0;
        run(true, |c| x = dialog(c, WINDOW, &model).expect("caret")[0]);
        x
    };
    let (x0, x1, x2, x9) = (at(0), at(1), at(2), at(9));
    assert!(x0 < x1 && x1 < x2, "{x0} {x1} {x2}");
    assert_eq!(x2, x9, "caret past the end clamps to the text length");
}

#[test]
fn rename_error_is_drawn_in_danger_colour() {
    let field = RenameField {
        text: "x".into(),
        error: "taken".into(),
        ..Default::default()
    };
    let model = ChromeModel {
        dialog: Dialog::Rename(field),
        ..Default::default()
    };
    let (scene, _) = run(false, |c| {
        dialog(c, WINDOW, &model);
    });
    let danger: Color = theme::to_color(theme::theme().colors.danger);
    let found = scene
        .commands()
        .iter()
        .any(|cmd| matches!(cmd, DrawCommand::Text(t) if t.color == danger));
    assert!(found, "error text in danger colour");
}

#[test]
fn dialog_none_draws_nothing() {
    let model = ChromeModel::default();
    let (scene, hits) = run(false, |c| assert!(dialog(c, WINDOW, &model).is_none()));
    assert!(scene.commands().is_empty());
    assert!(hits.is_empty());
}

#[test]
fn dialog_labels_follow_the_language() {
    let quit = dialog_parts(true, &Dialog::Quit);
    assert_eq!(
        quit[0],
        DialogPart::Line("結束全部工作階段？".into(), Tone::Title)
    );
    assert_eq!(
        quit[1],
        DialogPart::Line("這會停止常駐程式和所有窗格。".into(), Tone::Body)
    );
    let about = dialog_parts(true, &Dialog::About);
    assert_eq!(
        about[0],
        DialogPart::Line("關於 CrewDesk".into(), Tone::Title)
    );
    let rename = dialog_parts(false, &Dialog::Rename(RenameField::default()));
    assert_eq!(
        rename[0],
        DialogPart::Line("Rename tab".into(), Tone::Title)
    );
}

#[test]
fn overflowing_tabs_shrink_and_keep_the_active_tab() {
    let mut tabs: Vec<TabModel> = (0..40)
        .map(|i| tab(i, &format!("a long tab title number {i}"), false))
        .collect();
    tabs[39].active = true;
    let model = ChromeModel {
        tabs,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| titlebar(c, [10.0, 10.0, 900.0, 46.0], &model));
    assert!(
        hits.iter().any(|h| h.action == UiAction::SwitchTab(39)),
        "active tab hidden"
    );
    let few: Vec<TabModel> = (0..3).map(|i| tab(i, &"x".repeat(80), i == 0)).collect();
    let model = ChromeModel {
        tabs: few,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| titlebar(c, [10.0, 10.0, 900.0, 46.0], &model));
    let switches = hits
        .iter()
        .filter(|h| matches!(h.action, UiAction::SwitchTab(_)))
        .count();
    assert_eq!(
        switches, 3,
        "three long tabs shrink instead of being dropped"
    );
}

fn center(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn rect_of(hits: &[Hit], action: &UiAction) -> [f32; 4] {
    hits.iter()
        .find(|h| &h.action == action)
        .unwrap_or_else(|| panic!("no hit for {action:?}"))
        .rect
}

fn one_tab_model(attention: usize) -> ChromeModel {
    ChromeModel {
        tabs: vec![tab(1, "alpha", true)],
        attention,
        ..Default::default()
    }
}

#[test]
fn attention_chip_appears_only_when_an_agent_waits() {
    let idle = one_tab_model(0);
    let (idle_scene, idle_hits) = run(false, |c| titlebar(c, TITLEBAR, &idle));
    assert!(!actions(&idle_hits).contains(&UiAction::NextAttention));

    let waiting = one_tab_model(2);
    let (scene, hits) = run(false, |c| titlebar(c, TITLEBAR, &waiting));
    assert!(scene.validate().is_ok());
    assert_eq!(
        scene.commands().len(),
        idle_scene.commands().len() + 2,
        "chip adds one panel and one label"
    );
    let chip = rect_of(&hits, &UiAction::NextAttention);
    let tab_rect = rect_of(&hits, &UiAction::SwitchTab(1));
    let new_tab = rect_of(&hits, &UiAction::NewTab);
    assert!(tab_rect[0] + tab_rect[2] <= chip[0], "chip after the tabs");
    assert!(chip[0] + chip[2] <= new_tab[0], "chip before the actions");
    assert!(
        contains(TITLEBAR, (chip[0], chip[1])),
        "chip inside the bar"
    );
}

#[test]
fn attention_text_follows_the_language() {
    assert_eq!(attention_text(false, 2), "● Needs you 2");
    assert_eq!(attention_text(true, 2), "● 需要你 2");
    let (_, hits) = run(true, |c| titlebar(c, TITLEBAR, &one_tab_model(1)));
    assert!(actions(&hits).contains(&UiAction::NextAttention));
}

#[test]
fn tooltip_text_names_each_control_with_its_shortcut() {
    let cases = [
        (
            UiAction::NewPane,
            "New pane  Alt+Shift+D",
            "新窗格  Alt+Shift+D",
        ),
        (
            UiAction::NewTab,
            "New tab  Ctrl+Shift+T",
            "新分頁  Ctrl+Shift+T",
        ),
        (
            UiAction::ToggleSidebar,
            "Toggle sidebar  Ctrl+Shift+B",
            "切換側邊欄  Ctrl+Shift+B",
        ),
        (
            UiAction::ToggleLanguage,
            "Switch language  Ctrl+Shift+L",
            "切換語言  Ctrl+Shift+L",
        ),
        (
            UiAction::NextAttention,
            "Next agent  Ctrl+Shift+A",
            "下一位代理  Ctrl+Shift+A",
        ),
        (UiAction::ToggleAutofocus, "AutoFocus", "自動焦點"),
        (UiAction::OpenAbout, "About", "關於"),
    ];
    for (action, en, zh) in cases {
        assert_eq!(tooltip_text(false, &action).as_deref(), Some(en));
        assert_eq!(tooltip_text(true, &action).as_deref(), Some(zh));
    }
    assert_eq!(tooltip_text(false, &UiAction::SwitchTab(1)), None);
    assert_eq!(tooltip_text(false, &UiAction::Swallow), None);
}

#[test]
fn tooltip_appears_only_on_hover_and_registers_no_hit() {
    let model = one_tab_model(0);
    let (plain, plain_hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    assert!(matches!(
        plain.commands().last(),
        Some(DrawCommand::PopClip)
    ));
    let button = rect_of(&plain_hits, &UiAction::NewPane);
    let pointer = Pointer {
        pos: Some(center(button)),
        pressed: false,
    };
    let (hovered, hover_hits) = run_at(false, pointer, |c| titlebar(c, TITLEBAR, &model));
    assert_eq!(hover_hits, plain_hits, "the tooltip adds no hit");
    assert!(
        matches!(hovered.commands().last(), Some(DrawCommand::Text(_))),
        "tooltip label is drawn last"
    );
    assert_eq!(
        hovered.commands().len(),
        plain.commands().len() + 2,
        "tooltip card and label"
    );
    assert!(hovered.validate().is_ok());
}

#[test]
fn tooltip_is_hidden_over_tabs_and_while_a_dialog_is_open() {
    let model = one_tab_model(0);
    let (_, hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    let tab_rect = rect_of(&hits, &UiAction::SwitchTab(1));
    let on_tab = Pointer {
        pos: Some(center(tab_rect)),
        pressed: false,
    };
    let (scene, _) = run_at(false, on_tab, |c| titlebar(c, TITLEBAR, &model));
    assert!(matches!(
        scene.commands().last(),
        Some(DrawCommand::PopClip)
    ));

    let open = ChromeModel {
        dialog: Dialog::About,
        ..one_tab_model(0)
    };
    let button = rect_of(&hits, &UiAction::NewPane);
    let on_button = Pointer {
        pos: Some(center(button)),
        pressed: false,
    };
    let (scene, _) = run_at(false, on_button, |c| titlebar(c, TITLEBAR, &open));
    assert!(matches!(
        scene.commands().last(),
        Some(DrawCommand::PopClip)
    ));
}

#[test]
fn tabs_still_fit_beside_the_attention_chip_at_800px() {
    let tabs: Vec<TabModel> = (0..40)
        .map(|i| tab(i, &format!("a long tab title number {i}"), i == 39))
        .collect();
    let model = ChromeModel {
        tabs,
        attention: 3,
        ..Default::default()
    };
    let bar = layout(800.0, 600.0, false).titlebar;
    let (scene, hits) = run(false, |c| titlebar(c, bar, &model));
    assert!(scene.validate().is_ok());
    let chip = rect_of(&hits, &UiAction::NextAttention);
    let toggle = rect_of(&hits, &UiAction::ToggleSidebar);
    assert!(
        toggle[0] + toggle[2] <= chip[0],
        "chip clears the sidebar toggle"
    );
    assert!(chip[0] + chip[2] <= rect_of(&hits, &UiAction::NewTab)[0]);
    let switches: Vec<&Hit> = hits
        .iter()
        .filter(|h| matches!(h.action, UiAction::SwitchTab(_)))
        .collect();
    assert!(
        !switches.is_empty() && switches.len() < 40,
        "{} kept",
        switches.len()
    );
    assert!(
        switches.iter().all(|h| h.rect[0] + h.rect[2] <= chip[0]),
        "tabs stop before the chip"
    );
    assert!(hits.iter().any(|h| h.action == UiAction::SwitchTab(39)));
}

#[test]
fn hint_text_is_bilingual_and_the_status_bar_has_no_hits() {
    assert!(hint_text(false).starts_with("Ctrl+Shift+A next agent"));
    assert!(hint_text(false).contains("Alt+Shift+D split"));
    assert!(hint_text(false).ends_with("Ctrl+= zoom"));
    assert!(hint_text(true).starts_with("Ctrl+Shift+A 下一位代理"));
    assert!(hint_text(true).ends_with("Ctrl+= 放大"));
    let model = ChromeModel {
        connection: "connected",
        autofocus: "off".into(),
        font_size: FONT_DEFAULT,
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| statusbar(c, [10.0, 760.0, 1180.0, 30.0], &model));
    assert!(hits.is_empty());
    assert!(scene.validate().is_ok());
}

#[test]
fn status_bar_elides_hint_and_keeps_the_notice_when_narrow() {
    let model = ChromeModel {
        connection: "connected",
        autofocus: "off".into(),
        font_size: FONT_DEFAULT,
        notice: "warning text".into(),
        ..Default::default()
    };
    for width in [60.0, 200.0, 420.0] {
        let (scene, hits) = run(false, |c| statusbar(c, [10.0, 760.0, width, 30.0], &model));
        assert!(hits.is_empty());
        assert!(scene.validate().is_ok(), "width {width}");
    }
}

#[test]
fn font_chip_appears_only_when_the_font_differs_from_default() {
    let status = |size: f32| {
        let model = ChromeModel {
            connection: "connected",
            autofocus: "off".into(),
            font_size: size,
            ..Default::default()
        };
        run(false, |c| statusbar(c, [10.0, 760.0, 1180.0, 30.0], &model))
            .0
            .commands()
            .len()
    };
    let default = status(FONT_DEFAULT);
    assert_eq!(status(14.0), default, "14 is the default");
    assert_eq!(
        status(16.0),
        default + 3,
        "chip is a card, a dot and a label"
    );
    assert_eq!(status(12.0), default + 3);
}

#[test]
fn about_dialog_fits_the_smallest_window_and_keeps_its_button() {
    for zh in [false, true] {
        let parts = fit_parts(about_parts(zh), 440.0 - 2.0 * DIALOG_MARGIN);
        assert!(card_height(&parts) <= 440.0 - 2.0 * DIALOG_MARGIN);
        assert!(matches!(parts.last(), Some(DialogPart::Buttons(_))));
    }
    let full = about_parts(false);
    assert_eq!(
        fit_parts(full.clone(), 10_000.0).len(),
        full.len(),
        "room for all"
    );
}

#[test]
fn settings_dialog_routes_existing_typed_actions_and_fits_smallest_window() {
    for zh in [false, true] {
        let model = ChromeModel {
            dialog: Dialog::Settings,
            ..Default::default()
        };
        let window = [0.0, 0.0, 720.0, 440.0];
        let (scene, hits) = run(zh, |c| {
            assert!(dialog(c, window, &model).is_none());
        });
        let card = rect_of(&hits, &UiAction::Swallow);
        assert!(fits(card, window));
        for action in [
            UiAction::ToggleLanguage,
            UiAction::FontZoom(-1),
            UiAction::FontZoom(0),
            UiAction::FontZoom(1),
            UiAction::ToggleSnap,
        ] {
            let button = rect_of(&hits, &action);
            assert!(fits(button, card));
            assert_eq!(
                super::super::canvas::hit_at(&hits, center(button))
                    .unwrap()
                    .action,
                action
            );
        }
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn machines_dialog_gives_existing_cli_workflow_without_executing_it() {
    for zh in [false, true] {
        let parts = dialog_parts(zh, &Dialog::Machines);
        for command in [
            "crewdesk-cli machine add HOST",
            "crewdesk-cli machine list",
            "crewdesk-cli federation",
        ] {
            assert!(
                parts
                    .iter()
                    .any(|part| matches!(part, DialogPart::Line(line, _) if line == command))
            );
        }
        let model = ChromeModel {
            dialog: Dialog::Machines,
            ..Default::default()
        };
        let window = [0.0, 0.0, 720.0, 440.0];
        let (scene, hits) = run(zh, |c| {
            dialog(c, window, &model);
        });
        assert!(fits(rect_of(&hits, &UiAction::Swallow), window));
        assert_eq!(
            actions(&hits),
            [
                UiAction::CloseDialog,
                UiAction::Swallow,
                UiAction::CloseDialog
            ]
        );
        assert!(scene.validate().is_ok());
    }
}
