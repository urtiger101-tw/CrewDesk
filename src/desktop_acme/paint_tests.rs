use super::*;

#[test]
fn measures_and_draws_cached_text() {
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let m = painter.measure("CrewDesk", TextSpec::ui(13.0));
    assert!(m.width > 20.0 && m.height > 10.0 && m.baseline > 0.0);
    let mut scene = Scene::new();
    let w = painter.text(
        &mut scene,
        "CrewDesk",
        TextSpec::ui(13.0),
        (4.0, 4.0),
        Color::rgba(1.0, 1.0, 1.0, 1.0),
    );
    assert_eq!(w, m.width);
    assert_eq!(scene.commands().len(), 1);
    assert!(scene.validate().is_ok());
    assert_eq!(
        painter.shapes.len(),
        1,
        "the second request reuses the shaped layout"
    );
}

#[test]
fn elides_long_text_to_the_width() {
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let spec = TextSpec::ui(13.0);
    let full = painter
        .measure("a long window title that does not fit", spec)
        .width;
    let mut scene = Scene::new();
    let drawn = painter.text_elided(
        &mut scene,
        "a long window title that does not fit",
        spec,
        (0.0, 0.0),
        full / 2.0,
        Color::rgba(1.0, 1.0, 1.0, 1.0),
    );
    assert!(drawn <= full / 2.0 + 1.0, "{drawn} > {}", full / 2.0);
    assert!(painter.fit_index("ok", spec, 500.0).is_none());
}

#[test]
fn snapped_rects_tile_without_seams_at_fractional_scales() {
    for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        let cell = 7.69_f32;
        for col in 0..200_u16 {
            let a = snap_rect([f32::from(col) * cell, 0.0, cell, 17.3], scale);
            let b = snap_rect([f32::from(col + 1) * cell, 0.0, cell, 17.3], scale);
            assert!((a[0] + a[2] - b[0]).abs() < 1e-4, "gap at {col} x{scale}");
            for edge in [a[0], a[0] + a[2]] {
                let px = edge * scale;
                assert!((px - px.round()).abs() < 1e-3, "{px} not on a pixel");
            }
        }
    }
}

fn uploads_in(scene: &Scene) -> usize {
    scene
        .commands()
        .iter()
        .map(|c| match c {
            DrawCommand::Text(t) => t.uploads.len(),
            _ => 0,
        })
        .sum()
}

#[test]
fn a_glyph_is_uploaded_by_the_first_frame_that_draws_it_and_again_after_a_reset() {
    let mut painter = Painter::new(Fonts::platform(false));
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let draw = |painter: &mut Painter| {
        painter.begin_frame(1.0);
        let mut scene = Scene::new();
        painter.text(
            &mut scene,
            "garble",
            TextSpec::mono(14.0),
            (0.0, 0.0),
            white,
        );
        assert!(scene.validate().is_ok());
        uploads_in(&scene)
    };
    let fresh = draw(&mut painter);
    assert!(fresh > 0, "first draw rasterizes glyphs");
    assert_eq!(draw(&mut painter), 0, "the renderer keeps what it was sent");
    painter.reset_atlas();
    assert_eq!(
        draw(&mut painter),
        fresh,
        "a cleared atlas sends them again"
    );
}

/// Painter with one tiny atlas page, so a frame of large glyphs overflows it.
fn tiny_atlas_painter() -> Painter {
    Painter::with_atlas(
        Fonts::platform(false),
        GlyphAtlasConfig {
            page_width: 64,
            page_height: 64,
            max_pages: 1,
        },
    )
}

const MANY: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

#[test]
fn a_frame_that_drops_glyphs_asks_for_another_and_the_next_one_recovers() {
    let mut painter = tiny_atlas_painter();
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    painter.begin_frame(1.0);
    assert!(!painter.needs_repaint());
    let mut scene = Scene::new();
    painter.text(&mut scene, MANY, TextSpec::mono(40.0), (0.0, 0.0), white);
    assert!(painter.needs_repaint(), "a full atlas dropped glyphs");

    // The next frame makes room before painting; a frame that fits drops nothing.
    painter.begin_frame(1.0);
    assert!(!painter.needs_repaint());
    let mut next = Scene::new();
    painter.text(&mut next, "AB", TextSpec::mono(14.0), (0.0, 0.0), white);
    assert!(!painter.needs_repaint());
    assert!(uploads_in(&next) > 0);

    // A frame that never fits asks only a few times in a row.
    let asked = (0..10)
        .filter(|_| {
            painter.begin_frame(1.0);
            let mut scene = Scene::new();
            painter.text(&mut scene, MANY, TextSpec::mono(40.0), (0.0, 0.0), white);
            painter.needs_repaint()
        })
        .count();
    assert_eq!(asked, REPAINT_RETRIES as usize);
}

#[test]
fn a_glyph_whose_page_was_evicted_is_uploaded_again() {
    let mut painter = tiny_atlas_painter();
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    let draw = |painter: &mut Painter, text: &str| {
        let mut scene = Scene::new();
        painter.text(&mut scene, text, TextSpec::mono(40.0), (0.0, 0.0), white);
        uploads_in(&scene)
    };
    painter.begin_frame(1.0);
    assert_eq!(draw(&mut painter, "A"), 1);
    draw(&mut painter, MANY);
    let before = painter.atlas.page_evictions();

    // The overflow evicts the page at the next frame boundary; its slots are free for
    // other glyphs, so the glyph must travel again.
    painter.begin_frame(1.0);
    assert_ne!(painter.atlas.page_evictions(), before);
    assert_eq!(draw(&mut painter, "A"), 1);
}

#[test]
fn a_terminal_zoom_clears_the_shape_and_glyph_caches() {
    let mut painter = Painter::new(Fonts::platform(false));
    let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
    painter.begin_frame(1.0);
    let mut scene = Scene::new();
    painter.text(&mut scene, "zoom", TextSpec::mono(16.0), (0.0, 0.0), white);
    painter.begin_frame(1.0);
    assert_eq!(painter.shapes.len(), 1, "same size keeps the caches");
    assert!(!painter.atlas.is_empty());
    painter.mono_size += 1.0;
    painter.begin_frame(1.0);
    assert_eq!(painter.shapes.len(), 0);
    assert!(painter.atlas.is_empty());
}

#[test]
fn a_full_shape_cache_ages_out_only_what_is_no_longer_drawn() {
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let spec = TextSpec::ui(13.0);
    let kept = painter.layout("kept", spec);
    let idle = painter.layout("idle", spec);
    let style = StyleKey {
        face: spec.face,
        size: spec.size.to_bits(),
        bold: false,
        italic: false,
        scale: 1.0_f32.to_bits(),
    };
    for generation in 0..3 {
        for i in 0..SHAPE_CACHE_LIMIT {
            let text = format!("{generation} {i}");
            painter.shapes.insert(style, &text, Arc::clone(&kept));
        }
        painter.begin_frame(1.0);
        assert!(
            Arc::ptr_eq(&kept, &painter.layout("kept", spec)),
            "a string still on screen is not shaped again"
        );
        assert!(painter.shapes.len() <= 2 * SHAPE_CACHE_LIMIT + 2, "bounded");
    }
    assert!(
        !Arc::ptr_eq(&idle, &painter.layout("idle", spec)),
        "a string no longer drawn is dropped"
    );
    // Closing a secret field replaces the families to drop its strings: both generations.
    painter.set_families(Fonts::platform(false));
    assert_eq!(painter.shapes.len(), 0);
}

#[test]
fn script_fallback_families() {
    if !cfg!(windows) {
        assert_eq!(script_family("한글", Face::Mono), None);
        return;
    }
    for (text, face, want) in [
        ("한글", Face::Mono, Some(HANGUL_FAMILY)),
        ("ㅎ", Face::Cjk, Some(HANGUL_FAMILY)),
        ("\u{20000}", Face::Mono, Some(EXT_B_FAMILY)),
        ("\u{30000}", Face::Mono, Some(EXT_G_FAMILY)),
        ("你好", Face::Mono, Some(CJK_FAMILY)),
        ("かな", Face::Ui, Some(CJK_FAMILY)),
        ("，", Face::Mono, Some(CJK_FAMILY)),
        ("Ａ", Face::Mono, Some(CJK_FAMILY)),
        ("你", Face::Symbol, None),
        ("😀", Face::Mono, Some(EMOJI_FAMILY)),
        ("😀", Face::Symbol, None),
        ("😀", Face::Emoji, None),
        ("abc", Face::Mono, None),
        ("x", Face::Icon, None),
    ] {
        assert_eq!(script_family(text, face), want, "{text:?} {face:?}");
    }
    let fonts = Fonts::platform(false);
    assert_eq!(fonts.family(Face::Emoji), EMOJI_FAMILY);
    assert_eq!(fonts.family(Face::Cjk), CJK_FAMILY);
}

#[test]
fn shapes_and_rasterizes_hangul_supplementary_ideographs_and_emoji() {
    if !cfg!(windows) {
        return;
    }
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    for (sample, face, bold) in [
        ("한글", Face::Cjk, true),
        ("\u{20000}", Face::Cjk, true),
        ("😀", Face::Emoji, true),
        ("✅", Face::Emoji, false),
        ("🤖", Face::Mono, false),
    ] {
        let spec = TextSpec {
            face,
            size: 16.0,
            bold,
            italic: false,
        };
        let mut scene = Scene::new();
        let width = painter.text(
            &mut scene,
            sample,
            spec,
            (0.0, 0.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        );
        assert!(width > 0.0, "{sample:?}");
        let Some(DrawCommand::Text(primitive)) = scene.commands().first() else {
            panic!("expected text command for {sample:?}");
        };
        assert!(!primitive.glyphs.is_empty(), "{sample:?} rasterized");
        assert_eq!(painter.fonts.diagnostics().missing_glyphs, 0, "{sample:?}");
    }
}

#[test]
fn text_origin_lands_on_a_physical_pixel() {
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.25);
    let mut scene = Scene::new();
    painter.text_on_baseline(
        &mut scene,
        "ab",
        TextSpec::mono(14.0),
        (3.3, 11.1),
        Color::rgba(1.0, 1.0, 1.0, 1.0),
    );
    let Some(DrawCommand::Text(text)) = scene.commands().first() else {
        panic!("expected a text command");
    };
    for v in [text.origin.x.get(), text.origin.y.get()] {
        let px = v * 1.25;
        assert!((px - px.round()).abs() < 1e-3, "{px} not on a pixel");
    }
}

#[test]
fn mono_cells_have_one_advance() {
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let one = painter.measure("M", TextSpec::mono(14.0)).width;
    let ten = painter.measure("MMMMMMMMMM", TextSpec::mono(14.0)).width;
    assert!((ten - one * 10.0).abs() < 1.0, "{one} * 10 != {ten}");
}

#[test]
fn shapes_and_rasterizes_bopomofo_italic_cjk_and_bold_italic_symbols() {
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    for (sample, spec) in [
        ("ㄅㄆㄇㄈㄓㄨˋㄧㄣ", TextSpec::mono(14.0)),
        (
            "測試繁體中文",
            TextSpec {
                face: Face::Mono,
                size: 14.0,
                bold: true,
                italic: true,
            },
        ),
        (
            "⏺",
            TextSpec {
                face: Face::Symbol,
                size: 14.0,
                bold: true,
                italic: true,
            },
        ),
    ] {
        let mut scene = Scene::new();
        let width = painter.text(
            &mut scene,
            sample,
            spec,
            (0.0, 0.0),
            Color::rgba(1.0, 1.0, 1.0, 1.0),
        );
        assert!(width > 0.0, "expected positive width for {sample:?}");
        let Some(DrawCommand::Text(primitive)) = scene.commands().first() else {
            panic!("expected text command for {sample:?}");
        };
        assert!(
            !primitive.glyphs.is_empty(),
            "expected rasterized glyphs for {sample:?}"
        );
    }
}

#[test]
fn clipping_glyph_edges_moves_the_atlas_source_only_on_the_left() {
    for format in [AtlasFormat::Alpha8, AtlasFormat::Rgba8] {
        let glyph = PreparedGlyph {
            atlas_id: 1,
            x: -2,
            y: -9,
            width: 14,
            height: 10,
            atlas_x: 30,
            atlas_y: 60,
            atlas_page: 1,
            format,
        };
        let clipped = clip_glyph_to_columns(glyph, 0, 8).unwrap();
        assert_eq!(
            clipped,
            PreparedGlyph {
                x: 0,
                width: 8,
                atlas_x: 32,
                ..glyph
            },
        );
        assert_eq!(clip_glyph_to_columns(glyph, -2, 12), Some(glyph));
        assert_eq!(clip_glyph_to_columns(glyph, 12, 20), None);
        assert_eq!(clip_glyph_to_columns(glyph, -20, -2), None);
        assert_eq!(clip_glyph_to_columns(glyph, 5, 5), None);
    }
}

#[test]
fn overwide_heart_variations_fit_instead_of_losing_half_the_glyph() {
    if !cfg!(windows) {
        return;
    }
    let mut painter = Painter::new(Fonts::platform(false));
    let scale = 1.25;
    painter.begin_frame(scale);
    let color = Color::rgba(1.0, 1.0, 1.0, 1.0);
    for (text, face) in [
        ("\u{2764}\u{fe0e}", Face::Symbol),
        ("\u{2764}\u{fe0f}", Face::Emoji),
    ] {
        let spec = TextSpec {
            face,
            ..TextSpec::mono(16.0)
        };
        let (left, baseline) = (13.3, 24.0);
        let right = left + 9.6;
        let mut natural = Scene::new();
        painter.text_on_baseline(&mut natural, text, spec, (left, baseline), color);
        let mut fitted = Scene::new();
        painter.text_in_cells(
            &mut fitted,
            text,
            spec,
            (left, right, baseline),
            true,
            color,
        );
        let (DrawCommand::Text(natural), DrawCommand::Text(fitted)) =
            (&natural.commands()[0], &fitted.commands()[0])
        else {
            panic!("expected glyph paint for {text:?}");
        };

        let fitted_glyph = fitted.glyphs.first().expect("fitted symbol has ink");
        assert!(
            fitted_glyph.height < natural.glyphs[0].height,
            "{text:?} fits by resizing its glyph before cropping"
        );
        assert_eq!(fitted_glyph.format, natural.glyphs[0].format);
        let origin = (fitted.origin.x.get() * scale).round() + fitted_glyph.x;
        assert!(origin >= (left * scale).round());
        assert!(origin + fitted_glyph.width <= (right * scale).round());
    }
}
