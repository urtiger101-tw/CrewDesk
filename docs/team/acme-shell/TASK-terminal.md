# Task: `src/desktop_acme/terminal.rs` (owner: worker B)

Create `src/desktop_acme/terminal.rs` (the lead already declared `mod terminal;`). Read
`BRIEF.md`. Visual reference: `ui/components/pane-frame.slint`,
`ui/components/terminal-view.slint`.

## API (implement exactly)

```rust
/// Grid rect inside a pane frame (window coords): x + 8, y + 30, width cols*cell_w,
/// height rows*cell_h. The insets must equal geometry::PAD_X / 2 and PAD_Y - 6.
pub fn body_rect(frame: [f32; 4], view: &PaneView, cell: (f32, f32)) -> [f32; 4];
/// Cell under `point` (window coords) for a body rect, as (row, col) i32, NOT clamped
/// (the controller clamps). Uses floor, so points above/left give negative values.
pub fn cell_at(body: [f32; 4], cell: (f32, f32), point: (f32, f32)) -> (i32, i32);
/// IME candidate rect for the caret cell: [x, y, cell_w, cell_h] in window coords.
pub fn caret_rect(body: [f32; 4], view: &PaneView, cell: (f32, f32)) -> [f32; 4];
/// Draw one pane whose frame is `view.frame` offset by `origin` (pane-area top-left).
/// Registers exactly one `UiAction::PaneBody(view.pane_id)` hit over the whole frame.
/// `preedit` is IME composition for the focused pane: draw it at the caret, underlined.
pub fn pane(canvas: &mut Canvas<'_>, origin: (f32, f32), view: &PaneView,
            cell: (f32, f32), preedit: Option<&str>);
```

Drawing order (match the Slint files):
1. Focus glow when focused: a framed quad 2px outside the frame, transparent fill,
   edge = `ring` with alpha 0.5 (`warning` when state is Blocked).
2. Frame panel: `surface` fill, radius md, edge = `ring` when focused, else `border`.
3. Header strip 26 high: `secondary` fill (alpha 0.75 when unfocused), title (UI bold 12,
   elided, left pad 10), "◎" in accent (Face::Symbol) when autofocus, state chip on the
   right (`canvas.chip_width/chip`, `theme::state_color`, label = `view::state_name`).
4. Body background `theme::terminal_bg` (radius sm) at x+4, y+28, w-8, h-26-6.
5. push_clip(grid rect from body_rect). For each `Run`: bg quad if `run.bg` is Some
   (`theme::rgb`); text at (col*cw, row*ch) relative to the grid origin with
   `TextSpec { face: Mono, or Symbol when run.symbol, size: MONO_SIZE, bold, italic }`,
   vertically centred in the cell (use `painter.measure` height); underline: 1px quad at
   cell bottom - 2 in the run fg.
6. Selection spans `(row, col, cols)`: `accent` with alpha 0.35, drawn over glyphs.
7. Caret (`super::caret::Caret`) at `view.caret_cell`: Solid = 2px bar accent; Off = 2px
   bar accent alpha 0.25; Unfocused = cell-sized framed quad, transparent fill, edge
   accent alpha 0.45; Hidden = nothing.
8. Preedit (Some and non-empty, focused pane only): text at the caret cell in foreground,
   1px accent underline under its measured width. Then pop_clip.

## Tests (`#[cfg(test)] mod tests`)

Use `super::super::snapshot::sample_frame()` and `super::super::view::panes(..)` for real
`PaneView`s; build a `Canvas` like `canvas.rs` tests. Cover: body_rect insets match
PAD_X/PAD_Y; cell_at round-trips the centre of (row 3, col 5) and gives negative and
out-of-grid values outside; caret_rect sits at caret_cell; pane() registers exactly one
PaneBody hit and the scene validates (balanced clips); a run with bg adds a quad; a
Hidden caret emits fewer commands than Solid; preedit adds commands.
