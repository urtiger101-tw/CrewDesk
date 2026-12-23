//! Tests for the status bar in `chrome.rs`: state dots, hint text, notice elision and the font chip.
use super::*;

/// The status bar's hits: the AutoFocus switch, and the notice while there is one.
fn status_actions(notice: &str) -> Vec<UiAction> {
    let mut actions = vec![UiAction::ToggleAutofocus];
    if !notice.is_empty() {
        actions.push(UiAction::ShowNotice);
    }
    actions
}

#[test]
fn version_is_rendered_without_colliding_at_minimum_window_width() {
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    let spec = TextSpec::ui(TINY_SIZE + 1.0);
    for zh in [false, true] {
        let (reference, _) = run(zh, |c| {
            c.label(
                [0.0, 760.0, 200.0, 30.0],
                version,
                spec,
                c.theme.colors.muted_foreground,
            );
        });
        let expected = reference
            .commands()
            .iter()
            .find_map(|cmd| match cmd {
                DrawCommand::Text(text) => Some(&text.glyphs),
                _ => None,
            })
            .unwrap();
        for notice in ["", "No image or files could be read"] {
            let model = ChromeModel {
                connection: "connected",
                autofocus: "off".into(),
                font_size: 16.0,
                notice: notice.into(),
                agents: vec![
                    AgentModel {
                        state: PaneState::Working,
                        ..Default::default()
                    };
                    100
                ],
                ..Default::default()
            };
            let area = layout(720.0, 800.0, SidebarMode::Hidden).statusbar;
            let (scene, hits) = run(zh, |c| statusbar(c, area, &model));
            let texts: Vec<_> = scene
                .commands()
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCommand::Text(text) => Some(text),
                    _ => None,
                })
                .collect();
            let actual = texts.last().unwrap();
            assert_eq!(
                actual.glyphs.len(),
                expected.len(),
                "version glyphs, zh={zh}"
            );
            for (actual, expected) in actual.glyphs.iter().zip(expected) {
                assert_eq!(
                    (actual.x, actual.y, actual.width, actual.height),
                    (expected.x, expected.y, expected.width, expected.height)
                );
            }
            assert_eq!(
                actual.color,
                theme::to_color(theme::theme().colors.muted_foreground)
            );
            let version_x = actual.origin.x.get();
            assert!(version_x >= area[0] && version_x < area[0] + area[2]);
            for text in &texts[..texts.len() - 1] {
                for glyph in &text.glyphs {
                    assert!(
                        text.origin.x.get() + glyph.x + glyph.width <= version_x,
                        "text overlaps version, zh={zh}, notice={notice}"
                    );
                }
            }
            for hit in &hits {
                assert!(hit.rect[0] + hit.rect[2] <= version_x);
            }
            if !notice.is_empty() {
                assert!(
                    texts
                        .iter()
                        .any(|text| text.color == theme::to_color(theme::theme().colors.warning)),
                    "notice remains visible"
                );
            }
            assert_eq!(actions(&hits), status_actions(notice));
            assert!(scene.validate().is_ok());
        }
    }
}

#[test]
fn autofocus_chip_is_clickable_in_both_languages_and_modes() {
    for zh in [false, true] {
        for mode in ["off", "on"] {
            let model = ChromeModel {
                connection: "connected",
                autofocus: mode.into(),
                ..Default::default()
            };
            let area = [10.0, 760.0, 720.0, 30.0];
            let (_, hits) = run(zh, |c| statusbar(c, area, &model));
            assert_eq!(actions(&hits), vec![UiAction::ToggleAutofocus]);
            let r = hits[0].rect;
            assert!(r[0] >= area[0] && r[0] + r[2] <= area[0] + area[2]);
            assert!(r[1] >= area[1] && r[1] + r[3] <= area[1] + area[3]);
        }
    }
}

#[test]
fn statusbar_draws_visible_state_dots_without_adding_extra_input_hits() {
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
    assert_eq!(actions(&hits), vec![UiAction::ToggleAutofocus]);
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
            assert_eq!(actions(&hits), status_actions(notice));
            assert!(scene.validate().is_ok());
        }
    }
}

#[test]
fn the_connection_chip_speaks_the_interface_language() {
    for (lost, zh_word, en_word) in [
        (false, "已連線", "connected"),
        (true, "連線中斷", "connection lost"),
    ] {
        for (zh, word) in [(false, en_word), (true, zh_word)] {
            let model = ChromeModel {
                connection: "connected",
                connection_lost: lost,
                autofocus: "off".into(),
                font_size: 16.0,
                ..Default::default()
            };
            let area = layout(900.0, 800.0, SidebarMode::Hidden).statusbar;
            let (scene, _) = run(zh, |c| statusbar(c, area, &model));
            let chip = scene
                .commands()
                .iter()
                .find_map(|cmd| match cmd {
                    DrawCommand::Text(text) => Some(text.glyphs.len()),
                    _ => None,
                })
                .unwrap();
            let shown = word.chars().filter(|c| !c.is_whitespace()).count();
            assert!(
                chip == shown || chip == word.chars().count(),
                "{word}: {chip}"
            );
        }
    }
}

#[test]
fn clicking_the_notice_asks_for_it_in_full() {
    for zh in [false, true] {
        let model = ChromeModel {
            connection: "connected",
            autofocus: "off".into(),
            font_size: 16.0,
            notice: "a message far too long for the status bar ".repeat(8),
            ..Default::default()
        };
        let area = layout(720.0, 800.0, SidebarMode::Hidden).statusbar;
        let (_, hits) = run(zh, |c| statusbar(c, area, &model));
        let notice = hits
            .iter()
            .find(|hit| hit.action == UiAction::ShowNotice)
            .expect("the notice is clickable");
        assert!(notice.rect[2] > 0.0);
        assert!(notice.rect[0] >= area[0] && notice.rect[0] + notice.rect[2] <= area[0] + area[2]);
    }
}

#[test]
fn statusbar_hits_are_the_autofocus_switch_and_the_notice() {
    let model = ChromeModel {
        connection: "connected",
        autofocus: "off".into(),
        notice: "warning text".into(),
        ..Default::default()
    };
    let (scene, hits) = run(true, |c| statusbar(c, [10.0, 760.0, 1180.0, 30.0], &model));
    assert_eq!(actions(&hits), status_actions("warning text"));
    assert!(!scene.commands().is_empty());
    assert!(scene.validate().is_ok());
}

#[test]
fn hint_text_is_bilingual_and_does_not_add_hits() {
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
    assert_eq!(actions(&hits), vec![UiAction::ToggleAutofocus]);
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
        for hit in hits {
            assert!(status_actions(&model.notice).contains(&hit.action));
            assert!(hit.rect[0] >= 10.0 && hit.rect[0] + hit.rect[2] <= 10.0 + width);
        }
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
    assert_eq!(status(16.0), default, "16 is the default");
    assert_eq!(
        status(14.0),
        default + 3,
        "chip is a card, a dot and a label"
    );
    assert_eq!(status(12.0), default + 3);
}
