# Round 7 brief for Antigravity (agy): converging refit and overlap-free snap fallback

agy plans and implements. Claude supervises. Codex reviews with Odin.

## Read first

- `docs/team/pane-select-copy/review-codex-6.md`: two findings, both confirmed with a real Rust harness.

## Finding 1 (HIGH): a stationary viewport can cycle

This also happens in plain mode on `main`: `deepest()` depends on rounded overlaps.

Use this convergence rule (the owner-facing invariant):

- Keep the pane area at which the viewport was last requested.
- If the area changed since then, or no viewport was requested yet: request `fit(area, reserve(current layout))`, as today.
- If the area did not change, request a new viewport **only if it is strictly smaller on some axis** than the current one, meaning the current layout would overflow. Never grow while the area is unchanged. The new viewport per axis is `min(current, candidate)`.
- Why it terminates: with a fixed area, each request is component-wise ≤ the previous one, and `fit` clamps to the daemon minimum (20×5). So there can be only finitely many requests, and the sequence reaches a fixed point.
- The cost is that a little space can stay unused until the window is resized. That is acceptable.

Implement it in `App::refit` / `App::area_changed` (`src/desktop_acme/app.rs`). Extract a small pure function, for example `next_viewport(current, candidate, area_changed) -> Option<(u16, u16)>`, so it can be unit-tested.

## Finding 2 (MEDIUM): mixing snapped X with plain Y overlaps panes

- In `geometry::snap_boxes`, never mix axes. If the snapped placement does not fit on either axis, return the plain boxes for **both** axes.
- Then check the final boxes pairwise. If any two frames overlap (positive-area intersection), return the plain boxes.

## Required tests

1. The review's seven-pane tree, with area `(967,707)` and cell `(10,18)`:
   ```text
   H(0.49, H(0.40, p1, V(0.20, H(0.33,p2,p3), H(0.25,p4,p5))), V(0.25,p6,p7))
   ```
   - Drive the real `crate::layout::Node::layout`, then `view::viewport`, then `next_viewport`, in a loop, with snap on and off.
   - Start from `(87,34)`, `(80,30)`, and `(120,40)`.
   - Assert that it reaches a fixed point and stays there for 8 more steps.
2. Keep the six-pane and four-pane convergence regressions.
3. The review's overlap tree, with area `(810,788)` and cell `(10,18)`:
   ```text
   V(0.49, H(0.49,p1,V(0.67,p2,p3)), H(0.51,V(0.51,p4,p5),p6))
   ```
   Assert:
   - no two returned frames intersect;
   - every grid fits its own frame;
   - every frame stays inside the area.
4. Add the same pairwise no-overlap assertion to the existing tiling helper, so every snap test checks it.
5. Unit tests for `next_viewport`:
   - area changed → candidate;
   - same area, smaller candidate → per-axis min;
   - same area, larger candidate → `None`.

## File ownership

You may edit only these files:
- `src/desktop_acme/app.rs`: `refit`, `area_changed`, the new helper, and its tests.
- `src/desktop_acme/geometry.rs`
- `src/desktop_acme/view.rs`: comments, if you change the convergence claims.

## Hard rules

- No `git add`, commit, stash, checkout, switch, reset, or branch change.
- Correct any comment or report that claims unconditional convergence for the old rule.
- Before you report, run:
  - `cargo +1.96.1 fmt --all --check`
  - `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo +1.96.1 test --lib desktop_acme`

## Report

Write the report to `docs/team/pane-select-copy/round7-agy-report.md`:
1. The plan, and the convergence argument.
2. The files and functions you changed.
3. The test names.
4. The exact command outputs.
5. Anything you could not do.

## Round 7b: supervisor acceptance finding (fix before review)

The shrink-only rule never grows the viewport while the area is unchanged. So after closing a pane, or switching to a tab with fewer splits, the remaining panes keep the smaller grid, and a blank strip stays until the window is resized. This is a visible UX regression.

Fix:
- Also remember the layout the viewport was requested for: the active tab id plus the sorted pane ids shown in it.
- When that key changes, treat it exactly like an area change, so a fresh `fit` is allowed, including growth.
- Convergence still holds:
  - cycles need an unchanged tab, pane set, and area;
  - the key changes only when the user adds, closes, or moves panes or switches tabs, so it changes finitely often;
  - between changes, the shrink-only argument applies.

Tests:
- Closing a pane in the same area grows the viewport again.
- Switching to a tab with fewer panes grows it.
- The seven-pane cycle regression still converges.
- Update `round7-agy-report.md` with this change, the tests, and fresh command outputs.
