# Round 6 Antigravity (agy) Implementation Report

Date: 2026-11-09
Author: Antigravity (agy)
Task: Round 6 fix for snap viewport convergence (`docs/team/pane-select-copy/review-codex-5.md` Finding 1).

---

## 1. The Rule Chosen and Why It Converges

### The Problem in Round 5
In Round 5, `snap_stack` called `reserve(&drawn(rects))`, which used recursive full-width/full-height `cut` recovery on the rounded cell rectangles. In the six-pane tree `H(0.49, V(0.33, p1, V(0.50, p2, p3)), V(0.40, V(0.51, p4, p5), p6))`:
- At 27 rows, rounding exposed a full-width cut at row 10, splitting the panes into two horizontal bands, yielding `snap_stack = (2, 4)` -> refitting to 25 rows.
- At 25 rows, pane 2 moved to row 9 and overlapped pane 5 (rows 6..10), eliminating the full-width cut; `cut` then found the two vertical columns, yielding `snap_stack = (2, 3)` -> refitting back to 27 rows.
- This caused a continuous `(99, 27) <-> (99, 25)` oscillation.

### The Rule Implemented
We implemented the rule specified in `docs/team/pane-select-copy/round6-agy-brief.md`:
1. **Viewport reserve does not change with snap mode**:
   - `snap_stack(rects)` returns `geometry::deepest(rects)`, exactly matching plain mode.
   - Consequently, turning snap mode on or off in the GUI never resizes the PTYs (`viewport` produces the identical grid dimensions regardless of `snap`).
2. **Placement with per-axis fallback**:
   - `snap_boxes` computes candidate snapped placements using recursive split placement (`place`).
   - For each axis (horizontal X and vertical Y), it verifies whether all candidate boxes fit strictly inside the area (`b[0] + b[2] <= area.0 - GAP/2`, `b[1] + b[3] <= area.1 - GAP/2`) and satisfy minimum cell extents (`b[2] >= cols * cell.0 + PAD_X`, `b[3] >= rows * cell.1 + PAD_Y`).
   - If the snapped placement fits on an axis, that axis uses the snapped coordinates (gap-free tiling, aligned with adjacent separator lines).
   - If the snapped placement would overflow on an axis, that axis falls back to the plain (unsnapped) boxes (`pane_box`), which are mathematically guaranteed to fit because `fit` reserved `deepest` frames for that axis.

### Why This Rule Cannot Cycle
- The PTY viewport is derived solely from `geometry::deepest(&rects)`.
- `deepest(&rects)` is a monotonic function of topological pane overlap chains (`lanes`). On any stationary window and fixed split tree, `deepest(&rects)` does not oscillate between different values; feeding successive layouts back into `fit` reaches a fixed point within 1 to 2 iterations and remains stationary forever.
- Since snap mode uses the same `deepest` reserve as plain mode, no feedback loop between snapping and viewport sizing exists.

---

## 2. Files and Functions Changed

Only the authorized files were edited; no git commands (`add`, `commit`, `stash`, `checkout`, `switch`, `reset`) were executed.

1. `src/desktop_acme/geometry.rs`:
   - `snap_stack`: simplified to return `deepest(rects)` directly.
   - `snap_boxes`: added per-axis boundary and minimum extent verification (`fit_x`, `fit_y`), falling back to plain `pane_box` coordinates independently for any axis that overflows.
   - `tests::snap_reserves_frames_match_deepest`: updated to test `snap_stack == deepest`.
   - `tests::snap_refit_converges_for_six_pane_tree`: new feedback regression test using the review's six-pane tree, verifying immediate convergence to a fixed point from multiple starting sizes (`(99, 27)`, `(99, 25)`, `(80, 24)`, `(120, 40)`, `(50, 15)`).

2. `src/desktop_acme/view.rs`:
   - Updated doc comments on `viewport` reflecting the unified, stable `deepest` reserve.

---

## 3. Test Names

### Newly Added / Updated Tests in `desktop_acme::geometry::tests`:
- `snap_refit_converges_for_six_pane_tree` (PASS): Verifies the six-pane tree reaches a fixed point within 3 iterations (reaching `(96, 27)`) and stays there across all starting dimensions.
- `snap_reserves_frames_match_deepest` (PASS): Verifies `snap_stack` equals `deepest`.

### Preserved Existing Tests in `desktop_acme::geometry::tests` (All PASS):
- `snap_refit_converges_for_rows_split_one_cell_apart`
- `snapped_one_cell_offset_splits_leave_no_strip`
- `snapped_aligned_and_offset_splits_both_tile`
- `snapped_staggered_splits_leave_no_strip`
- `snapped_side_by_side_panes_touch_and_fill_the_area`
- `snapped_tiles_close_every_inner_gap`
- `a_single_pane_fills_the_area_without_clipping`
- `every_pane_body_is_at_least_its_cell_grid`
- `lane_offsets_follow_the_layout`
- `side_by_side_panes_do_not_clip_the_right_column`
- `the_fit_accounts_for_every_stacked_frame`
- `the_old_formula_cut_the_bottom_off_a_split_layout`
- `a_tiny_area_still_reports_the_daemon_minimum`

### Preserved Clipboard Tests from Round 5 (All PASS):
- `desktop_protocol::tests::fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message`
- `desktop_protocol::tests::fits_frame_measures_json_escaping_exactly`
- `server::desktop::tests::app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy`
- `server::tests::app_clipboard_never_reaches_terminal_clients_or_background_panes`

---

## 4. Exact Command Outputs

### 1. `cargo +1.96.1 fmt --all --check`
```
fmt exit=0
```

### 2. `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
```
    Checking crew v0.6.0 (D:\CrewDesk)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.58s
clippy exit=0
```

### 3. `cargo +1.96.1 test --lib desktop_acme`
```
    Finished `test` profile [unoptimized + debuginfo] target(s) in 10.93s
     Running unittests src\lib.rs (target\debug\deps\crew-9fc97fc008b0780f.exe)

running 152 tests
... (all 152 passed)
test result: ok. 152 passed; 0 failed; 0 ignored; 0 measured; 842 filtered out; finished in 1.54s

     Running unittests src\lib.rs (target\debug\deps\crewdesk_sessions-411c397fca43e2dd.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 0.00s

test exit=0
```

---

## 5. Tests Adjusted and Why

- `snap_reserves_frames_from_the_split_structure` -> renamed to `snap_reserves_frames_match_deepest`.
  - **Why**: Under the new rule, `snap_stack` now returns `deepest(rects)` directly so that viewport sizing is completely independent of snap mode. In the staggered layout `[rect(1, 0, 0, 14, 60), rect(2, 15, 0, 15, 60), rect(3, 0, 61, 9, 60), rect(4, 10, 61, 20, 60)]`, `deepest` is `(3, 2)` (pane 4 overlaps both pane 1 and pane 2 to its left). The test previously asserted `snap_stack == (2, 2)`; it now asserts `snap_stack == (3, 2)` matching `deepest`.
