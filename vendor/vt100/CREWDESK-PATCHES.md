# CrewDesk patches to vt100 0.16.2

Upstream: `vt100` 0.16.2 (crates.io). The root `Cargo.toml` routes it through
`[patch.crates-io] vt100 = { path = "vendor/vt100" }`.

## How this list was produced

- Compared `vendor/vt100` with the upstream 0.16.2 copy in the cargo registry cache (`src/`,
  `Cargo.toml`, `Cargo.toml.orig`, `README.md`, `CHANGELOG.md`, `LICENSE`, `.cargo_vcs_info.json`).
- Line endings are not a difference. The git index stores LF; the Windows working tree is CRLF
  through checkout conversion (`git ls-files --eol` shows `i/lf w/crlf`).
- Not vendored, and not source: `Cargo.lock` and `.cargo-ok` (registry package and cache
  metadata).
- Whitespace-insensitive token diff used to separate behaviour changes from rustfmt-only
  reflow. Upstream was not built or run.

## Files identical to upstream

`Cargo.toml`, `Cargo.toml.orig`, `CHANGELOG.md`, `LICENSE`, `README.md`,
`.cargo_vcs_info.json`, `src/attrs.rs`, `src/callbacks.rs`, `src/cell.rs`, `src/lib.rs`,
`src/parser.rs`, `src/perform.rs`, `src/term.rs`.

## Changed files

### `src/row.rs`

Behaviour:
- `Row::resize` returns early when the length is unchanged. After a resize, if the cell that is
  now last is a wide glyph, it is cleared, because its continuation cell was cut off.

API:
- New `pub(crate) fn Row::clone_storage_bytes(&self) -> usize`.
- `Row::cells` changes from private to `pub(crate)`. Its return type becomes
  `impl DoubleEndedIterator<Item = &Cell> + ExactSizeIterator`.

Formatting only: rustfmt line wrapping and trailing commas in `write_contents` and the escape
diff helpers.

### `src/grid.rs`

Behaviour:
- `Grid::set_size(size)` becomes `Grid::set_size(size, reflow: bool)`. When `reflow` is true,
  the columns changed, and the new width is above 1, the new `Grid::reflow` runs. In that case the
  per-row column resize, column clamp and saved-cursor column clamp are skipped. With
  `reflow == false` the behaviour matches upstream.
- Main-grid height reduction (`reflow == true`, columns unchanged) runs the new
  `Grid::shrink_rows_into_history`: when the cursor would fall below the new last row, the rows
  above it scroll into history (as ConPTY does) instead of the rows under the cursor being cut.
- After a width reflow the viewport follows ConPTY/OpenConsole: the old top row's first cell stays
  on the top row, and the viewport moves down only until the active cursor is on the last row.
  ConPTY repaints its own viewport right after every resize, so any other choice makes that repaint
  overwrite rows at the history seam (lost lines) and later absolute cursor moves land on the
  wrong row.
- `Grid::col_wrap` no longer underflows when the wrapped row itself scrolls off the grid (a
  one-row screen). Upstream computes `prev_pos.row - scrolled` and panics. The fork sets the
  soft-wrap flag on the newest history row instead, so a later reflow rejoins the line; with a
  scroll region active or no history, the row is gone and nothing is marked.
- New private `Grid::reflow(&mut self, size: Size)` (starts at `src/grid.rs:120`). It treats the
  retained scrollback and the screen as one sequence, so a soft wrap may cross the history
  boundary. It re-wraps the logical lines to the new width and moves the existing cell values, so
  combining marks, attributes and wide continuations survive. Wide glyphs are handled at
  `src/grid.rs:214`.

API:
- New `pub(crate) fn Grid::clone_storage_bytes(&self) -> usize`.
- New `pub(crate) fn Grid::retained_scrollback_rows(&self) -> usize`.
- New `pub fn Grid::visible_rows_at(&self, offset: usize)`: the rows `visible_rows` yields with
  the scrollback offset at `offset`, clamped to the retained history like `set_scrollback`.
  `visible_rows` now delegates to it with the grid's own offset (same rows, no behaviour change).
- New `pub fn Grid::visible_row_at(&self, offset: usize, row: u16) -> Option<&Row>`: row `row` of
  `visible_rows_at(offset)`, by index instead of an iterator walk. Neither changes the offset.

Formatting only: trailing commas and rustfmt wrapping in the grid helpers.

### `src/screen.rs`

Behaviour:
- `Screen::text` drops a wide character when the grid is one column wide. Upstream computes
  `size.cols - width` and panics.
- `Screen::set_size` passes `reflow = true` to the main grid and `reflow = false` to the alternate
  grid. The alternate screen is never reflowed.
- `Screen::text` (around `src/screen.rs:687-703`) wraps a wide character that does not fit the
  last column when that cell is empty. Upstream wraps only when the last cell has contents or is a
  wide continuation (upstream `screen.rs` around line 741). The fork adds `|| width == 2`. The
  upstream comment, which describes tmux-compatible behaviour for this case, is replaced by a
  comment about keeping the soft wrap so a later resize can rejoin the line.

API:
- New `pub fn Screen::estimated_clone_bytes(&self) -> usize`, marked `#[must_use]`. It is a
  conservative heap estimate for cloning both grids, not an RSS measure.
- New `pub fn Screen::retained_scrollback_rows(&self) -> usize`.
- New `pub fn Screen::cell_at(&self, scrollback: usize, row: u16, col: u16) -> Option<&Cell>` and
  `pub fn Screen::row_wrapped_at(&self, scrollback: usize, row: u16) -> bool`, both
  `#[must_use]`: what `cell` and `row_wrapped` return with the scrollback position at
  `scrollback` (clamped), read in place without cloning the screen or moving its position. The
  native desktop export reads a scrolled view through these under the state lock, so the
  retained history is never copied and the TUI's own offset is untouched. Pure additions.

Formatting only: trailing commas and rustfmt wrapping in the mode and mouse helpers.

## Re-sync checklist

When upgrading vt100, re-apply every item above (the offset accessors are pure additions; the
`src/desktop_snapshot_budget.rs` test compares them with a scrolled clone). The reflow-on-resize behaviour and the
wide-character soft wrap change what a resize and a redraw produce. Recheck `Grid::reflow` and the
`Screen::text` wrap condition first. The one-row and one-column guards in `Grid::col_wrap` and
`Screen::text` keep a narrow pane from resetting its terminal; `src/desktop_reflow_tests.rs`
covers them.
