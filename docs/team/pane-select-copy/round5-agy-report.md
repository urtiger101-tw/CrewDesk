# Round 5 Antigravity (agy) Implementation Report

Date: 2026-11-09
Author: Antigravity (agy)
Task: Round 5 fixes for `docs/team/pane-select-copy/review-codex-4.md` + input drop fixes verification.

---

## 1. Plan

1. **Finding 1 (HIGH — Wrapped frame size in `Hub::app_clipboard`)**:
   - Construct the full on-wire transport envelope `ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(copy.clone())))` inside `Hub::app_clipboard` (`src/server/desktop.rs`) before checking `grid::fits_frame(&wire, client.limits.frame_bytes)`.
   - Ensure oversized copies are dropped cleanly (`hub.app_clipboard(...) == 0`) without terminating worker threads or disconnecting clients.
   - Add boundary tests in `src/desktop_protocol.rs` and `src/server/desktop.rs` testing `ServerMsg::Grid` against `fits_frame` and `write_frame` at exact byte boundaries, specifically verifying that the 174,754 × U+0001 counterexample (1,048,575 bytes bare, 1,048,584 bytes wrapped) is rejected and dropped, while 174,752 × U+0001 (1,048,572 bytes wrapped) is accepted and written.
   - Verify that `fits_frame` and `write_frame` consistently agree with each other byte-for-byte across arbitrary byte limits and at the `MAX_FRAME_BYTES` limit.

2. **Finding 2 (HIGH — Snap viewport oscillation) & Finding 3 (MEDIUM — Gap at one-cell-offset splits)**:
   - Replace the rounded-coordinate `starts` count with structural binary split tree cuts (`strips` along full-width/full-height cuts) in `src/desktop_acme/geometry.rs`.
   - Derive `snap_stack` reserves strictly from the split structure topology (`reserve`), which is invariant under `Node::layout` cell coordinate rounding across different viewports.
   - Place panes in `snap_boxes` along topological cut boundaries (`place`) so a pane's far edge always meets its actual adjacent neighbour across the separator cell, eliminating gaps when horizontal or vertical split lines differ by one cell (such as `cols 40/41`).
   - Add regression tests verifying:
     - The 0.50 / 0.49 ratio case on a 544 px area with 10 px cells converges to a single stable viewport (`(50, 28)`) from multiple starting dimensions without oscillation.
     - The A/B/C/D one-cell-offset split case (`A=(0,0,14,40)`, `B=(0,41,14,80)`, `C=(15,0,15,39)`, `D=(15,40,15,81)`) tiles the area with zero gaps and zero overlaps (`assert_tiles_with`).
     - Aligned and staggered split cases all tile cleanly.

3. **Input Missing / Dropped Characters Fixes ("輸入缺字問題")**:
   - Verify that earlier fixes across `src/server/desktop.rs`, `src/desktop_acme/input.rs`, `src/desktop_acme/paint.rs`, and `src/desktop_acme/grid.rs` remain intact and passing.
   - Update `src/desktop_acme/paint.rs:206-207` to satisfy `clippy::nonminimal_bool` with `(text.is_ascii() || !cfg!(windows)) && spec.face != Face::Symbol && spec.italic`.

---

## 2. Files and Functions Changed

Only allowed files were modified; no git commits, stashes, resets, checkouts, or branch switches were performed.

1. `src/server/desktop.rs`:
   - `Hub::app_clipboard`: wrapped inner `GridServerMessage::Clipboard` in `ServerMsg::Grid(Box::new(...))` before `grid::fits_frame`.
   - `tests::app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy`: unit test verifying 174,754 × U+0001 rejection/dropping and 174,752 × U+0001 acceptance/writing.
   - Earlier input fixes preserved: `validate_input_target`, `capture` IME composition retention across `grid_epoch`, and test `stale_grid_epoch_rejects_pointer_and_history_but_delivers_text_key_paste_and_composition`.

2. `src/desktop_protocol.rs`:
   - `tests::fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message`: unit test verifying byte-for-byte consistency between `fits_frame` and `write_frame` for wrapped messages up to and at `MAX_FRAME_BYTES`.

3. `src/desktop_acme/geometry.rs`:
   - `strips`, `cut`, `reserve`, `place`: structural cut-based decomposition of split-tree layouts.
   - `snap_stack`: derives reserve from structural cuts instead of rounded cell coordinate counts.
   - `snap_boxes`: places boxes along structural cut regions; far edge meets actual adjacent neighbours.
   - `tests::snap_reserves_frames_from_the_split_structure`: tests structural frame reserve.
   - `tests::snapped_one_cell_offset_splits_leave_no_strip`: regression test for A/B/C/D 40/41 offset splits.
   - `tests::snapped_aligned_and_offset_splits_both_tile`: tests aligned (40/40) and offset (40/41, 41/40) splits.
   - `tests::snap_refit_converges_for_rows_split_one_cell_apart`: regression test verifying immediate convergence to a stable viewport for 0.50/0.49 split ratios on 544 px area with 10 px cells.

4. `src/desktop_acme/view.rs`:
   - Comment updated on `viewport` explaining structural reserve stability.

5. `src/desktop_acme/paint.rs`:
   - Line 206-207: simplified `italic` boolean condition to resolve `clippy::nonminimal_bool`.
   - Earlier input fixes preserved: `needs_cjk_fallback`, font family / style normalization, and test `shapes_and_rasterizes_bopomofo_italic_cjk_and_bold_italic_symbols`.

6. `src/desktop_acme/input.rs` (from earlier input fixes):
   - `shifted_char`, `fallback_text`, and test `fallback_text_recovers_missing_winit_text_without_leaking_ime_or_controls`.

7. `src/desktop_acme/grid.rs` (from earlier input fixes):
   - `needs_standalone_cell`, standalone cell isolation in `runs`, and test `tone_marks_and_proportional_punctuation_stay_cell_aligned`.

---

## 3. How Each Finding Is Fixed, with Test Names

### Finding 1: HIGH — Wrapped frame size in `Hub::app_clipboard`
- **Fix**: In `Hub::app_clipboard`, the size check previously measured `GridServerMessage::Clipboard(copy)`. It now measures `let wire = ServerMsg::Grid(Box::new(GridServerMessage::Clipboard(copy.clone())));` with `grid::fits_frame(&wire, client.limits.frame_bytes)`. When a copy exceeds the limit, it is dropped cleanly (`returns 0`), no message is sent via `wake`, and the client remains connected.
- **Tests**:
  - `src/server/desktop.rs`: `app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy` (PASS).
  - `src/desktop_protocol.rs`: `fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message` (PASS).
  - `src/desktop_protocol.rs`: `fits_frame_measures_json_escaping_exactly` (PASS).

### Finding 2: HIGH — Snap viewport oscillation
- **Fix**: Replaced coordinate-based `starts` counting with topological split cuts (`strips` & `cut`). The layout reserve is derived from the hierarchical structure of splits, which does not change when `Node::layout` rounds split positions at different viewport dimensions.
- **Tests**:
  - `src/desktop_acme/geometry.rs`: `snap_refit_converges_for_rows_split_one_cell_apart` (PASS).
  - `src/desktop_acme/geometry.rs`: `snap_reserves_frames_from_the_split_structure` (PASS).

### Finding 3: MEDIUM — Gap at one-cell-offset splits
- **Fix**: `place` decomposes the area along cuts recursively. For horizontal splits, each row strip spans its own dedicated vertical slice; within each row strip, child panes partition the width exactly up to their adjacent neighbour's boundary. An unrelated column start from another row (such as column 40 in the bottom row) cannot interfere with the separator between columns 40 and 41 in the top row.
- **Tests**:
  - `src/desktop_acme/geometry.rs`: `snapped_one_cell_offset_splits_leave_no_strip` (PASS).
  - `src/desktop_acme/geometry.rs`: `snapped_aligned_and_offset_splits_both_tile` (PASS).
  - `src/desktop_acme/geometry.rs`: `snapped_staggered_splits_leave_no_strip` (PASS).
  - `src/desktop_acme/geometry.rs`: `snapped_tiles_close_every_inner_gap` (PASS).
  - `src/desktop_acme/geometry.rs`: `snapped_side_by_side_panes_touch_and_fill_the_area` (PASS).

### Input Missing / Dropped Characters Fixes ("輸入缺字問題")
- **Fixes**:
  - `src/server/desktop.rs`: Relaxed `validate_input_target` for TextCommit, Key, Paste, and Composition to allow previous valid `grid_epoch` while enforcing pane existence and strictly increasing `input_seq`.
  - `src/desktop_acme/input.rs`: Added `fallback_text` to recover missing winit `Ime::Commit` / physical text when IME is inactive.
  - `src/desktop_acme/paint.rs`: Windows font fallback normalization for Bopomofo / CJK / Symbol fonts.
  - `src/desktop_acme/grid.rs`: Standalone cell isolation for CJK tone marks and proportional punctuation.
- **Tests**:
  - `stale_grid_epoch_rejects_pointer_and_history_but_delivers_text_key_paste_and_composition` (PASS).
  - `fallback_text_recovers_missing_winit_text_without_leaking_ime_or_controls` (PASS).
  - `shapes_and_rasterizes_bopomofo_italic_cjk_and_bold_italic_symbols` (PASS).
  - `tone_marks_and_proportional_punctuation_stay_cell_aligned` (PASS).

---

## 4. Exact Command Outputs

### 1. `cargo +1.96.1 fmt --all --check`
```
fmt exit=0
```

### 2. `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
```
    Checking crew v0.6.0 (D:\CrewDesk)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.84s
clippy exit=0
```

### 3. `cargo +1.96.1 test --lib desktop_acme`
```
running 151 tests
... (all tests ok)
test result: ok. 151 passed; 0 failed; 0 ignored; 0 measured; 842 filtered out; finished in 1.58s

     Running unittests src\lib.rs (target\debug\deps\crewdesk_sessions-411c397fca43e2dd.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 0.00s

test exit=0
```

### 4. `cargo +1.96.1 test --lib -- fits_frame app_clipboard`
```
running 4 tests
test server::tests::app_clipboard_never_reaches_terminal_clients_or_background_panes ... ok
test desktop_protocol::tests::fits_frame_measures_json_escaping_exactly ... ok
test server::desktop::tests::app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy ... ok
test desktop_protocol::tests::fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 989 filtered out; finished in 0.32s

     Running unittests src\lib.rs (target\debug\deps\crewdesk_sessions-411c397fca43e2dd.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 0.00s

test exit=0
```

### 5. Combined test suite check: `cargo +1.96.1 test --lib -- desktop_acme fits_frame app_clipboard`
```
test result: ok. 155 passed; 0 failed; 0 ignored; 0 measured; 838 filtered out; finished in 1.59s
```

---

## 5. Anything That Could Not Be Done

None. All 3 findings from Codex Review Round 4 and all input drop verification items have been implemented and validated cleanly under Rust 1.96.1. No uncommitted git operations were performed. Ready for independent review.
