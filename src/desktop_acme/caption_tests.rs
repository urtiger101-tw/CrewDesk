//! Tests for the caption buttons in `caption.rs` and for the dialog-mode titlebar that keeps only
//! its drag and caption hits.
use super::*;
use crate::desktop_acme::caption::{CLOSE_HOVER, CLOSE_PRESSED, CaptionGlyph, caption_char};

fn caption_model(maximized: bool) -> ChromeModel {
    ChromeModel {
        custom_caption: true,
        window_focused: true,
        maximized,
        ..Default::default()
    }
}

fn quad_count(scene: &Scene) -> usize {
    scene
        .commands()
        .iter()
        .filter(|cmd| matches!(cmd, DrawCommand::Quad(_)))
        .count()
}

fn has_quad_color(scene: &Scene, color: Color) -> bool {
    scene
        .commands()
        .iter()
        .any(|cmd| matches!(cmd, DrawCommand::Quad(q) if q.color == color))
}

fn has_text_color(scene: &Scene, color: Color) -> bool {
    scene
        .commands()
        .iter()
        .any(|cmd| matches!(cmd, DrawCommand::Text(t) if t.color == color))
}

#[test]
fn caption_buttons_sit_flush_right_and_only_with_custom_caption() {
    let model = caption_model(false);
    let (scene, hits) = run(false, |c| caption_buttons(c, 1200.0, &model));
    assert!(scene.validate().is_ok());
    assert_eq!(
        actions(&hits),
        [
            UiAction::WindowMinimize,
            UiAction::WindowToggleMaximize,
            UiAction::WindowClose
        ]
    );
    assert_eq!(
        rect_of(&hits, &UiAction::WindowMinimize),
        [1062.0, 0.0, 46.0, 32.0]
    );
    assert_eq!(
        rect_of(&hits, &UiAction::WindowToggleMaximize),
        [1108.0, 0.0, 46.0, 32.0]
    );
    assert_eq!(
        rect_of(&hits, &UiAction::WindowClose),
        [1154.0, 0.0, 46.0, 32.0]
    );

    let plain = ChromeModel {
        custom_caption: false,
        ..caption_model(false)
    };
    let (scene, hits) = run(false, |c| caption_buttons(c, 1200.0, &plain));
    assert!(hits.is_empty(), "native caption: nothing drawn or hit");
    assert!(scene.commands().is_empty());
}

#[test]
fn close_button_uses_windows_red_on_hover_and_pressed() {
    let model = caption_model(false);
    let (_, hits) = run(false, |c| caption_buttons(c, 1200.0, &model));
    let close = rect_of(&hits, &UiAction::WindowClose);
    let hover = Pointer {
        pos: Some(center(close)),
        pressed: false,
    };
    let (scene, _) = run_at(false, hover, |c| caption_buttons(c, 1200.0, &model));
    assert!(has_quad_color(&scene, theme::rgb(CLOSE_HOVER)));
    assert!(
        has_text_color(&scene, theme::rgb((255, 255, 255))),
        "white glyph"
    );

    let pressed = Pointer {
        pos: Some(center(close)),
        pressed: true,
    };
    let (scene, _) = run_at(false, pressed, |c| caption_buttons(c, 1200.0, &model));
    assert!(has_quad_color(&scene, theme::rgb(CLOSE_PRESSED)));
    assert!(!has_quad_color(&scene, theme::rgb(CLOSE_HOVER)));
}

#[test]
fn caption_glyphs_follow_the_maximized_state() {
    let fallback = Fonts {
        icon: None,
        ..Fonts::platform(false)
    };
    let (maximize, _) = run_with(fallback.clone(), false, Pointer::default(), |c| {
        caption_buttons(c, 1200.0, &caption_model(false))
    });
    let (restore, _) = run_with(fallback, false, Pointer::default(), |c| {
        caption_buttons(c, 1200.0, &caption_model(true))
    });
    assert_eq!(
        quad_count(&restore),
        quad_count(&maximize) + 2,
        "restore draws two frames, maximize one"
    );
    assert_eq!(caption_char(CaptionGlyph::Restore), '\u{E923}');
    assert_eq!(caption_char(CaptionGlyph::Maximize), '\u{E922}');
    assert_eq!(caption_char(CaptionGlyph::Minimize), '\u{E921}');
    assert_eq!(caption_char(CaptionGlyph::Close), '\u{E8BB}');
}

#[test]
fn caption_falls_back_to_drawn_shapes_without_an_icon_font() {
    let fonts = Fonts {
        icon: None,
        ..Fonts::platform(false)
    };
    assert!(!Painter::new(fonts.clone()).has_icon_font());
    let (scene, hits) = run_with(fonts, false, Pointer::default(), |c| {
        caption_buttons(c, 800.0, &caption_model(false))
    });
    assert_eq!(hits.len(), 3);
    assert!(scene.validate().is_ok());
    assert!(quad_count(&scene) >= 2, "minimize line and maximize frame");
    assert!(
        scene
            .commands()
            .iter()
            .any(|cmd| matches!(cmd, DrawCommand::Text(_))),
        "close × is drawn as a UI-face character"
    );
}

#[test]
fn dialog_mode_keeps_only_drag_and_caption_hits_and_dims_the_bar() {
    let model = ChromeModel {
        dialog: Dialog::About,
        custom_caption: true,
        window_focused: true,
        can_close_tab: true,
        tabs: vec![tab(1, "alpha", true)],
        ..Default::default()
    };
    let (scene, hits) = run(false, |c| {
        titlebar(c, TITLEBAR, &model);
        caption_buttons(c, 1180.0, &model);
    });
    assert_eq!(
        actions(&hits),
        [
            UiAction::TitleDrag,
            UiAction::WindowMinimize,
            UiAction::WindowToggleMaximize,
            UiAction::WindowClose
        ]
    );
    let dim = theme::to_color(theme::theme().colors.muted.with_alpha(0.5));
    assert!(has_quad_color(&scene, dim), "bar content is dimmed");
    assert!(scene.validate().is_ok());
}
