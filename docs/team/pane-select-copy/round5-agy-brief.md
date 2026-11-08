# Round 5 brief for Antigravity (agy): plan and implement the fixes for review round 4

From this round, agy plans and implements. Claude only supervises: it accepts or rejects the work and runs the final checks. Codex reviews with Odin.

## Read first

- `docs/team/pane-select-copy/review-codex-4.md`: the three findings, each with a concrete counterexample.
- `docs/team/pane-select-copy/fixes-round-3.md`: the current design.
- `AGENTS.md` and `docs/principles.md`.

## Your file ownership for this round

You may edit only these files:
- `src/server/desktop.rs`, in `Hub::app_clipboard` and its tests.
- `src/desktop_protocol.rs`, in `fits_frame` and its tests.
- `src/desktop_acme/geometry.rs`.
- `src/desktop_acme/view.rs`.
- `src/desktop_acme/app.rs`, only `refit`/`viewport` callers if the snap design needs it.

Do not touch any other file. If you need another file, ask Claude first.

## Fix these, in your own design (write a short plan first)

1. **HIGH, wrapped frame size.**
   - `Hub::app_clipboard` must measure the complete on-wire value, `ServerMsg::Grid(GridServerMessage::Clipboard(..))`, with the same cap that `write_frame` uses.
   - An oversized copy is dropped. It must never end the client worker or disconnect the viewer.
   - Add boundary tests that put the wrapped value through both the size check and `write_frame`, including the 174,754 × U+0001 case from the review.
2. **HIGH, snap viewport oscillation.**
   - The viewport reserve in snap mode must not depend on rounded cell coordinates that change when the viewport changes.
   - The refit must converge: a stationary window must request one stable size.
   - Add a regression that feeds successive layouts back into the refit, using the review's 0.50/0.49 ratio case with a 544 px area and a 10 px cell, and asserts a stable viewport.
   - It is acceptable to keep the plain `deepest` reserve in snap mode, if the snapped frames still fit inside the area.
3. **MEDIUM, gap at one-cell-offset splits.**
   - A pane's far edge must come from its actual adjacent neighbours (the separator cell), not from any unrelated global start.
   - Keep the existing `assert_tiles` style checks: every sampled point covered exactly once, the grid fits, and the frame stays inside the area.
   - Add the review's A/B/C/D case (cols 40/41) and the earlier staggered case.

## Hard rules

- Shared working tree: no `git add`, commit, stash, checkout, switch, reset, or branch change.
- Do not change behaviour outside these findings. Cell grids, and so the PTY sizes, must still equal the daemon layout.
- Before you report, run:
  - `cargo +1.96.1 fmt --all --check`
  - `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo +1.96.1 test --lib desktop_acme`
  - `cargo +1.96.1 test --lib -- fits_frame app_clipboard`

## Report (reply in the pane, and write it to `docs/team/pane-select-copy/round5-agy-report.md`)

1. Your plan.
2. The files and functions you changed.
3. How each finding is fixed, with test names.
4. The exact command outputs: pass/fail counts.
5. Anything you could not do.
