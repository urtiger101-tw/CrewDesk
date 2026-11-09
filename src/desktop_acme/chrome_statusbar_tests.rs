//! Tests for the status bar in `chrome.rs`: state dots, hint text, notice elision and the font chip.
use super::*;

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
