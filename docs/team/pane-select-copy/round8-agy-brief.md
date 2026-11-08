# Round 8 brief for Antigravity (agy): overlap-free plain placement

Before anything else, read `agents/implementer/AGENTS.md`, then this brief.

## Read first

- `docs/team/pane-select-copy/review-codex-7.md`. Everything is fixed except finding 1 (MEDIUM).

## Problem

Plain placement can overlap frames and terminal grids. This also happens on `main` without snap.

- `geometry::lanes` gives each pane an offset equal to the **count** of earlier panes that overlap its span. That count is not monotone along a chain.
  - In the review's example, p4 overlaps p1/p2/p3 and gets offset 3.
  - p5 overlaps only p1/p4 and gets offset 2.
  - So p5 starts at a smaller x than p4's right edge: the grids overlap by 12×486 px.
- The snap fallback returns these plain boxes, so it inherits the overlap.

## Required fix

1. **Longest-chain offsets.** Replace the count with a longest path. A pane's left offset is `0` if no frame is to its left on overlapping rows; otherwise it is `max(left offset of each such frame) + 1`. Do the same for above, on overlapping columns.
   - Why this separates panes: if q is left of p on overlapping rows, then `col_p ≥ col_q + cols_q` and `offset_p ≥ offset_q + 1`. So `x_p − (x_q + w_q) ≥ GAP`.
   - The same argument holds vertically.
   - Two panes that share no rows and no columns are separated on whichever axis applies.
2. **Reserve.** Change `deepest` to `1 + max longest-chain offset`, so the viewport reserves exactly what the boxes need, and the plain boxes stay inside the area at a settled viewport.
3. Keep the round 7/7b refit rule. Convergence still holds because the rule is shrink-only for a fixed area and layout key.
4. Keep the snap candidate and its both-axis fallback.
   - Also run the pairwise overlap check on the plain fallback, as a debug assertion or test-only check.
   - With longest-chain offsets, the fallback must be separated by construction.

## Required tests

1. The review's tree, with area `(1472,759)` and cell `(10,18)`, snap on and off:
   ```text
   H(0.33, H(0.33, V(0.80,p1,H(0.33,p2,p3)), p4), V(0.80,H(0.20,p5,p6),p7))
   ```
   - Use the real `crate::layout::Node::layout`, then drive the refit to its settled viewport.
   - Assert:
     - every pair of frames is disjoint;
     - every pair of grid rects (frame x+8, y+30, `cols×cell`, `rows×cell`) is disjoint;
     - every grid fits its own frame;
     - every frame stays inside the area;
     - the grids equal the daemon sizes.
2. A property-style test: enumerate a fixed set of 20+ trees (two to seven leaves, mixed H/V, ratios such as 0.2/0.33/0.49/0.5/0.51/0.8) over a few areas. For each settled viewport, assert the same five properties for plain boxes and for `snap_boxes`.
3. All existing geometry, view, and app tests stay green. If an expected `deepest`/`lanes` value changes because of the longest-chain rule, update it and list every changed expectation in the report, with the reason.

## File ownership

You may edit only these files:
- `src/desktop_acme/geometry.rs`
- `src/desktop_acme/view.rs`, only if a call or comment needs it.
- `src/desktop_acme/app.rs`, tests only.

## Checks before you report

- `cargo +1.96.1 fmt --all --check`
- `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
- `cargo +1.96.1 test --lib desktop_acme`

## Report

Write the report to `docs/team/pane-select-copy/round8-agy-report.md`, using the implementer format and ending with the shared report block from the root `AGENTS.md`.
