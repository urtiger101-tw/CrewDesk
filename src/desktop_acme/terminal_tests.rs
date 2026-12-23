use super::super::canvas::{Hit, Pointer, hit_at};
use super::super::paint::{Fonts, Painter};
use super::super::snapshot::sample_frame;
use super::super::view::panes;
use super::*;
use acme_core::{DrawCommand, Scene};

const CELL: (f32, f32) = (8.0, 18.0);
const ORIGIN: (f32, f32) = (100.0, 50.0);

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn focused_view() -> PaneView {
    let frame = sample_frame();
    panes(&frame, CELL, true, None, None)
        .into_iter()
        .find(|view| view.focused)
        .expect("sample frame has a focused pane")
}

fn painted(view: &PaneView, origin: (f32, f32), preedit: Option<&str>) -> (Scene, Vec<Hit>) {
    painted_with(view, origin, preedit, Pointer::default())
}

fn painted_ime(view: &PaneView, preedit: Preedit<'_>) -> (Scene, [f32; 4]) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let mut canvas = Canvas {
        scene: &mut scene,
        painter: &mut painter,
        theme: &theme,
        pointer: Pointer::default(),
        zh: true,
        hits: Vec::new(),
    };
    pane(&mut canvas, ORIGIN, view, CELL, Some(preedit));
    let body = body_rect(frame_of(view), view, CELL);
    let rect = ime_rect(&mut canvas, body, view, CELL, Some(preedit));
    (painted_only(scene), rect)
}

fn painted_with(
    view: &PaneView,
    origin: (f32, f32),
    preedit: Option<&str>,
    pointer: Pointer,
) -> (Scene, Vec<Hit>) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(1.0);
    let theme = theme::theme();
    let hits = {
        let mut canvas = Canvas {
            scene: &mut scene,
            painter: &mut painter,
            theme: &theme,
            pointer,
            zh: false,
            hits: Vec::new(),
        };
        let preedit = preedit.map(|text| Preedit { text, cursor: None });
        pane(&mut canvas, origin, view, CELL, preedit);
        canvas.hits
    };
    (painted_only(scene), hits)
}

/// The scene without the quads `paint::pad` adds, which paint nothing and are not what
/// these tests count.
fn painted_only(scene: Scene) -> Scene {
    let padding = paint::rect([0.0; 4]);
    let mut painted = Scene::new();
    for command in scene.commands() {
        if !matches!(command, DrawCommand::Quad(q) if q.rect == padding) {
            painted.push(command.clone());
        }
    }
    painted
}

/// Window-space frame of `view` painted at `ORIGIN`.
fn frame_of(view: &PaneView) -> [f32; 4] {
    window_rect(view.frame, ORIGIN)
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn quad_count(scene: &Scene) -> usize {
    scene
        .commands()
        .iter()
        .filter(|cmd| matches!(cmd, DrawCommand::Quad(_)))
        .count()
}

fn render_runs(view: &PaneView, grid: [f32; 4], cell: (f32, f32), scale: f32) -> (Scene, Painter) {
    let mut scene = Scene::new();
    let mut painter = Painter::new(Fonts::platform(false));
    painter.begin_frame(scale);
    let theme = theme::theme();
    draw_runs(
        &mut Canvas {
            scene: &mut scene,
            painter: &mut painter,
            theme: &theme,
            pointer: Pointer::default(),
            zh: false,
            hits: Vec::new(),
        },
        grid,
        view,
        cell,
    );
    (painted_only(scene), painter)
}

fn run_at(row: u16, col: u16, bg: Option<(u8, u8, u8)>) -> Run {
    Run {
        row,
        col,
        cols: 1,
        text: "x".into(),
        fg: (255, 255, 255),
        bg,
        bold: false,
        italic: false,
        underline: false,
        symbol: false,
        emoji: false,
        wide: false,
    }
}

#[test]
fn scrollbar_stays_outside_cells_and_maps_both_ends() {
    let mut view = focused_view();
    view.history_rows = 1000;
    let (_, hits) = painted(&view, ORIGIN, None);
    let track = hits
        .iter()
        .find(|h| h.action == UiAction::PaneScrollbar(view.pane_id))
        .unwrap()
        .rect;
    assert!(!overlaps(track, body_rect(frame_of(&view), &view, CELL)));
    let live = Scrollbar::new(track, view.rows, 1000, 0);
    assert!((live.thumb[1] + live.thumb[3] - track[1] - track[3]).abs() < 0.01);
    assert_eq!(live.offset_at(track[1] - 100.0, 0.0), 1000);
    assert_eq!(live.offset_at(track[1] + track[3] + 100.0, 0.0), 0);
    let oldest = Scrollbar::new(track, view.rows, 1000, 1000);
    assert_eq!(oldest.thumb[1], track[1]);
    let empty = Scrollbar::new(track, view.rows, 0, 0);
    assert_eq!(empty.thumb, track);
    assert_eq!(empty.offset_at(track[1], 0.0), 0);
    let tiny = Scrollbar::new([0.0, 0.0, 7.0, 18.0], 1, 100, 0);
    assert!(tiny.thumb[3] < tiny.track[3]);
    assert_eq!(tiny.offset_at(0.0, 0.0), 100);
    assert_eq!(tiny.offset_at(18.0, 0.0), 0);
}

#[test]
fn state_hover_keeps_header_and_grid_input_targets_unchanged() {
    let view = focused_view();
    let frame = frame_of(&view);
    let state = [
        close_rect(frame)[0] - STRIP_GAP - 18.0,
        frame[1] + 3.0,
        18.0,
        20.0,
    ];
    let (plain, plain_hits) = painted(&view, ORIGIN, None);
    let (hover, hover_hits) = painted_with(
        &view,
        ORIGIN,
        None,
        Pointer {
            pos: Some(centre(state)),
            pressed: false,
        },
    );
    assert!(
        quad_count(&hover) > quad_count(&plain),
        "state label is visible on hover"
    );
    assert_eq!(
        hover_hits, plain_hits,
        "a status label cannot intercept terminal input"
    );
    assert_eq!(
        hit_at(&hover_hits, centre(state)).unwrap().action,
        UiAction::FocusPane(view.pane_id)
    );
    assert_eq!(
        hit_at(&hover_hits, centre(body_rect(frame, &view, CELL)))
            .unwrap()
            .action,
        UiAction::PaneBody(view.pane_id)
    );
    assert!(hover.validate().is_ok());
}

#[test]
fn body_rect_insets_match_the_pane_padding() {
    let view = focused_view();
    let frame = [10.0, 20.0, view.frame[2], view.frame[3]];
    let body = body_rect(frame, &view, CELL);
    assert!(
        near(body[0] - frame[0], PAD_X / 2.0),
        "x inset {}",
        body[0] - frame[0]
    );
    assert!(
        near(body[1] - frame[1], PAD_Y - 6.0),
        "y inset {}",
        body[1] - frame[1]
    );
    assert!(near(body[2], f32::from(view.cols) * CELL.0));
    assert!(near(body[3], f32::from(view.rows) * CELL.1));
    let right_inset = frame[0] + frame[2] - (body[0] + body[2]);
    assert!(near(right_inset, PAD_X / 2.0), "right inset {right_inset}");
}

#[test]
fn cell_at_round_trips_every_cell_centre() {
    let view = focused_view();
    let body = body_rect([0.0, 0.0, view.frame[2], view.frame[3]], &view, CELL);
    let centre = |row: f32, col: f32| {
        (
            body[0] + (col + 0.5) * CELL.0,
            body[1] + (row + 0.5) * CELL.1,
        )
    };
    assert_eq!(cell_at(body, CELL, centre(3.0, 5.0)), (3, 5));
    for row in 0..view.rows {
        for col in 0..view.cols {
            let point = centre(f32::from(row), f32::from(col));
            assert_eq!(cell_at(body, CELL, point), (i32::from(row), i32::from(col)));
        }
    }
}

#[test]
fn cell_at_reports_negative_and_out_of_grid_values_unclamped() {
    let view = focused_view();
    let body = body_rect([0.0, 0.0, view.frame[2], view.frame[3]], &view, CELL);
    assert_eq!(
        cell_at(body, CELL, (body[0] - 1.0, body[1] - 1.0)),
        (-1, -1)
    );
    let far = (
        body[0] + f32::from(view.cols) * CELL.0 + 1.0,
        body[1] + f32::from(view.rows) * CELL.1 + 1.0,
    );
    assert_eq!(
        cell_at(body, CELL, far),
        (i32::from(view.rows), i32::from(view.cols))
    );
}

#[test]
fn caret_rect_sits_at_the_caret_cell() {
    let view = focused_view();
    assert_eq!((view.caret_cell.row, view.caret_cell.col), (3, 2));
    let body = body_rect([0.0, 0.0, view.frame[2], view.frame[3]], &view, CELL);
    assert_eq!(
        caret_rect(body, &view, CELL),
        [
            body[0] + 2.0 * CELL.0,
            body[1] + 3.0 * CELL.1,
            CELL.0,
            CELL.1
        ]
    );
}

#[test]
fn pane_registers_focus_then_grid_hits_and_validates() {
    let view = focused_view();
    let (scene, hits) = painted(&view, ORIGIN, None);
    assert_eq!(
        hits.len(),
        5,
        "frame, close, grid, state-hover focus and scrollbar: {hits:?}"
    );
    let frame = frame_of(&view);
    assert_eq!(hits[0].action, UiAction::FocusPane(view.pane_id));
    assert_eq!(hits[0].rect, frame);
    assert_eq!(hits[1].action, UiAction::ClosePane(view.pane_id));
    assert_eq!(hits[1].rect, close_rect(frame));
    assert_eq!(hits[2].action, UiAction::PaneBody(view.pane_id));
    assert_eq!(hits[2].rect, body_rect(frame, &view, CELL));
    assert_eq!(hits[3].action, UiAction::FocusPane(view.pane_id));
    assert!(!overlaps(hits[3].rect, hits[2].rect));
    assert_eq!(hits[4].action, UiAction::PaneScrollbar(view.pane_id));
    assert!(!overlaps(hits[4].rect, hits[2].rect));
    assert!(scene.validate().is_ok(), "{:?}", scene.validate());
}

#[test]
fn close_hit_sits_in_the_header_above_focus_and_off_the_body() {
    let view = focused_view();
    let (_, hits) = painted(&view, ORIGIN, None);
    let frame = frame_of(&view);
    let close = hits
        .iter()
        .position(|h| h.action == UiAction::ClosePane(view.pane_id))
        .expect("close hit is registered");
    let focus = hits
        .iter()
        .position(|h| h.action == UiAction::FocusPane(view.pane_id))
        .expect("focus hit is registered");
    assert!(close > focus, "close must be above the frame's focus hit");
    let rect = hits[close].rect;
    assert!(
        rect[1] >= frame[1] && rect[1] + rect[3] <= frame[1] + HEADER_H,
        "{rect:?}"
    );
    assert!(
        rect[0] >= frame[0] && rect[0] + rect[2] <= frame[0] + frame[2],
        "{rect:?}"
    );
    assert!(
        !overlaps(rect, body_rect(frame, &view, CELL)),
        "{rect:?} hits the grid"
    );
    let top = hit_at(&hits, centre(rect)).expect("centre is hit");
    assert_eq!(top.action, UiAction::ClosePane(view.pane_id));
}

#[test]
fn hovering_the_close_button_adds_its_hover_fill() {
    let view = focused_view();
    let (idle, _) = painted(&view, ORIGIN, None);
    let pointer = Pointer {
        pos: Some(centre(close_rect(frame_of(&view)))),
        pressed: false,
    };
    let (hover, _) = painted_with(&view, ORIGIN, None, pointer);
    assert_eq!(quad_count(&hover), quad_count(&idle) + 1);
    assert!(hover.validate().is_ok());
}

#[test]
fn drag_source_and_target_draw_overlay_quads_and_none_does_not() {
    let base = focused_view();
    let (plain, _) = painted(&base, ORIGIN, None);
    let source = PaneView {
        drag: PaneDrag::Source,
        ..base.clone()
    };
    let target = PaneView {
        drag: PaneDrag::Target,
        ..base
    };
    let (source_scene, _) = painted(&source, ORIGIN, None);
    let (target_scene, _) = painted(&target, ORIGIN, None);
    assert_eq!(
        quad_count(&source_scene),
        quad_count(&plain) + 1,
        "dim overlay"
    );
    assert_eq!(
        quad_count(&target_scene),
        quad_count(&plain) + 1,
        "tint and outline"
    );
    assert_eq!(
        target_scene.commands().len(),
        plain.commands().len() + 2,
        "outline quad and the Move here label"
    );
    assert!(
        source_scene.validate().is_ok(),
        "{:?}",
        source_scene.validate()
    );
    assert!(
        target_scene.validate().is_ok(),
        "{:?}",
        target_scene.validate()
    );
}

#[test]
fn a_run_with_a_background_adds_a_quad() {
    let base = focused_view();
    let mut plain = base.clone();
    plain.runs = vec![run_at(0, 0, None)];
    let mut tinted = base;
    tinted.runs = vec![run_at(0, 0, Some((255, 0, 0)))];
    let (plain_scene, _) = painted(&plain, ORIGIN, None);
    let (tinted_scene, _) = painted(&tinted, ORIGIN, None);
    assert_eq!(quad_count(&tinted_scene), quad_count(&plain_scene) + 1);
    assert!(tinted_scene.validate().is_ok());
}

#[test]
fn styled_spaces_keep_background_and_underline_without_submitting_text() {
    let mut view = focused_view();
    view.runs.clear();
    let (empty, _) = painted(&view, ORIGIN, None);

    view.runs.push(Run {
        cols: 3,
        text: "   ".into(),
        underline: true,
        ..run_at(1, 2, Some((75, 95, 120)))
    });
    let (styled, _) = painted(&view, ORIGIN, None);

    assert_eq!(quad_count(&styled), quad_count(&empty) + 2);
    assert_eq!(styled.commands().len(), empty.commands().len() + 2);
    let body = body_rect(frame_of(&view), &view, CELL);
    let (x, y) = cell_origin(body, CELL, 1, 2);
    let wanted = [
        paint::rect([x, y, CELL.0 * 3.0, CELL.1]),
        paint::rect([x, y + CELL.1 - 2.0, CELL.0 * 3.0, 1.0]),
    ];
    for rect in wanted {
        assert!(
            styled
                .commands()
                .iter()
                .any(|cmd| matches!(cmd, DrawCommand::Quad(q) if q.rect == rect)),
            "{rect:?}"
        );
    }
    assert!(styled.validate().is_ok());
}

#[test]
fn standalone_clusters_center_on_their_grid_spans_at_fractional_scale() {
    let mut view = focused_view();
    view.runs = vec![
        Run {
            text: "e\u{301}".into(),
            ..run_at(0, 0, None)
        },
        Run {
            text: "\u{4f60}\u{fe00}".into(),
            cols: 2,
            wide: true,
            ..run_at(0, 1, None)
        },
        Run {
            text: "RS".into(),
            cols: 2,
            ..run_at(0, 3, None)
        },
    ];
    let cell = (27.75, 23.0);
    let grid = [31.3, 15.7, 5.0 * cell.0, cell.1];
    let (scene, mut painter) = render_runs(&view, grid, cell, 1.25);
    let placements: Vec<_> = scene
        .commands()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCommand::Text(prim) => Some(prim),
            _ => None,
        })
        .collect();
    assert_eq!(placements.len(), 3);
    let width = |painter: &mut Painter, text: &str, face| {
        let size = painter.mono_size;
        painter
            .measure(
                text,
                TextSpec {
                    face,
                    ..TextSpec::mono(size)
                },
            )
            .width
    };
    for (placement, run, face) in [
        (placements[0], &view.runs[0], Face::Mono),
        (placements[1], &view.runs[1], Face::Cjk),
    ] {
        let (left, _) = cell_origin(grid, cell, run.row, run.col);
        let used = width(&mut painter, &run.text, face);
        let offset = (f32::from(run.cols) * cell.0 - used) / 2.0;
        assert!(used > 0.0 && offset > 1.0, "{run:?}: advance {used}");
        assert!(near(placement.origin.x.get(), painter.snap(left + offset)));
    }
    let (left, _) = cell_origin(grid, cell, 0, 3);
    assert_eq!(placements[2].origin.x.get(), painter.snap(left));
    assert!(
        placements
            .iter()
            .all(|p| p.origin.y == placements[0].origin.y)
    );
    assert!(scene.validate().is_ok());
}

#[test]
fn adjacent_runs_keep_ink_within_their_snapped_columns() {
    let mut view = focused_view();
    view.runs = vec![
        Run {
            text: "W".into(),
            italic: true,
            ..run_at(0, 0, None)
        },
        Run {
            text: "W".into(),
            ..run_at(0, 1, Some((75, 95, 120)))
        },
    ];
    // Use intentionally small cells to exercise overflowing glyph bitmaps with real fonts.
    let cell = (4.2, 23.0);
    let grid = [31.3, 15.7, 2.0 * cell.0, cell.1];
    let scale = 1.5;
    let (scene, _) = render_runs(&view, grid, cell, scale);
    let mut text_count = 0;
    for cmd in scene.commands() {
        let DrawCommand::Text(prim) = cmd else {
            continue;
        };
        let (left, _) = cell_origin(grid, cell, 0, text_count);
        let (right, _) = cell_origin(grid, cell, 0, text_count + 1);
        let left = (left * scale).round();
        let right = (right * scale).round();
        assert!(!prim.glyphs.is_empty());
        for glyph in &prim.glyphs {
            let origin = (prim.origin.x.get() * scale).round() + glyph.x;
            assert!(origin >= left);
            assert!(origin + glyph.width <= right);
        }
        text_count += 1;
    }
    assert_eq!(text_count, 2);
    assert!(scene.validate().is_ok());
}

#[test]
fn procedural_cells_are_quads_on_the_cell_edges_not_text() {
    let base = focused_view();
    let text_count = |scene: &Scene| {
        scene
            .commands()
            .iter()
            .filter(|c| matches!(c, DrawCommand::Text(_)))
            .count()
    };
    let mut empty = base.clone();
    empty.runs = Vec::new();
    let mut block = base;
    block.runs = vec![Run {
        text: "█".into(),
        ..run_at(1, 3, Some((0, 0, 255)))
    }];
    let (empty_scene, _) = painted(&empty, ORIGIN, None);
    let (block_scene, _) = painted(&block, ORIGIN, None);
    assert_eq!(
        text_count(&block_scene),
        text_count(&empty_scene),
        "no glyph text"
    );
    assert_eq!(quad_count(&block_scene), quad_count(&empty_scene) + 2);
    // The background and the block cover the same snapped cell rect.
    let quads: Vec<[f32; 4]> = block_scene
        .commands()
        .iter()
        .filter_map(|c| match c {
            DrawCommand::Quad(q) => Some([
                q.rect.origin.x.get(),
                q.rect.origin.y.get(),
                q.rect.size.width.get(),
                q.rect.size.height.get(),
            ]),
            _ => None,
        })
        .collect();
    let grid = body_rect(frame_of(&block), &block, CELL);
    let (x, y) = cell_origin(grid, CELL, 1, 3);
    let want = [x, y, CELL.0, CELL.1];
    let hits = quads
        .iter()
        .filter(|q| q.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3))
        .count();
    assert_eq!(hits, 2, "{want:?} in {quads:?}");
    assert!(block_scene.validate().is_ok());
}

#[test]
fn a_hidden_caret_draws_less_than_a_solid_one() {
    let base = focused_view();
    let solid = PaneView {
        caret: Caret::Solid,
        ..base.clone()
    };
    let hidden = PaneView {
        caret: Caret::Hidden,
        ..base
    };
    let (solid_scene, _) = painted(&solid, ORIGIN, None);
    let (hidden_scene, _) = painted(&hidden, ORIGIN, None);
    assert!(hidden_scene.commands().len() < solid_scene.commands().len());
    assert_eq!(
        hidden_scene.commands().len() + 1,
        solid_scene.commands().len()
    );
}

#[test]
fn preedit_draws_only_in_the_focused_pane() {
    let focused = focused_view();
    let unfocused = PaneView {
        focused: false,
        ..focused.clone()
    };
    let (none, _) = painted(&focused, ORIGIN, None);
    let (empty, _) = painted(&focused, ORIGIN, Some(""));
    let (composing, _) = painted(&focused, ORIGIN, Some("ni hao"));
    let (other, _) = painted(&unfocused, ORIGIN, Some("ni hao"));
    let (other_none, _) = painted(&unfocused, ORIGIN, None);
    assert_eq!(
        empty.commands().len(),
        none.commands().len(),
        "empty preedit draws nothing"
    );
    assert_eq!(
        composing.commands().len(),
        none.commands().len() + 3,
        "backdrop, text and underline"
    );
    assert_eq!(
        other.commands().len(),
        other_none.commands().len(),
        "unfocused panes ignore IME"
    );
    assert!(composing.validate().is_ok());
}

#[test]
fn composition_and_candidates_stay_on_the_grid_at_the_right_edge() {
    let mut view = focused_view();
    view.caret_cell.col = view.cols - 2;
    let body = body_rect(frame_of(&view), &view, CELL);
    let (left, right) = (body[0], body[0] + body[2]);
    let (none, _) = painted(&view, ORIGIN, None);
    // What composing adds: the text's extent and the candidate rect.
    let spans = |text: &str, cursor| {
        let (scene, rect) = painted_ime(&view, Preedit { text, cursor });
        let (from, to) = scene
            .commands()
            .iter()
            .filter(|cmd| !none.commands().contains(cmd))
            .find_map(|cmd| match cmd {
                DrawCommand::Text(t) => {
                    Some(t.glyphs.iter().fold((f32::MAX, f32::MIN), |(from, to), g| {
                        let at = t.origin.x.get() + g.x;
                        (from.min(at), to.max(at + g.width))
                    }))
                }
                _ => None,
            })
            .expect("the composition is drawn");
        (from, to, rect)
    };
    let on_grid = |rect: [f32; 4]| rect[0] >= left && rect[0] + rect[2] <= right + 1e-3;

    // Fits the grid, but not between the caret and the edge: moved left, whole.
    let text = "zhongwenshurufa";
    let end = Some((text.len(), text.len()));
    let (from, to, rect) = spans(text, end);
    assert!(
        from >= left - 1.0 && to <= right + 1.0,
        "{from}..{to} in {left}..{right}"
    );
    assert!(on_grid(rect), "{rect:?}");

    // Wider than the grid: it scrolls to the cursor, and the candidates stay on it.
    let long = "zhong".repeat(usize::from(view.cols));
    let (_, to, rect) = spans(&long, Some((long.len(), long.len())));
    assert!(
        to <= right + 1.0,
        "the end being typed is visible: {to} > {right}"
    );
    assert!(on_grid(rect), "{rect:?}");
    let (from, _, rect) = spans(&long, Some((0, 0)));
    assert!(from >= left - 1.0, "back at the start: {from} < {left}");
    assert!(on_grid(rect), "{rect:?}");
    let (_, _, rect) = spans(&long, None);
    assert!(on_grid(rect), "{rect:?}");
}

#[test]
fn the_ime_cursor_is_shown_and_candidates_follow_it() {
    let view = focused_view();
    let text = "ㄋㄧˇ好";
    let body = body_rect(frame_of(&view), &view, CELL);
    let caret = caret_rect(body, &view, CELL);
    let plain = Preedit { text, cursor: None };
    let (plain_scene, plain_rect) = painted_ime(&view, plain);
    assert_eq!(plain_rect, caret, "no cursor: candidates at the caret cell");

    // Converting the last character (好): it is highlighted and candidates open under it.
    let start = text.len() - "好".len();
    let converting = Preedit {
        text,
        cursor: Some((start, text.len())),
    };
    let (scene, rect) = painted_ime(&view, converting);
    assert_eq!(scene.commands().len(), plain_scene.commands().len() + 1);
    assert!(rect[0] > caret[0] + 1.0, "{rect:?} follows the cursor");
    assert_eq!((rect[1], rect[2], rect[3]), (caret[1], caret[2], caret[3]));

    // An insertion point gets a caret bar; a cursor in the middle of a char is clamped.
    let inside = Preedit {
        text,
        cursor: Some((start + 1, start + 1)),
    };
    let (bar_scene, bar_rect) = painted_ime(&view, inside);
    assert_eq!(bar_scene.commands().len(), plain_scene.commands().len() + 1);
    assert_eq!(bar_rect[0], rect[0], "clamped to the start of 好");
    assert!(bar_scene.validate().is_ok());
}
