# Round 7 & 7b Antigravity (agy) Implementation Report

Date: 2026-11-09
Author: Antigravity (agy)
Task: Round 7 & 7b fixes for `review-codex-6.md` findings and supervisor acceptance findings: converging refit with layout-aware viewport growth and overlap-free snap fallback.

---

## 1. The Plan and Convergence Argument

### Problem Statement
1. **Finding 1 (HIGH — Stationary viewport oscillation from `review-codex-6.md`)**: In plain mode as well as snap mode on `main`, `deepest()` depends on rounded row and column overlaps (`lanes()`). In seven-pane layouts like `H(0.49, H(0.40, p1, V(0.20, H(0.33,p2,p3), H(0.25,p4,p5))), V(0.25,p6,p7))` at area `(967, 707)` and cell `(10, 18)`, changing rows changes the horizontal reserve and changing columns changes the vertical reserve, causing a 4-state loop `(87,34) -> (87,32) -> (83,32) -> (83,34) -> (87,34)`.
2. **Finding 2 (MEDIUM — Mixed-axis snap fallback overlaps panes from `review-codex-6.md`)**: In `geometry::snap_boxes`, falling back on Y to plain boxes while keeping snapped X coordinates caused frames to overlap (e.g., in `V(0.49, H(0.49,p1,V(0.67,p2,p3)), H(0.51,V(0.51,p4,p5),p6))` at area `(810, 788)`).
3. **Round 7b Supervisor Acceptance Finding (UX Regression on shrink-only rule)**: A purely monotonic shrink-only rule never grows the viewport when window area is unchanged. Consequently, closing a pane or switching to a tab with fewer panes left the remaining panes on the smaller grid, leaving a blank strip until the window was resized.

### Convergence Invariant and Rules Implemented

1. **Monotonic Viewport Refitting with Layout Key Tracking (`App::refit` / `next_viewport` / `tab_pane_key`)**:
   - `App` tracks `viewport_area: Option<(f32, f32)>` and `viewport_layout: Option<(Option<u64>, Vec<u64>)>`.
   - `tab_pane_key(frame: &GridFrame) -> (Option<u64>, Vec<u64>)` computes the layout key as `(frame.active_tab, sorted_unique_pane_ids)`.
   - `area_or_layout_changed = self.viewport_area != Some(area) || self.viewport_layout.as_ref() != Some(&layout_key)`.
   - In `App::cell_changed`: both `viewport_area` and `viewport_layout` are cleared to `None` so font changes trigger a fresh fit.
   - In `App::refit`: evaluate `next_viewport(self.viewport, candidate, area_or_layout_changed)`.
     - When `area_or_layout_changed` is true: a full fresh `fit` is accepted, allowing the viewport to grow or adapt immediately to the new layout or window size.
     - When window area and tab layout key are unchanged: a new viewport is requested **only if it is strictly smaller on some axis** than the current one (`candidate.0 < cur.0 || candidate.1 < cur.1`), and the new viewport is clamped component-wise to `(min(cur.0, candidate.0), min(cur.1, candidate.1))`. If the candidate would grow on both axes or stay equal, `next_viewport` returns `None` and no resize is sent.
   - **Convergence Argument**:
     - Cycles require an unchanged tab, pane set, and window area.
     - The layout key changes only upon user actions (opening/closing panes, moving panes, or switching tabs), which happen finitely many times.
     - Between user actions, the area and layout key are constant.
     - Under constant area and layout key, each new viewport request is strictly component-wise $\le$ the previous one ($C_{k+1} \le C_k$ and $R_{k+1} \le R_k$ with at least one strict inequality). Clamped from below by the daemon minimum (`20 × 5`), the sequence is strictly monotonically decreasing on a finite integer lattice $[20, C_0] \times [5, R_0]$. Therefore, it must reach a fixed point in finitely many steps, completely eliminating stationary cycles while allowing growth whenever the layout changes.

2. **Overlap-Free Coherent Fallback (`geometry::snap_boxes`)**:
   - Never mix axes: if either axis overflows the area or fails minimum cell padding (`!fit_x || !fit_y`), `snap_boxes` falls back to plain `pane_box` coordinates for **both** axes.
   - Pairwise overlap verification: `snap_boxes` checks all candidate boxes pairwise. If any two boxes have a positive-area intersection (`overlap_x > 0.001 && overlap_y > 0.001`), `snap_boxes` falls back to plain boxes for both axes.
   - Updated the test helper `assert_tiles_with` to verify pairwise non-intersection for every layout test.

---

## 2. Files and Functions Changed

Only the authorized files were edited; no git commands (`add`, `commit`, `stash`, `checkout`, `switch`, `reset`) were executed.

1. `src/desktop_acme/app.rs`:
   - Added `viewport_area: Option<(f32, f32)>` and `viewport_layout: Option<(Option<u64>, Vec<u64>)>` to `App` struct; initialized in `App::new`.
   - Updated `cell_changed` to clear both `viewport_area` and `viewport_layout`.
   - Added pure helper `tab_pane_key(frame: &GridFrame) -> (Option<u64>, Vec<u64>)`.
   - Updated `refit` to compute `layout_key` and pass `area_or_layout_changed` to `next_viewport`.
   - Pure function `pub fn next_viewport(current: Option<(u16, u16)>, candidate: (u16, u16), area_or_layout_changed: bool) -> Option<(u16, u16)>`.
   - Added unit test `next_viewport_handles_area_change_and_monotonicity`.
   - Added integration regression test `snap_and_plain_refit_converge_for_seven_pane_tree`.
   - Added Round 7b unit tests: `closing_a_pane_in_the_same_area_grows_the_viewport_again` and `switching_to_a_tab_with_fewer_panes_grows_the_viewport`.

2. `src/desktop_acme/geometry.rs`:
   - `snap_boxes`: never mix axes on fallback; added pairwise no-overlap check (`no_overlaps`), falling back to plain boxes for both axes if any overlap or overflow occurs.
   - `assert_tiles_with`: added pairwise non-overlap assertions across all pane pairs.
   - Added regression test `snap_boxes_fall_back_without_overlap_when_y_overflows` using the review's overlap tree `V(0.49, H(0.49,p1,V(0.67,p2,p3)), H(0.51,V(0.51,p4,p5),p6))` at `(810, 788)`.

3. `src/desktop_acme/view.rs`:
   - Updated doc comment on `viewport` explaining that monotonic refitting in `App` guarantees convergence across layouts.

---

## 3. Test Names

### New Tests for Round 7 & 7b:
- `desktop_acme::app::tests::next_viewport_handles_area_change_and_monotonicity` (PASS)
- `desktop_acme::app::tests::closing_a_pane_in_the_same_area_grows_the_viewport_again` (PASS)
- `desktop_acme::app::tests::switching_to_a_tab_with_fewer_panes_grows_the_viewport` (PASS)
- `desktop_acme::app::tests::snap_and_plain_refit_converge_for_seven_pane_tree` (PASS)
- `desktop_acme::geometry::tests::snap_boxes_fall_back_without_overlap_when_y_overflows` (PASS)

### Existing Preserved Tests (All PASS):
- `desktop_acme::geometry::tests::snap_refit_converges_for_six_pane_tree`
- `desktop_acme::geometry::tests::snap_refit_converges_for_rows_split_one_cell_apart`
- `desktop_acme::geometry::tests::snap_reserves_frames_match_deepest`
- `desktop_acme::geometry::tests::snapped_one_cell_offset_splits_leave_no_strip`
- `desktop_acme::geometry::tests::snapped_aligned_and_offset_splits_both_tile`
- `desktop_acme::geometry::tests::snapped_staggered_splits_leave_no_strip`
- `desktop_acme::geometry::tests::snapped_side_by_side_panes_touch_and_fill_the_area`
- `desktop_acme::geometry::tests::snapped_tiles_close_every_inner_gap`
- `desktop_acme::geometry::tests::a_single_pane_fills_the_area_without_clipping`
- `desktop_acme::geometry::tests::every_pane_body_is_at_least_its_cell_grid`
- `desktop_acme::geometry::tests::lane_offsets_follow_the_layout`
- `desktop_acme::geometry::tests::side_by_side_panes_do_not_clip_the_right_column`
- `desktop_acme::geometry::tests::the_fit_accounts_for_every_stacked_frame`
- `desktop_acme::geometry::tests::the_old_formula_cut_the_bottom_off_a_split_layout`
- `desktop_acme::geometry::tests::a_tiny_area_still_reports_the_daemon_minimum`

---

## 4. Exact Command Outputs

### 1. `cargo +1.96.1 fmt --all --check`
```
fmt exit=0
```

### 2. `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
```
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.40s
clippy exit=0
```

### 3. `cargo +1.96.1 test --lib desktop_acme`
```
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.35s
     Running unittests src\lib.rs (target\debug\deps\crew-9fc97fc008b0780f.exe)

running 157 tests
test desktop_acme::app::tests::next_viewport_handles_area_change_and_monotonicity ... ok
test desktop_acme::app::tests::snap_and_plain_refit_converge_for_seven_pane_tree ... ok
test desktop_acme::app::tests::closing_a_pane_in_the_same_area_grows_the_viewport_again ... ok
test desktop_acme::app::tests::switching_to_a_tab_with_fewer_panes_grows_the_viewport ... ok
test desktop_acme::geometry::tests::snap_boxes_fall_back_without_overlap_when_y_overflows ... ok
...
test result: ok. 157 passed; 0 failed; 0 ignored; 0 measured; 842 filtered out; finished in 1.54s

     Running unittests src\lib.rs (target\debug\deps\crewdesk_sessions-411c397fca43e2dd.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 16 filtered out; finished in 0.00s

test exit=0
```

### 4. `cargo +1.96.1 test --lib -- fits_frame app_clipboard`
```
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.33s
     Running unittests src\lib.rs (target\debug\deps\crew-9fc97fc008b0780f.exe)

running 4 tests
test server::tests::app_clipboard_never_reaches_terminal_clients_or_background_panes ... ok
test desktop_protocol::tests::fits_frame_measures_json_escaping_exactly ... ok
test server::desktop::tests::app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy ... ok
test desktop_protocol::tests::fits_frame_matches_write_frame_at_the_limit_for_the_wrapped_message ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 995 filtered out; finished in 0.33s
```

---

## 5. Anything That Could Not Be Done

None. Both Finding 1 and Finding 2 from Review Round 6, as well as the Round 7b Supervisor Acceptance finding on viewport growth, have been fully addressed and verified cleanly with Rust 1.96.1.
