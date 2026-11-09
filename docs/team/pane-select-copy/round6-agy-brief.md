# Round 6 brief for Antigravity (agy): snap viewport must converge

agy plans and implements. Claude supervises. Codex reviews with Odin.

## Read first

- `docs/team/pane-select-copy/review-codex-5.md`, finding 1: a six-pane 25/27-row resize cycle.
- Your round 5 report: `docs/team/pane-select-copy/round5-agy-report.md`.

Everything else in round 5 passed review: the clipboard envelope check and the one-cell-offset gaps.

## Problem

`snap_stack` reconstructs the split topology (`cut`) from the current rounded rectangles. Two viewport sizes can expose different decompositions, so the reserve changes. `App::refit` then requests the other size, and the window cycles between (99,27) and (99,25) even though the tree and the window never change.

## Requirement

- In snap mode, a stationary window must converge to one viewport for any daemon layout, including the review's six-pane tree:
  `H(0.49, V(0.33, p1, V(0.50, p2, p3)), V(0.40, V(0.51, p4, p5), p6))`
  with a pane area of 1034×624 and a cell of 10×18.
- The GUI receives only rectangles, not the daemon tree. Changing the protocol or daemon is out of scope.
- Choose a rule you can argue converges. One acceptable rule:
  - Snap mode does not change the viewport reserve at all. It uses the same `deepest` reserve as plain mode, so turning snap on never resizes a PTY.
  - Snap then only places frames inside that area.
  - If the snapped placement would not fit the area on an axis, that axis falls back to the plain (unsnapped) boxes.
- If you choose another rule, explain in the report why it cannot cycle.
- Keep everything that already passes: gap-free tiling where snap fits, the one-cell-offset case, the staggered case, and the grids equal to the daemon layout.

## Tests (required)

- A feedback regression that uses the real `crate::layout::Node::layout` for the six-pane tree. Start from 25, 27, and a few other row and column counts. Repeatedly compute layout, then viewport, then layout, and assert that it reaches a fixed point within 3 iterations and stays there.
- Keep the existing four-pane convergence test and all snap tiling tests passing. If a fallback changes which cases tile, adjust only the tests whose layouts now use the fallback, and say which ones in the report.

## File ownership

You may edit only these files:
- `src/desktop_acme/geometry.rs`
- `src/desktop_acme/view.rs`
- `src/desktop_acme/app.rs`, only the refit/viewport call if needed.

## Hard rules

- No `git add`, commit, stash, checkout, switch, reset, or branch change.
- Before you report, run:
  - `cargo +1.96.1 fmt --all --check`
  - `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo +1.96.1 test --lib desktop_acme`

## Report

Write the report to `docs/team/pane-select-copy/round6-agy-report.md`:
1. The rule you chose and why it converges.
2. The files and functions you changed.
3. The test names.
4. The exact command outputs.
5. Any test you adjusted, and why.
