//! Tests for `chrome.rs`.
use super::super::canvas::{Hit, Pointer, contains};
use super::super::paint::{Fonts, Painter};
use super::super::theme;
use super::*;
use acme_core::{Color, DrawCommand, Scene};

const WINDOW: [f32; 4] = [0.0, 0.0, 800.0, 600.0];
const TITLEBAR: [f32; 4] = [10.0, 10.0, 1180.0, 46.0];
const SIDEBAR: [f32; 4] = [10.0, 64.0, 280.0, 680.0];

/// Draws with a fresh canvas and returns the scene and the registered hits.
fn run(zh: bool, draw: impl FnOnce(&mut Canvas<'_>)) -> (Scene, Vec<Hit>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(zh));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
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
    }
}

fn recent(id: &str, pending: bool) -> RecentModel {
    RecentModel {
        id: id.into(),
        title: format!("title {id}"),
        detail: "agent · project".into(),
        pending,
    }
}

fn agent(pane_id: u64, tab_id: u64, state: PaneState) -> AgentModel {
    AgentModel {
        pane_id,
        tab_id,
        title: format!("agent {pane_id}"),
        state,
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
    assert_eq!(zh[2].kind, ButtonKind::Metal, "off is not an accent toggle");
    assert_eq!(titlebar_actions(false, "tabs")[2].kind, ButtonKind::Accent);
}

#[test]
fn sidebar_registers_layout_refresh_and_agents() {
    let model = ChromeModel {
        agents: vec![
            agent(10, 1, PaneState::Blocked),
            agent(11, 2, PaneState::Done),
        ],
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| sidebar(c, SIDEBAR, &model));
    let got = actions(&hits);
    for mode in ["even-horizontal", "even-vertical", "tiled"] {
        assert!(
            got.contains(&UiAction::Layout(mode)),
            "missing layout {mode}"
        );
    }
    assert!(got.contains(&UiAction::RefreshSessions));
    assert!(got.contains(&UiAction::FocusAgent {
        tab_id: 1,
        pane_id: 10
    }));
    assert!(got.contains(&UiAction::FocusAgent {
        tab_id: 2,
        pane_id: 11
    }));
    assert!(scene.validate().is_ok());
}

#[test]
fn sidebar_skips_pending_and_scrolled_out_recent_rows() {
    let recents: Vec<RecentModel> = (0..12).map(|i| recent(&format!("r{i}"), i == 1)).collect();
    let model = ChromeModel {
        recent: recents,
        ..Default::default()
    };
    let (_, hits) = run(false, |c| sidebar(c, SIDEBAR, &model));
    let got = actions(&hits);
    assert!(got.contains(&UiAction::Resume("r0".into())));
    assert!(
        !got.contains(&UiAction::Resume("r1".into())),
        "pending row is not clickable"
    );
    assert!(
        !got.contains(&UiAction::Resume("r11".into())),
        "row below the clip"
    );

    let scrolled = ChromeModel {
        recent_scroll: 10_000.0,
        ..model
    };
    let (_, hits) = run(false, |c| sidebar(c, SIDEBAR, &scrolled));
    let resumes = actions(&hits)
        .iter()
        .filter(|a| matches!(a, UiAction::Resume(_)))
        .count();
    assert_eq!(resumes, 0, "every row scrolled out of the clip");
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
