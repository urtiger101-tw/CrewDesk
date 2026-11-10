# Pane vertical scrollbar — local delivery

Task: add a vertical scrollbar to each CrewDesk terminal pane and replace the local GUI.

Plan: reuse the existing GUI History action, paint in the existing right gutter, route thumb/track input separately from terminal mouse input, verify affected desktop behavior, and replace only the GUI executable while preserving hub processes.

Changes:
- Each pane paints a vertical track and proportional thumb in its existing 8 px right gutter; terminal cell geometry is unchanged.
- Dragging seeks history, track clicks page up/down, and the wheel over the track navigates history even when the terminal application captures its own mouse input.
- No-history and alternate-screen panes show an inactive full-height thumb.
- Thumb navigation supports tiny one-row panes and wins over snapped pane divider resize bands.
- Scroll offsets survive tab visibility and alternate-screen changes; accepted local input sends return the indicator to live output, matching the daemon's existing input behavior.
- Existing drag cancellation handles Escape, focus loss, modal opening and secondary-button presses.

Evidence:
- `cargo +1.96.1 test --locked -p crew --lib desktop_acme:: -- --quiet`: PASS, 394 tests before the final two review fixes; `target/pane-scrollbar-tests.log`.
- `cargo +1.96.1 test --locked -p crew --lib scrollbar -- --quiet`: PASS, 6 affected tests after final fixes; `target/pane-scrollbar-final-tests.log`.
- `cargo +1.96.1 fmt --all --check`: PASS.
- `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`: PASS after final fixes; `target/pane-scrollbar-clippy.log`.
- Independent scoped static review: APPROVE in `code-review.md`. The initial Rust-specific reviewer was blocked before reviewing; its record is in `review.md`.
- Full test suite and remote CI: NOT_RUN; project requires isolated full-suite execution.
- Live GUI screenshots and physical drag validation: BLOCKED / NOT_RUN. Agent Desktop status refused with `PERM_DENIED: private file DACL grants an untrusted principal`. No permissions were changed.

Agent Role: Implementer (owner's direct implementation request)
Instruction File: D:/CrewDesk/AGENTS.md; agents/implementer/AGENTS.md
Assigned Task: Add pane vertical scrollbars and replace local GUI.
Files Modified: src/desktop_acme/{app,canvas,host,terminal,view}.rs; host/{actions,layout,pointer,resize,tests}.rs; host/tests/scrollbar.rs; this report. Independent reviewers own their reports.
Tests Executed: Scoped desktop tests, scrollbar regressions, rustfmt and workspace all-target Clippy as listed above.
Verification Results: Source and automated behavior checks PASS; independent static review APPROVE; native GUI acceptance NOT_RUN.
Unresolved Issues: Native GUI verification tool is unavailable due to its private-state DACL check.
Handoff Notes: No commit or push. Existing unrelated files preserved.

Local delivery:
- `cargo +1.96.1 build --locked --release --bin crewdesk`: PASS, optimized build completed in 5m 59s; `target/pane-scrollbar-build.log`.
- Replaced `D:/CrewDesk/target/release/crewdesk.exe` and started GUI PID 46840 at 2026-11-10 21:00:44 +08:00; input-idle PASS and native window handle nonzero. This is startup evidence, not visual/drag acceptance.
- New SHA-256: `779A17F6192138DE4CB2B746E514F0C74901F172605469D65EBE6D0456BCDE8A`.
- Previous GUI preserved as `target/release/crewdesk.before-scrollbar-20261110.exe`; SHA-256 `685E9E44C56F6DFFFB4AD97F44291CBD884274F13EDD107CF97C7B5E2A07F1C1`.
- Only prior GUI PID 35500 was stopped. All 10 existing hub/PTY-wrapper processes retain their original PIDs and start times; `target/pane-scrollbar-hubs-before.json` and `target/pane-scrollbar-hubs-after.json`.
- Human: pointer-routing tests PASS; live rendered appearance and physical drag NOT_RUN. Agent: existing History action reused and tested. Control: local replacement authorized, backup retained, hub processes preserved.
