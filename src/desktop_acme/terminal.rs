//! Pane frames and terminal grids. See docs/team/acme-shell/TASK-terminal.md.
//! Paints one pane (glow, glass frame, metal header, terminal body with its cell runs,
//! selection, caret and IME preedit) and maps window pixels back to grid cells.
use super::canvas::{Canvas, MONO_SIZE, SMALL_SIZE, UiAction};
use super::caret::Caret;
use super::geometry::{PAD_X, PAD_Y};
use super::grid::Run;
use super::paint::{self, Face, TextSpec};
use super::theme;
use super::view::{self, PaneView};
use crate::desktop_protocol::PaneState;
use acme_core::Color;

/// Header strip height (`pane-frame.slint`: `header: 26px`).
const HEADER_H: f32 = 26.0;
/// Space between header items and the frame edge (`spacing: 6px`).
const STRIP_GAP: f32 = 6.0;
/// Left pad of the title (`padding-left: 10px`).
const TITLE_PAD: f32 = 10.0;
/// Status chip height (`status-chip.slint`: `height: 20px`).
const CHIP_H: f32 = 20.0;
/// Terminal body inset from the frame: x 4px, y header + 2px, bottom 6px.
const BODY_INSET_X: f32 = 4.0;
const BODY_TOP: f32 = HEADER_H + 2.0;
const BODY_BOTTOM: f32 = 6.0;
/// Grid inset inside the frame: half the horizontal pad, and the header plus its gap and
/// the terminal inset (`PAD_Y - 6`), matching `geometry::PAD_X`/`PAD_Y`.
const GRID_INSET_X: f32 = PAD_X / 2.0;
const GRID_INSET_Y: f32 = PAD_Y - 6.0;
/// Focus glow sits this far outside the frame.
const GLOW_OUTSET: f32 = 2.0;
/// Caret bar width and the selection/caret alphas (`terminal-view.slint`).
const BAR_W: f32 = 2.0;
const SELECTION_ALPHA: f32 = 0.35;
const CARET_DIM_ALPHA: f32 = 0.25;
const CARET_RING_ALPHA: f32 = 0.45;
/// Autofocus marker drawn in the header.
const AUTOFOCUS_GLYPH: &str = "◎";

/// Grid rect inside a pane frame (window coords): x + 8, y + 30, width cols*cell_w,
/// height rows*cell_h. The insets must equal geometry::PAD_X / 2 and PAD_Y - 6.
pub fn body_rect(frame: [f32; 4], view: &PaneView, cell: (f32, f32)) -> [f32; 4] {
    [
        frame[0] + GRID_INSET_X,
        frame[1] + GRID_INSET_Y,
        f32::from(view.cols) * cell.0,
        f32::from(view.rows) * cell.1,
    ]
}

/// Cell under `point` (window coords) for a body rect, as (row, col) i32, NOT clamped
/// (the controller clamps). Uses floor, so points above/left give negative values.
pub fn cell_at(body: [f32; 4], cell: (f32, f32), point: (f32, f32)) -> (i32, i32) {
    let row = ((point.1 - body[1]) / cell.1.max(1.0)).floor();
    let col = ((point.0 - body[0]) / cell.0.max(1.0)).floor();
    (row as i32, col as i32)
}

/// IME candidate rect for the caret cell: [x, y, cell_w, cell_h] in window coords.
pub fn caret_rect(body: [f32; 4], view: &PaneView, cell: (f32, f32)) -> [f32; 4] {
    let (x, y) = cell_origin(body, cell, view.caret_cell.row, view.caret_cell.col);
    [x, y, cell.0, cell.1]
}

/// Draw one pane whose frame is `view.frame` offset by `origin` (pane-area top-left).
/// Registers `UiAction::FocusPane` over the whole frame, then `UiAction::PaneBody` over the
/// terminal grid only, so header and border clicks never reach the PTY as cells.
/// `preedit` is IME composition for the focused pane: draw it at the caret, underlined.
pub fn pane(
    canvas: &mut Canvas<'_>,
    origin: (f32, f32),
    view: &PaneView,
    cell: (f32, f32),
    preedit: Option<&str>,
) {
    let frame = window_rect(view.frame, origin);
    canvas.hit(frame, UiAction::FocusPane(view.pane_id));
    canvas.hit(
        body_rect(frame, view, cell),
        UiAction::PaneBody(view.pane_id),
    );
    draw_glow(canvas, frame, view);
    draw_frame(canvas, frame, view);
    draw_header(canvas, frame, view);
    draw_body_background(canvas, frame);
    let grid = body_rect(frame, view, cell);
    paint::push_clip(canvas.scene, grid);
    draw_runs(canvas, grid, view, cell);
    draw_selection(canvas, grid, view, cell);
    draw_caret(canvas, grid, view, cell);
    if let Some(text) = preedit.filter(|text| view.focused && !text.is_empty()) {
        draw_preedit(canvas, grid, view, cell, text);
    }
    paint::pop_clip(canvas.scene);
}

fn window_rect([x, y, w, h]: [f32; 4], (ox, oy): (f32, f32)) -> [f32; 4] {
    [x + ox, y + oy, w, h]
}

/// Top-left of cell (`row`, `col`) for a grid rect.
fn cell_origin(grid: [f32; 4], cell: (f32, f32), row: u16, col: u16) -> (f32, f32) {
    (
        grid[0] + f32::from(col) * cell.0,
        grid[1] + f32::from(row) * cell.1,
    )
}

fn is_blocked(view: &PaneView) -> bool {
    matches!(view.state, PaneState::Blocked)
}

/// Focus glow: a transparent framed quad 2px outside the frame, edged by `ring` (or
/// `warning` when the agent is blocked).
fn draw_glow(canvas: &mut Canvas<'_>, frame: [f32; 4], view: &PaneView) {
    if !view.focused {
        return;
    }
    let colors = canvas.theme.colors;
    let edge = if is_blocked(view) {
        colors.warning
    } else {
        colors.ring
    };
    let edge = canvas.color(edge.with_alpha(0.5));
    let radius = canvas.theme.radii.md + GLOW_OUTSET;
    let [x, y, w, h] = frame;
    let outset = [
        x - GLOW_OUTSET,
        y - GLOW_OUTSET,
        w + 2.0 * GLOW_OUTSET,
        h + 2.0 * GLOW_OUTSET,
    ];
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    paint::framed(canvas.scene, outset, clear, radius, (1.0, edge));
}

/// Glass frame: `surface` fill, `ring` edge when focused, `border` otherwise.
fn draw_frame(canvas: &mut Canvas<'_>, frame: [f32; 4], view: &PaneView) {
    let colors = canvas.theme.colors;
    let edge = if view.focused {
        colors.ring
    } else {
        colors.border
    };
    let radius = canvas.theme.radii.md;
    canvas.panel(frame, colors.surface, edge, radius);
}

/// Header strip, title, autofocus marker and state chip, laid out right to left.
fn draw_header(canvas: &mut Canvas<'_>, frame: [f32; 4], view: &PaneView) {
    let colors = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    let [x, y, w, _] = frame;
    let alpha = if view.focused { 1.0 } else { 0.75 };
    canvas.fill(
        [x, y, w, HEADER_H],
        colors.secondary.with_alpha(alpha),
        radius,
    );

    let state_text = view::state_name(view.state);
    let chip_w = canvas.chip_width(state_text);
    let chip_x = x + w - STRIP_GAP - chip_w;
    let state_color = theme::state_color(canvas.theme, view.state);
    let chip_rect = [chip_x, y + (HEADER_H - CHIP_H) / 2.0, chip_w, CHIP_H];
    canvas.chip(chip_rect, state_color, state_text);

    let mut right = chip_x - STRIP_GAP;
    if view.autofocus {
        right = draw_autofocus_marker(canvas, y, right);
    }
    let title_x = x + TITLE_PAD;
    let title_rect = [title_x, y, (right - title_x).max(0.0), HEADER_H];
    canvas.label(
        title_rect,
        &view.title,
        TextSpec::ui(SMALL_SIZE).bold(),
        colors.foreground,
    );
}

/// Draws the "◎" marker ending at `right` and returns the new right edge for the title.
fn draw_autofocus_marker(canvas: &mut Canvas<'_>, y: f32, right: f32) -> f32 {
    let accent = canvas.theme.colors.accent;
    let spec = TextSpec {
        face: Face::Symbol,
        ..TextSpec::ui(SMALL_SIZE)
    };
    let glyph_w = canvas.painter.measure(AUTOFOCUS_GLYPH, spec).width;
    let glyph_x = right - glyph_w;
    canvas.label(
        [glyph_x, y, glyph_w, HEADER_H],
        AUTOFOCUS_GLYPH,
        spec,
        accent,
    );
    glyph_x - STRIP_GAP
}

/// Terminal body background at the inset below the header.
fn draw_body_background(canvas: &mut Canvas<'_>, frame: [f32; 4]) {
    let [x, y, w, h] = frame;
    let rect = [
        x + BODY_INSET_X,
        y + BODY_TOP,
        w - 2.0 * BODY_INSET_X,
        h - BODY_TOP - BODY_BOTTOM,
    ];
    let fill = theme::terminal_bg(canvas.theme);
    let radius = canvas.theme.radii.sm;
    canvas.fill(rect, fill, radius);
}

/// Cell runs, each with an optional background, its glyphs and an optional underline.
fn draw_runs(canvas: &mut Canvas<'_>, grid: [f32; 4], view: &PaneView, cell: (f32, f32)) {
    for run in &view.runs {
        draw_run(canvas, grid, run, cell);
    }
}

fn draw_run(canvas: &mut Canvas<'_>, grid: [f32; 4], run: &Run, cell: (f32, f32)) {
    let (x, y) = cell_origin(grid, cell, run.row, run.col);
    let width = f32::from(run.cols) * cell.0;
    if let Some(bg) = run.bg {
        paint::quad(canvas.scene, [x, y, width, cell.1], theme::rgb(bg), 0.0);
    }
    let spec = TextSpec {
        face: if run.symbol { Face::Symbol } else { Face::Mono },
        size: MONO_SIZE,
        bold: run.bold,
        italic: run.italic,
    };
    let height = canvas.painter.measure(&run.text, spec).height;
    let text_y = y + (cell.1 - height) / 2.0;
    let fg = theme::rgb(run.fg);
    canvas
        .painter
        .text(canvas.scene, &run.text, spec, (x, text_y), fg);
    if run.underline {
        paint::quad(canvas.scene, [x, y + cell.1 - 2.0, width, 1.0], fg, 0.0);
    }
}

/// Selection spans, drawn over the glyphs so they read on any cell background.
fn draw_selection(canvas: &mut Canvas<'_>, grid: [f32; 4], view: &PaneView, cell: (f32, f32)) {
    let fill = canvas.theme.colors.accent.with_alpha(SELECTION_ALPHA);
    for &(row, col, cols) in &view.selection {
        let (x, y) = cell_origin(grid, cell, row, col);
        canvas.fill([x, y, f32::from(cols) * cell.0, cell.1], fill, 0.0);
    }
}

/// Caret at the view's caret cell, in the variant the blink phase and focus chose.
fn draw_caret(canvas: &mut Canvas<'_>, grid: [f32; 4], view: &PaneView, cell: (f32, f32)) {
    let colors = canvas.theme.colors;
    let (x, y) = cell_origin(grid, cell, view.caret_cell.row, view.caret_cell.col);
    let bar = [x, y, BAR_W, cell.1];
    match view.caret {
        Caret::Hidden => {}
        Caret::Solid => canvas.fill(bar, colors.accent, 0.0),
        Caret::Off => canvas.fill(bar, colors.accent.with_alpha(CARET_DIM_ALPHA), 0.0),
        Caret::Unfocused => {
            let edge = canvas.color(colors.accent.with_alpha(CARET_RING_ALPHA));
            let cell_rect = [x, y, cell.0, cell.1];
            let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
            paint::framed(canvas.scene, cell_rect, clear, 0.0, (1.0, edge));
        }
    }
}

/// IME composition at the caret cell, underlined in the accent colour. Only the focused
/// pane receives composition.
fn draw_preedit(
    canvas: &mut Canvas<'_>,
    grid: [f32; 4],
    view: &PaneView,
    cell: (f32, f32),
    text: &str,
) {
    let spec = TextSpec::mono(MONO_SIZE);
    let (x, y) = cell_origin(grid, cell, view.caret_cell.row, view.caret_cell.col);
    let metrics = canvas.painter.measure(text, spec);
    let ink = canvas.color(canvas.theme.colors.foreground);
    let accent = canvas.color(canvas.theme.colors.accent);
    let text_y = y + (cell.1 - metrics.height) / 2.0;
    canvas
        .painter
        .text(canvas.scene, text, spec, (x, text_y), ink);
    paint::quad(
        canvas.scene,
        [x, y + cell.1 - 2.0, metrics.width, 1.0],
        accent,
        0.0,
    );
}

#[cfg(test)]
mod tests {
    use super::super::canvas::{Hit, Pointer};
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
        panes(&frame, CELL, true, None)
            .into_iter()
            .find(|view| view.focused)
            .expect("sample frame has a focused pane")
    }

    fn painted(view: &PaneView, origin: (f32, f32), preedit: Option<&str>) -> (Scene, Vec<Hit>) {
        let mut scene = Scene::new();
        let mut painter = Painter::new(Fonts::platform(false));
        painter.begin_frame(1.0);
        let theme = theme::theme();
        let hits = {
            let mut canvas = Canvas {
                scene: &mut scene,
                painter: &mut painter,
                theme: &theme,
                pointer: Pointer::default(),
                zh: false,
                hits: Vec::new(),
            };
            pane(&mut canvas, origin, view, CELL, preedit);
            canvas.hits
        };
        (scene, hits)
    }

    fn quad_count(scene: &Scene) -> usize {
        scene
            .commands()
            .iter()
            .filter(|cmd| matches!(cmd, DrawCommand::Quad(_)))
            .count()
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
        }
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
        assert_eq!(hits.len(), 2, "{hits:?}");
        let frame = [
            view.frame[0] + ORIGIN.0,
            view.frame[1] + ORIGIN.1,
            view.frame[2],
            view.frame[3],
        ];
        assert_eq!(hits[0].action, UiAction::FocusPane(view.pane_id));
        assert_eq!(hits[0].rect, frame);
        assert_eq!(hits[1].action, UiAction::PaneBody(view.pane_id));
        assert_eq!(hits[1].rect, body_rect(frame, &view, CELL));
        assert!(scene.validate().is_ok(), "{:?}", scene.validate());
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
            none.commands().len() + 2,
            "text and underline"
        );
        assert_eq!(
            other.commands().len(),
            other_none.commands().len(),
            "unfocused panes ignore IME"
        );
        assert!(composing.validate().is_ok());
    }
}
