//! Pane frames and terminal grids. See docs/team/acme-shell/TASK-terminal.md.
//! Paints one pane (glow, glass frame, metal header, terminal body with its cell runs,
//! selection, caret and IME preedit) and maps window pixels back to grid cells.
use super::canvas::{Canvas, SMALL_SIZE, TINY_SIZE, UI_SIZE, UiAction};
use super::caret::Caret;
use super::geometry::{PAD_X, PAD_Y};
use super::grid::Run;
use super::paint::{self, Face, TextSpec};
use super::theme;
use super::view::{self, PaneDrag, PaneView};
use crate::desktop_protocol::PaneState;
use acme_core::Color;

#[path = "terminal_glyphs.rs"]
pub(super) mod glyphs;

/// Header strip height (`pane-frame.slint`: `header: 26px`).
const HEADER_H: f32 = 26.0;
/// Space between header items and the frame edge (`spacing: 6px`).
const STRIP_GAP: f32 = 6.0;
/// Left pad of the title (`padding-left: 10px`).
const TITLE_PAD: f32 = 10.0;
/// Pane number badge height and horizontal padding.
const BADGE_H: f32 = 18.0;
const BADGE_PAD_X: f32 = 6.0;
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
/// Header close button: a square at the right end of the header, centred vertically.
const CLOSE_SIZE: f32 = 18.0;
const CLOSE_GLYPH: &str = "×";
/// Drag visuals: a dragged source is dimmed under `background`; a drop target gets an
/// `accent` tint and outline.
const SOURCE_DIM_ALPHA: f32 = 0.45;
const SOURCE_EDGE_ALPHA: f32 = 0.6;
const TARGET_FILL_ALPHA: f32 = 0.12;
const TARGET_EDGE_W: f32 = 2.0;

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
/// Registers `UiAction::FocusPane` over the whole frame, then `UiAction::ClosePane` over the
/// header's close button (topmost of the header), then `UiAction::PaneBody` over the
/// terminal grid only, so header and border clicks never reach the PTY as cells.
/// `preedit` is IME composition for the focused pane: draw it at the caret, underlined.
/// The drag-to-move overlay is drawn last so it covers the whole frame.
pub fn pane(
    canvas: &mut Canvas<'_>,
    origin: (f32, f32),
    view: &PaneView,
    cell: (f32, f32),
    preedit: Option<Preedit<'_>>,
) {
    let frame = window_rect(view.frame, origin);
    canvas.hit(frame, UiAction::FocusPane(view.pane_id));
    canvas.hit(close_rect(frame), UiAction::ClosePane(view.pane_id));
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
    if let Some(p) = preedit.filter(|p| view.focused && !p.text.is_empty()) {
        draw_preedit(canvas, grid, view, cell, p);
    }
    paint::pop_clip(canvas.scene);
    let track = [frame[0] + frame[2] - 8.0, grid[1], 7.0, grid[3]];
    let bar = Scrollbar::new(track, view.rows, view.history_rows, view.history_offset);
    canvas.hit(track, UiAction::PaneScrollbar(view.pane_id));
    canvas.fill(track, canvas.theme.colors.surface_elevated, 3.0);
    let color = if view.history_rows == 0 {
        canvas.theme.colors.border
    } else if canvas.hovered(track) {
        canvas.theme.colors.accent
    } else {
        canvas.theme.colors.muted_foreground
    };
    canvas.fill(bar.thumb, color, 3.0);
    draw_drag(canvas, frame, view);
}

/// Shared geometry for painting, track clicks and captured thumb drags.
#[derive(Clone, Copy, Debug)]
pub(super) struct Scrollbar {
    pub track: [f32; 4],
    pub thumb: [f32; 4],
    pub max: u32,
}

impl Scrollbar {
    pub fn new(track: [f32; 4], rows: u16, max: u32, offset: u32) -> Self {
        let visible = f32::from(rows.max(1));
        let height = (track[3] * visible / (visible + max as f32))
            .max(24.0_f32.min(track[3] / 2.0))
            .min(track[3]);
        let fraction = if max == 0 {
            0.0
        } else {
            1.0 - offset.min(max) as f32 / max as f32
        };
        Self {
            track,
            thumb: [
                track[0],
                track[1] + fraction * (track[3] - height),
                track[2],
                height,
            ],
            max,
        }
    }

    pub fn offset_at(self, y: f32, grab: f32) -> u32 {
        let travel = self.track[3] - self.thumb[3];
        if travel <= 0.0 {
            return 0;
        }
        ((1.0 - ((y - grab - self.track[1]) / travel).clamp(0.0, 1.0)) * self.max as f32).round()
            as u32
    }
}

fn window_rect([x, y, w, h]: [f32; 4], (ox, oy): (f32, f32)) -> [f32; 4] {
    [x + ox, y + oy, w, h]
}

/// Close button box: a square at the right end of the header band, inside the frame.
fn close_rect([x, y, w, _]: [f32; 4]) -> [f32; 4] {
    [
        x + w - STRIP_GAP - CLOSE_SIZE,
        y + (HEADER_H - CLOSE_SIZE) / 2.0,
        CLOSE_SIZE,
        CLOSE_SIZE,
    ]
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
    let edge = canvas.color(edge.with_alpha(0.16));
    let radius = canvas.theme.radii.md + if view.snapped { 0.0 } else { GLOW_OUTSET };
    let [x, y, w, h] = frame;
    let outset = [
        x - GLOW_OUTSET,
        y - GLOW_OUTSET,
        w + 2.0 * GLOW_OUTSET,
        h + 2.0 * GLOW_OUTSET,
    ];
    let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
    paint::framed(canvas.scene, outset, clear, radius, (0.5, edge));
}

/// Glass frame: `surface` fill, `ring` edge when focused, `border` otherwise.
fn draw_frame(canvas: &mut Canvas<'_>, frame: [f32; 4], view: &PaneView) {
    let colors = canvas.theme.colors;
    let edge = if view.focused {
        colors.ring.with_alpha(0.45)
    } else {
        colors.border
    };
    paint::framed(
        canvas.scene,
        frame,
        canvas.color(colors.surface),
        canvas.theme.radii.md,
        (if view.focused { 0.75 } else { 1.0 }, canvas.color(edge)),
    );
}

/// Compact header: pane ID, title, autofocus marker, state glyph and close button.
/// Hovering the state shows its label within the header, without changing grid geometry.
fn draw_header(canvas: &mut Canvas<'_>, frame: [f32; 4], view: &PaneView) {
    let colors = canvas.theme.colors;
    let radius = canvas.theme.radii.md;
    let [x, y, w, _] = frame;
    canvas.fill(
        [x, y, w, HEADER_H],
        if view.focused {
            colors.surface_elevated
        } else {
            colors.surface
        },
        radius,
    );

    let state_x = close_rect(frame)[0] - STRIP_GAP - 18.0;
    let state_rect = [state_x, y + 3.0, 18.0, 20.0];
    let state_color = theme::state_color(canvas.theme, view.state);
    let mut right = state_x - STRIP_GAP;
    let title_x = draw_pane_badge(canvas, x + TITLE_PAD, y, view);
    if right >= title_x + 18.0 {
        // A distinct focus-only region lets Host repaint when the pointer enters
        // or leaves this glyph inside the otherwise shared pane-header hit.
        canvas.hit(state_rect, UiAction::FocusPane(view.pane_id));
        canvas.label_centered(
            state_rect,
            theme::state_glyph(view.state),
            TextSpec {
                face: Face::Symbol,
                ..TextSpec::ui(SMALL_SIZE)
            },
            state_color,
        );
        if canvas.hovered(state_rect) {
            let text = if canvas.zh {
                match view.state {
                    PaneState::Working => "工作中",
                    PaneState::Blocked => "等待你",
                    PaneState::Done => "已完成",
                    PaneState::Idle => "閒置",
                    PaneState::Unknown => "未知",
                }
            } else {
                view::state_name(view.state)
            };
            let width = canvas
                .painter
                .measure(text, TextSpec::ui(TINY_SIZE + 1.0))
                .width
                + 12.0;
            let tip = [
                (state_x - width - STRIP_GAP).max(title_x),
                y + 3.0,
                width.min((state_x - title_x).max(0.0)),
                20.0,
            ];
            canvas.panel(tip, colors.surface_overlay, colors.border, radius);
            canvas.label_centered(tip, text, TextSpec::ui(TINY_SIZE + 1.0), colors.foreground);
            right = tip[0] - STRIP_GAP;
        }
    }
    if view.autofocus {
        right = draw_autofocus_marker(canvas, y, right);
    }
    let title_rect = [title_x, y, (right - title_x).max(0.0), HEADER_H];
    canvas.label(
        title_rect,
        &view.title,
        TextSpec::ui(SMALL_SIZE).bold(),
        colors.foreground,
    );
    draw_close(canvas, frame);
}

/// The pane's number badge (`p2`), the same id `crewdesk-cli pane …` takes, so a person
/// can name a pane to an agent and an agent can name it back. Returns the title's left edge.
fn draw_pane_badge(canvas: &mut Canvas<'_>, x: f32, y: f32, view: &PaneView) -> f32 {
    let colors = canvas.theme.colors;
    let text = pane_label(view.pane_id);
    let spec = TextSpec::ui(TINY_SIZE + 1.0).bold();
    let w = canvas.painter.measure(&text, spec).width + 2.0 * BADGE_PAD_X;
    let rect = [x, y + (HEADER_H - BADGE_H) / 2.0, w, BADGE_H];
    let (fill, edge, ink) = if view.focused {
        (
            colors.accent.with_alpha(0.22),
            colors.accent,
            colors.foreground,
        )
    } else {
        (colors.muted, colors.border, colors.muted_foreground)
    };
    canvas.panel(rect, fill, edge, canvas.theme.radii.sm);
    canvas.label_centered(rect, &text, spec, ink);
    x + w + STRIP_GAP
}

/// The automation id of a pane, as `crewdesk-cli pane list` prints it.
pub fn pane_label(pane_id: u64) -> String {
    format!("p{pane_id}")
}

/// The `×` close button. Hover fills it with `ghost_hover` and turns the glyph `danger`;
/// a press on it darkens the fill to `ghost_pressed`. The hit is registered by `pane`.
fn draw_close(canvas: &mut Canvas<'_>, frame: [f32; 4]) {
    let colors = canvas.theme.colors;
    let radius = canvas.theme.radii.sm;
    let rect = close_rect(frame);
    let hover = canvas.hovered(rect);
    if hover {
        let pressed = canvas.pointer.pressed;
        let fill = if pressed {
            colors.ghost_pressed
        } else {
            colors.ghost_hover
        };
        canvas.fill(rect, fill, radius);
    }
    let ink = if hover {
        colors.danger
    } else {
        colors.muted_foreground
    };
    canvas.label_centered(rect, CLOSE_GLYPH, TextSpec::ui(SMALL_SIZE), ink);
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
    // The far edges come from the next cell's origin, so a run ends exactly where its
    // neighbour starts (the same float expression, rounded the same way).
    let (right, bottom) = cell_origin(
        grid,
        cell,
        run.row.saturating_add(1),
        run.col.saturating_add(run.cols),
    );
    let width = right - x;
    if let Some(bg) = run.bg {
        // Snapped edges: neighbouring cell backgrounds share a pixel boundary exactly, so
        // no background line shows between them at fractional cell sizes or DPI scales.
        let rect = snapped_edges(canvas, [x, y, right, bottom]);
        paint::quad(canvas.scene, rect, theme::rgb(bg), 0.0);
    }
    let fg = theme::rgb(run.fg);
    if let Some(c) = glyphs::procedural_char(&run.text) {
        // Box drawing, blocks and braille fill the cell on whole device pixels.
        let scale = canvas.painter.scale;
        glyphs::draw(canvas.scene, c, [x, y, right, bottom], cell, scale, fg);
        if run.underline {
            let rect = underline_rect(canvas, x, y, width, cell);
            paint::quad(canvas.scene, rect, fg, 0.0);
        }
        return;
    }
    let face = if run.emoji {
        Face::Emoji
    } else if run.symbol {
        Face::Symbol
    } else if run.wide {
        Face::Cjk
    } else {
        Face::Mono
    };
    let spec = TextSpec {
        face,
        size: canvas.painter.mono_size,
        bold: run.bold,
        italic: run.italic,
    };
    let baseline = row_baseline(canvas, y, cell);
    // A lone glyph (wide CJK, a symbol, a fallback punctuation mark) is centred in its
    // cells rather than hugging their left edge. Joined runs keep their left edge, so a
    // narrower fallback glyph inside one cannot shift the whole run off the column grid.
    let mut chars = run.text.chars();
    let lone = chars.next().is_some() && chars.next().is_none();
    let dx = if lone {
        let natural = canvas.painter.measure(&run.text, spec).width;
        ((width - natural) / 2.0).max(0.0)
    } else {
        0.0
    };
    canvas
        .painter
        .text_on_baseline(canvas.scene, &run.text, spec, (x + dx, baseline), fg);
    if run.underline {
        let rect = underline_rect(canvas, x, y, width, cell);
        paint::quad(canvas.scene, rect, fg, 0.0);
    }
}

/// `[left, top, right, bottom]` with each edge snapped to a device pixel, as `[x, y, w, h]`.
fn snapped_edges(canvas: &Canvas<'_>, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
    let p = &canvas.painter;
    let (l, t) = (p.snap(left), p.snap(top));
    [
        l,
        t,
        (p.snap(right) - l).max(0.0),
        (p.snap(bottom) - t).max(0.0),
    ]
}

/// A horizontal or vertical stroke `logical` thick, rounded to a whole number of physical
/// pixels (at least one), so it has the same thickness wherever it lands.
fn stroke(canvas: &Canvas<'_>, logical: f32) -> f32 {
    let scale = canvas.painter.scale;
    (logical * scale).round().max(1.0) / scale
}

/// Underline at the bottom of a cell row: snapped origin and a constant 1px-equivalent
/// thickness.
fn underline_rect(canvas: &Canvas<'_>, x: f32, y: f32, width: f32, cell: (f32, f32)) -> [f32; 4] {
    let [left, _, w, _] = canvas.painter.snap_rect([x, y, width, cell.1]);
    let top = canvas.painter.snap(y + cell.1 - 2.0);
    [left, top, w, stroke(canvas, 1.0)]
}

/// The baseline every run of a row shares: the regular mono face's own baseline, with
/// its line box centred in the cell. Using one baseline per row (instead of centring each
/// run by its own font's line height) keeps CJK and symbol fallbacks from bobbing up and
/// down against Latin text on the same line.
fn row_baseline(canvas: &mut Canvas<'_>, row_top: f32, cell: (f32, f32)) -> f32 {
    let mono = canvas
        .painter
        .measure("M", TextSpec::mono(canvas.painter.mono_size));
    row_top + (cell.1 - mono.height) / 2.0 + mono.baseline
}

/// Selection spans, drawn over the glyphs so they read on any cell background.
fn draw_selection(canvas: &mut Canvas<'_>, grid: [f32; 4], view: &PaneView, cell: (f32, f32)) {
    let fill = canvas.theme.colors.accent.with_alpha(SELECTION_ALPHA);
    for &(row, col, cols) in &view.selection {
        let (x, y) = cell_origin(grid, cell, row, col);
        let rect = canvas
            .painter
            .snap_rect([x, y, f32::from(cols) * cell.0, cell.1]);
        canvas.fill(rect, fill, 0.0);
    }
}

/// Caret at the view's caret cell, in the variant the blink phase and focus chose.
fn draw_caret(canvas: &mut Canvas<'_>, grid: [f32; 4], view: &PaneView, cell: (f32, f32)) {
    let colors = canvas.theme.colors;
    let (x, y) = cell_origin(grid, cell, view.caret_cell.row, view.caret_cell.col);
    let [left, top, _, height] = canvas.painter.snap_rect([x, y, BAR_W, cell.1]);
    let bar = [left, top, stroke(canvas, BAR_W), height];
    match view.caret {
        Caret::Hidden => {}
        Caret::Solid => canvas.fill(bar, colors.accent, 0.0),
        Caret::Off => canvas.fill(bar, colors.accent.with_alpha(CARET_DIM_ALPHA), 0.0),
        Caret::Unfocused => {
            let edge = canvas.color(colors.accent.with_alpha(CARET_RING_ALPHA));
            let cell_rect = canvas.painter.snap_rect([x, y, cell.0, cell.1]);
            let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
            paint::framed(canvas.scene, cell_rect, clear, 0.0, (1.0, edge));
        }
    }
}

/// IME composition for the focused pane: its text and the IME's cursor inside it, as a
/// byte range (`start == end` is an insertion point; a range is the segment being
/// converted, e.g. the Zhuyin character whose candidates are open).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preedit<'a> {
    pub text: &'a str,
    pub cursor: Option<(usize, usize)>,
}

impl Preedit<'_> {
    /// The cursor clamped to the text and to char boundaries, or `None`.
    fn cursor(&self) -> Option<(usize, usize)> {
        let (start, end) = self.cursor?;
        let fit = |i: usize| {
            let mut i = i.min(self.text.len());
            while !self.text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let (start, end) = (fit(start), fit(end));
        Some((start.min(end), start.max(end)))
    }
}

/// Width of `text[..end]` in the terminal font.
fn prefix_width(canvas: &mut Canvas<'_>, text: &str, end: usize) -> f32 {
    if end == 0 {
        return 0.0;
    }
    let spec = TextSpec::mono(canvas.painter.mono_size);
    canvas.painter.measure(&text[..end], spec).width
}

/// IME candidate rect: under the character the IME is converting (its cursor), so the
/// candidate list opens next to what is being chosen instead of at the start of the
/// composition. Without a cursor it is the caret cell.
pub fn ime_rect(
    canvas: &mut Canvas<'_>,
    body: [f32; 4],
    view: &PaneView,
    cell: (f32, f32),
    preedit: Option<Preedit<'_>>,
) -> [f32; 4] {
    let mut rect = caret_rect(body, view, cell);
    if let Some(p) = preedit.filter(|p| !p.text.is_empty()) {
        let at = p.cursor().map_or(0, |(start, _)| start);
        rect[0] += prefix_width(canvas, p.text, at);
    }
    rect
}

/// IME composition at the caret cell, on its own backdrop so terminal text under it does
/// not mix with it, underlined in the accent colour. The IME's cursor is shown: the
/// segment being converted is highlighted, an insertion point gets a caret bar. Only the
/// focused pane receives composition.
fn draw_preedit(
    canvas: &mut Canvas<'_>,
    grid: [f32; 4],
    view: &PaneView,
    cell: (f32, f32),
    preedit: Preedit<'_>,
) {
    let text = preedit.text;
    let spec = TextSpec::mono(canvas.painter.mono_size);
    let (x, y) = cell_origin(grid, cell, view.caret_cell.row, view.caret_cell.col);
    let metrics = canvas.painter.measure(text, spec);
    let colors = canvas.theme.colors;
    let backdrop = canvas.painter.snap_rect([x, y, metrics.width, cell.1]);
    canvas.fill(backdrop, theme::terminal_bg(canvas.theme), 0.0);
    let cursor = preedit.cursor();
    if let Some((start, end)) = cursor.filter(|(start, end)| start < end) {
        let left = x + prefix_width(canvas, text, start);
        let right = x + prefix_width(canvas, text, end);
        let rect = canvas.painter.snap_rect([left, y, right - left, cell.1]);
        canvas.fill(rect, colors.accent.with_alpha(SELECTION_ALPHA), 0.0);
    }
    let ink = canvas.color(colors.foreground);
    let accent = canvas.color(colors.accent);
    let baseline = row_baseline(canvas, y, cell);
    canvas
        .painter
        .text_on_baseline(canvas.scene, text, spec, (x, baseline), ink);
    let rect = underline_rect(canvas, x, y, metrics.width, cell);
    paint::quad(canvas.scene, rect, accent, 0.0);
    if let Some((at, _)) = cursor.filter(|(start, end)| start == end) {
        let left = x + prefix_width(canvas, text, at);
        let [left, top, _, height] = canvas.painter.snap_rect([left, y, BAR_W, cell.1]);
        let bar = [left, top, stroke(canvas, BAR_W), height];
        canvas.fill(bar, colors.accent, 0.0);
    }
}

/// Drag-to-move overlay over the whole frame: a source is dimmed with a ring edge, a target
/// gets an accent outline, tint and a "Move here" label.
fn draw_drag(canvas: &mut Canvas<'_>, frame: [f32; 4], view: &PaneView) {
    match view.drag {
        PaneDrag::None => {}
        PaneDrag::Source => draw_drag_source(canvas, frame),
        PaneDrag::Target => draw_drag_target(canvas, frame),
    }
}

fn draw_drag_source(canvas: &mut Canvas<'_>, frame: [f32; 4]) {
    let colors = canvas.theme.colors;
    let fill = canvas.color(colors.background.with_alpha(SOURCE_DIM_ALPHA));
    let edge = canvas.color(colors.ring.with_alpha(SOURCE_EDGE_ALPHA));
    let radius = canvas.theme.radii.md;
    paint::framed(canvas.scene, frame, fill, radius, (1.0, edge));
}

fn draw_drag_target(canvas: &mut Canvas<'_>, frame: [f32; 4]) {
    let colors = canvas.theme.colors;
    let fill = canvas.color(colors.accent.with_alpha(TARGET_FILL_ALPHA));
    let edge = canvas.color(colors.accent);
    let radius = canvas.theme.radii.md;
    paint::framed(canvas.scene, frame, fill, radius, (TARGET_EDGE_W, edge));
    let label = canvas.t("Move here", "移到這裡");
    canvas.label_centered(
        frame,
        label,
        TextSpec::ui(UI_SIZE).bold(),
        colors.foreground,
    );
}

#[cfg(test)]
mod tests {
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
        (scene, rect)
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
        (scene, hits)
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
}
