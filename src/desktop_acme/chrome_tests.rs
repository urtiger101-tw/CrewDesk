//! Tests for `chrome.rs`.
use super::super::canvas::{Hit, Pointer, contains};
use super::super::model::{AgentModel, HostBadge, MenuKind, MenuState, NewTabMenu, SidebarMode};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use crate::desktop_protocol::PaneState;
use acme_core::{Color, DrawCommand, Scene};
use acme_theme::{ThemeColor, ThemeMode};

use super::super::caption::CLOSE_HOVER;

#[path = "caption_tests.rs"]
mod caption_tests;
#[path = "chrome_statusbar_tests.rs"]
mod chrome_statusbar_tests;
#[path = "dialogs_tests.rs"]
mod dialogs_tests;
#[path = "menu_tests.rs"]
mod menu_tests;

const WINDOW: [f32; 4] = [0.0, 0.0, 800.0, 600.0];
/// The flush 32-px titlebar of a 1180-wide window.
const TITLEBAR: [f32; 4] = [0.0, 0.0, 1180.0, 32.0];

/// Draws with a fresh canvas and returns the scene and the registered hits.
fn run(zh: bool, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    run_at(zh, Pointer::default(), draw)
}

/// Like [`run`], with the pointer at `pointer`.
fn run_at(zh: bool, pointer: Pointer, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    run_with(Fonts::platform(zh), zh, pointer, draw)
}

/// Like [`run_at`], with explicit font families (used to force the caption fallback).
fn run_with(
    fonts: Fonts,
    zh: bool,
    pointer: Pointer,
    draw: impl FnOnce(&mut Canvas<'_>),
) -> (Scene, Vec<Hit>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(fonts);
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
    let l = layout(1200.0, 800.0, SidebarMode::Hidden);
    assert_eq!(
        l.titlebar,
        [0.0, 0.0, 1200.0, 32.0],
        "flush with the window top"
    );
    assert_eq!(l.sidebar, None);
    assert_eq!(l.statusbar, [10.0, 760.0, 1180.0, 30.0]);
    assert_eq!(l.panes, [10.0, 40.0, 1180.0, 712.0], "body gains the 24px");

    let open = layout(1200.0, 800.0, SidebarMode::Expanded);
    assert_eq!(open.sidebar, Some([10.0, 40.0, 280.0, 712.0]));
    assert_eq!(open.rail, None);
    assert_eq!(open.panes[0], 298.0, "sidebar plus spacing");
    assert_eq!(open.panes[2], 892.0);

    let rail = layout(1200.0, 800.0, SidebarMode::Rail);
    assert_eq!(rail.sidebar, None);
    assert_eq!(rail.rail, Some([10.0, 40.0, 52.0, 712.0]));
    assert_eq!(rail.panes[0], 70.0, "rail plus spacing");
    assert_eq!(rail.panes[2], 1120.0, "panes take the remaining width");
    assert_eq!(rail.panes[1..2], open.panes[1..2]);
    assert_eq!(rail.panes[3], open.panes[3]);
    assert_eq!(l.panes[2], 1180.0);

    for (w, h, sidebar) in [
        (200.0, 120.0, SidebarMode::Hidden),
        (200.0, 120.0, SidebarMode::Expanded),
        (200.0, 120.0, SidebarMode::Rail),
        (30.0, 120.0, SidebarMode::Rail),
        (0.0, 0.0, SidebarMode::Expanded),
        (0.0, 0.0, SidebarMode::Rail),
        (-5.0, -5.0, SidebarMode::Expanded),
        (-5.0, -5.0, SidebarMode::Rail),
    ] {
        let l = layout(w, h, sidebar);
        for r in [l.titlebar, l.panes, l.statusbar]
            .into_iter()
            .chain(l.sidebar)
            .chain(l.rail)
        {
            assert!(
                r[2] >= 0.0 && r[3] >= 0.0,
                "negative size {r:?} for {w}x{h}"
            );
        }
    }
    let tiny = layout(200.0, 120.0, SidebarMode::Hidden);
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
        UiAction::TitleDrag,
        UiAction::ToggleSidebar,
        UiAction::NewTab,
        UiAction::NewPane,
        UiAction::ToggleNewTabMenu,
        UiAction::ToggleOverflowMenu,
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
fn new_pane_button_fits_the_minimum_window_in_both_languages() {
    for zh in [false, true] {
        let model = ChromeModel {
            zh,
            custom_caption: true,
            attention: 99,
            tabs: (0..20)
                .map(|id| tab(id, "Long task title", id == 19))
                .collect(),
            ..Default::default()
        };
        let (_, hits) = run(zh, |c| titlebar(c, [0.0, 0.0, 720.0, 32.0], &model));
        let pane = rect_of(&hits, &UiAction::NewPane);
        for action in [
            UiAction::SwitchTab(19),
            UiAction::NewTab,
            UiAction::ToggleNewTabMenu,
            UiAction::ToggleOverflowMenu,
        ] {
            let other = rect_of(&hits, &action);
            assert!(other[0] + other[2] <= pane[0] || pane[0] + pane[2] <= other[0]);
        }
        assert!(pane[0] >= 0.0 && pane[0] + pane[2] <= 720.0 - 3.0 * CAPTION_W);
    }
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
    let (scene, hits) = run(false, |c| titlebar(c, [0.0, 0.0, 900.0, 32.0], &model));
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
fn titlebar_registers_drag_first_and_blank_space_resolves_to_it() {
    let model = one_tab_model(0);
    let (_, hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    assert_eq!(
        hits[0].action,
        UiAction::TitleDrag,
        "drag is the lowest hit"
    );
    assert_eq!(hits[0].rect, TITLEBAR);
    let blank = hit_at(&hits, (300.0, 16.0)).expect("blank bar pixel");
    assert_eq!(blank.action, UiAction::TitleDrag);
    let on_tab = rect_of(&hits, &UiAction::SwitchTab(1));
    assert_eq!(
        hit_at(&hits, center(on_tab)).unwrap().action,
        UiAction::SwitchTab(1),
        "controls win over the drag area"
    );
}

#[test]
fn tab_close_button_needs_daemon_support_and_active_or_hover() {
    let mut model = ChromeModel {
        tabs: vec![tab(1, "alpha", true), tab(2, "beta", false)],
        ..Default::default()
    };
    let (_, hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    assert!(
        !actions(&hits)
            .iter()
            .any(|a| matches!(a, UiAction::CloseTab(_))),
        "can_close_tab off hides the ×"
    );

    model.can_close_tab = true;
    let (_, hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    let close = rect_of(&hits, &UiAction::CloseTab(1));
    assert!(!actions(&hits).contains(&UiAction::CloseTab(2)));
    assert_eq!(
        hit_at(&hits, center(close)).unwrap().action,
        UiAction::CloseTab(1),
        "× beats the tab's SwitchTab"
    );

    let beta = rect_of(&hits, &UiAction::SwitchTab(2));
    let hover = Pointer {
        pos: Some(center(beta)),
        pressed: false,
    };
    let (_, hovered) = run_at(false, hover, |c| titlebar(c, TITLEBAR, &model));
    assert!(actions(&hovered).contains(&UiAction::CloseTab(2)));
}

#[test]
fn new_tab_controls_follow_the_last_visible_tab_even_when_tabs_overflow() {
    let tabs: Vec<TabModel> = (0..40)
        .map(|i| tab(i, &format!("a long tab title number {i}"), i == 39))
        .collect();
    let model = ChromeModel {
        tabs,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| titlebar(c, [0.0, 0.0, 900.0, 32.0], &model));
    let plus = rect_of(&hits, &UiAction::NewTab);
    let drop = rect_of(&hits, &UiAction::ToggleNewTabMenu);
    assert_eq!(plus[0] + plus[2], drop[0], "▾ sits right of +");
    let last_tab_end = hits
        .iter()
        .filter(|h| matches!(h.action, UiAction::SwitchTab(_)))
        .map(|h| h.rect[0] + h.rect[2])
        .fold(0.0_f32, f32::max);
    assert!(last_tab_end <= plus[0], "+ follows the last visible tab");
    assert!(drop[0] + drop[2] <= rect_of(&hits, &UiAction::ToggleOverflowMenu)[0]);
    assert!(hits.iter().any(|h| h.action == UiAction::SwitchTab(39)));
}

#[test]
fn remote_tab_draws_a_host_strip_and_local_tab_does_not() {
    let strip = theme::to_color(theme::theme().colors.info);
    let remote = ChromeModel {
        tabs: vec![TabModel {
            host: Some(HostBadge {
                name: "devbox".into(),
                hue: 0,
            }),
            ..tab(1, "alpha", true)
        }],
        ..Default::default()
    };
    let local = one_tab_model(0);
    let count = |model: &ChromeModel| {
        run(false, |c| titlebar(c, TITLEBAR, model))
            .0
            .commands()
            .iter()
            .filter(|cmd| matches!(cmd, DrawCommand::Quad(q) if q.color == strip))
            .count()
    };
    assert_eq!(count(&remote), count(&local) + 1);
}

#[test]
fn host_hue_is_stable_and_within_the_six_accents() {
    assert_eq!(host_hue("devbox"), host_hue("devbox"));
    for name in ["a", "devbox", "gpu-01", "laptop"] {
        assert!(host_hue(name) < 6);
    }
    assert_eq!(
        host_hue(""),
        (0x811c_9dc5_u32 % 6) as u8,
        "fnv1a offset basis"
    );
}

#[test]
fn tooltip_text_covers_caption_tab_and_menu_controls() {
    let mut model = one_tab_model(0);
    let cases = [
        (UiAction::WindowMinimize, "Minimize", "最小化"),
        (UiAction::WindowClose, "Close  Alt+F4", "關閉  Alt+F4"),
        (UiAction::CloseTab(1), "Close tab", "關閉分頁"),
        (
            UiAction::ToggleNewTabMenu,
            "New tab menu  Ctrl+Shift+Space",
            "新分頁選單  Ctrl+Shift+Space",
        ),
        (
            UiAction::ToggleOverflowMenu,
            "More  Ctrl+Shift+P",
            "更多  Ctrl+Shift+P",
        ),
    ];
    for (action, en, zh) in cases {
        assert_eq!(tooltip_text(false, &action, &model).as_deref(), Some(en));
        assert_eq!(tooltip_text(true, &action, &model).as_deref(), Some(zh));
    }
    assert_eq!(
        tooltip_text(false, &UiAction::SwitchTab(1), &model).as_deref(),
        Some("alpha")
    );
    model.tabs[0].host = Some(HostBadge {
        name: "devbox".into(),
        hue: 0,
    });
    assert_eq!(
        tooltip_text(false, &UiAction::SwitchTab(1), &model).as_deref(),
        Some("devbox › alpha")
    );
    assert_eq!(tooltip_text(false, &UiAction::SwitchTab(9), &model), None);
    model.maximized = true;
    assert_eq!(
        tooltip_text(false, &UiAction::WindowToggleMaximize, &model).as_deref(),
        Some("Restore Down")
    );
    model.maximized = false;
    assert_eq!(
        tooltip_text(true, &UiAction::WindowToggleMaximize, &model).as_deref(),
        Some("最大化")
    );
}

/// WCAG relative luminance of an sRGB colour in 0..1.
fn luminance(c: ThemeColor) -> f32 {
    let lin = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.red) + 0.7152 * lin(c.green) + 0.0722 * lin(c.blue)
}

fn contrast(a: ThemeColor, b: ThemeColor) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[test]
fn titlebar_text_meets_contrast_in_both_themes() {
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let colors = theme::theme_for(mode).colors;
        assert!(
            contrast(colors.foreground, colors.muted) >= 4.5,
            "bar text {mode:?}"
        );
        assert!(
            contrast(colors.foreground, colors.background) >= 4.5,
            "active tab text {mode:?}"
        );
    }
    let white = ThemeColor {
        red: 1.0,
        green: 1.0,
        blue: 1.0,
        alpha: 1.0,
    };
    let red = ThemeColor {
        red: f32::from(CLOSE_HOVER.0) / 255.0,
        green: f32::from(CLOSE_HOVER.1) / 255.0,
        blue: f32::from(CLOSE_HOVER.2) / 255.0,
        alpha: 1.0,
    };
    assert!(contrast(white, red) >= 4.5, "white × on close red");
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
        let (scene, hits) = run(false, |c| titlebar(c, [0.0, 0.0, width, 32.0], &model));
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
                .filter(|h| matches!(h.action, UiAction::NewTab | UiAction::ToggleNewTabMenu))
                .all(|h| tab.rect[0] + tab.rect[2] <= h.rect[0])
        );
        assert!(scene.validate().is_ok());
    }
}

#[test]
fn an_empty_tab_offers_a_new_one_only_while_connected() {
    for zh in [false, true] {
        for (connection, lost, expected) in [
            ("connected", false, vec![UiAction::NewTab]),
            ("connecting", false, vec![]),
            ("connecting", true, vec![]),
            ("disconnected", false, vec![]),
        ] {
            let model = ChromeModel {
                connection,
                connection_lost: lost,
                ..Default::default()
            };
            let (scene, hits) = run(zh, |c| empty_panes(c, WINDOW, &model));
            assert_eq!(actions(&hits), expected, "{connection} lost={lost}");
            assert!(!scene.commands().is_empty());
        }
    }
}

#[test]
fn connection_words_are_translated_and_a_lost_one_says_so() {
    for (connection, zh_word) in [
        ("connected", "已連線"),
        ("connecting", "連線中"),
        ("disconnected", "已中斷"),
        ("unavailable", "無法使用"),
    ] {
        assert_eq!(connection_label(false, connection, false), connection);
        assert_eq!(connection_label(true, connection, false), zh_word);
    }
    assert_eq!(
        connection_label(false, "connecting", true),
        "connection lost"
    );
    assert_eq!(connection_label(true, "connecting", true), "連線中斷");
    assert_eq!(autofocus_word(true, "off"), "關");
    assert_eq!(autofocus_word(true, "on"), "開");
    assert_eq!(autofocus_word(false, "off"), "off");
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
fn overflowing_tabs_shrink_and_keep_the_active_tab() {
    let mut tabs: Vec<TabModel> = (0..40)
        .map(|i| tab(i, &format!("a long tab title number {i}"), false))
        .collect();
    tabs[39].active = true;
    let model = ChromeModel {
        tabs,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| titlebar(c, [0.0, 0.0, 900.0, 32.0], &model));
    assert!(
        hits.iter().any(|h| h.action == UiAction::SwitchTab(39)),
        "active tab hidden"
    );
    let few: Vec<TabModel> = (0..3).map(|i| tab(i, &"x".repeat(80), i == 0)).collect();
    let model = ChromeModel {
        tabs: few,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| titlebar(c, [0.0, 0.0, 900.0, 32.0], &model));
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
    assert!(
        tab_rect[0] + tab_rect[2] <= new_tab[0],
        "+ follows the tabs"
    );
    assert!(
        new_tab[0] + new_tab[2] <= chip[0],
        "chip after the + ▾ group"
    );
    assert!(chip[0] + chip[2] <= rect_of(&hits, &UiAction::ToggleOverflowMenu)[0]);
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
            "Collapse sidebar  Ctrl+Shift+B",
            "收合側邊欄  Ctrl+Shift+B",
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
    let model = ChromeModel::default();
    for (action, en, zh) in cases {
        assert_eq!(tooltip_text(false, &action, &model).as_deref(), Some(en));
        assert_eq!(tooltip_text(true, &action, &model).as_deref(), Some(zh));
    }
    assert_eq!(tooltip_text(false, &UiAction::SwitchTab(1), &model), None);
    assert_eq!(tooltip_text(false, &UiAction::Swallow, &model), None);
    for mode in [SidebarMode::Rail, SidebarMode::Hidden] {
        let model = ChromeModel {
            sidebar_mode: mode,
            ..Default::default()
        };
        assert_eq!(
            tooltip_text(false, &UiAction::ToggleSidebar, &model).as_deref(),
            Some("Expand sidebar  Ctrl+Shift+B")
        );
        assert_eq!(
            tooltip_text(true, &UiAction::ToggleSidebar, &model).as_deref(),
            Some("展開側邊欄  Ctrl+Shift+B")
        );
    }
}

#[test]
fn tooltip_appears_only_on_hover_and_registers_no_hit() {
    let model = one_tab_model(0);
    let (plain, plain_hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    assert!(matches!(
        plain.commands().last(),
        Some(DrawCommand::PopClip)
    ));
    let button = rect_of(&plain_hits, &UiAction::ToggleOverflowMenu);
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
fn tab_tooltip_names_the_tab_and_tooltips_hide_while_a_dialog_is_open() {
    let model = one_tab_model(0);
    let (_, hits) = run(false, |c| titlebar(c, TITLEBAR, &model));
    let tab_rect = rect_of(&hits, &UiAction::SwitchTab(1));
    let on_tab = Pointer {
        pos: Some(center(tab_rect)),
        pressed: false,
    };
    // B3: a tab's tooltip is its title (with `host ›` for remote tabs), drawn after the clip.
    let (scene, tab_hits) = run_at(false, on_tab, |c| titlebar(c, TITLEBAR, &model));
    assert_eq!(tab_hits, hits, "the tab tooltip adds no hit");
    assert!(matches!(
        scene.commands().last(),
        Some(DrawCommand::Text(_))
    ));

    let open = ChromeModel {
        dialog: Dialog::About,
        ..one_tab_model(0)
    };
    let button = rect_of(&hits, &UiAction::ToggleOverflowMenu);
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
    let bar = layout(800.0, 600.0, SidebarMode::Hidden).titlebar;
    let (scene, hits) = run(false, |c| titlebar(c, bar, &model));
    assert!(scene.validate().is_ok());
    let chip = rect_of(&hits, &UiAction::NextAttention);
    let toggle = rect_of(&hits, &UiAction::ToggleSidebar);
    assert!(
        toggle[0] + toggle[2] <= chip[0],
        "chip clears the sidebar toggle"
    );
    let new_tab = rect_of(&hits, &UiAction::NewTab);
    assert!(
        new_tab[0] + new_tab[2] <= chip[0],
        "+ ▾ stay left of the chip"
    );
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
