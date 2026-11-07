# TASK P1 (Sigma): CrewDesk GUI terminal input and layout

Worktree: `D:\CrewDesk-gui-input`, branch `fix/gui-terminal-input` (based on origin/main 32fc357).
User report screenshot: `docs/team/gui-terminal-input/report.png` (Slint desktop GUI `crewdesk.exe`, 1920x1030 window, codex pane).

## Problems reported by the user
1. **The bottom of the screen is hidden.** The terminal pane extends beyond the window bottom. In the screenshot the codex composer line `› Ask Codex to do anything` is the last visible row. The status/footer rows below it, and the pane frame bottom border, are cut off. Expected: the terminal grid fits inside the pane. Rows/cols sent to the PTY (resize) must match the visible area, so the last rows of the TUI are visible.
2. **Text cannot be typed into the terminal.** Clicking the pane and typing does nothing. Expected: when a terminal pane is focused, keyboard input (ASCII, Enter, Backspace, arrows, Ctrl combos, and IME / Traditional Chinese commit text) reaches the pane's PTY, like in PowerShell / Windows Terminal. Clicking the terminal must give it keyboard focus.
3. **No blinking caret.** There is no blinking vertical bar cursor like in PowerShell. Expected: draw the terminal cursor at the PTY cursor position (vt100 cursor row/col). Use a vertical bar or block that blinks (about 530 ms) while the pane is focused. Show a steady/hollow cursor when unfocused, and hide it when the PTY hides the cursor (DECTCEM).
4. (Observed, lower priority) The icon buttons (top bar, sidebar 版面 buttons, recent-list button) render as tofu boxes `▯`. The glyph font is missing or a fallback is needed. Fix it if it is cheap. Otherwise, list it in your report.

## Where to look (read first)
- `ui/components/terminal-view.slint`, `ui/components/terminal-input.slint`, `ui/components/pane-frame.slint`, `ui/components/workspace-view.slint`, `ui/main.slint`
- The Rust side that feeds terminal rows, handles key events, computes rows/cols and resizes the PTY. Use `rg -n "terminal-input|key-pressed|resize|cursor" src` to find it.

## Hard rules
- Find the root cause first. Reproduce each problem, and describe the root cause in your report before you fix it.
- TDD where testable: write a failing Rust test for the grid size calculation, key-to-bytes mapping, and cursor model, then fix it.
- Change only files needed for these issues. Do not git add, commit, stash, or checkout. The lead (p3) integrates and commits.
- Do not run or kill the user's running CrewDesk (`D:\CrewDesk\target\release`). Build and test only inside `D:\CrewDesk-gui-input` (its own `target`). If you launch a GUI instance for a manual check, use a separate state/socket and close it when done.
- Do not add new required dependencies.
- Verify with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` (on the crates you touched), and `cargo test` for the affected crates/tests.

## Report
Write `docs/team/gui-terminal-input/REPORT-P1-sigma.md` with this content:
- root cause per problem
- the files changed
- the tests added (RED, then GREEN evidence)
- the commands run with their results
- what was not verified (for example manual IME)

End your final message with `P1 DONE`.
