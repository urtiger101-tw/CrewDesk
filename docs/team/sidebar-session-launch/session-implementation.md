# Session implementation report

## Plan and scope

Reproduce the current Codex version rejection using the native process fixture, add only the verified 0.168.0 version to the existing profile, and verify the session key, original project directory, native process arguments, pane focus and existing guards in isolation. No changes to OpenCode, the protocol, or the native verification boundaries.

## Changes

- `src/desktop_sessions.rs`: `compatible` accepts exactly Codex 0.168.0 in addition to 0.166.0, 0.167.0 and 0.167.1; the unit test retains previous versions, verifies the Windows zero revision and rejects 0.168.1.
- `tests/crewdesk_native_resume.rs`: the native executable fixture uses the 0.168.0 npm parent and platform alias. The Grid snapshot proves both the original pane and new panes remain in the original tab, and that the newest resumed pane is focused before and after a foreground resize. Existing assertions cover exact ID, `resume`, `-C`, cwd, inert arguments, deleted cwd, guard variables and nonce deduplication.

## Evidence

All Cargo test commands ran on Windows via `python target/refactor-kit-20261112/run_checks.py --project D:/CrewDesk --target D:/CrewDesk/target/refactor-kit-20261112/build-session` with isolated environment, fixture state and socket.

- Before production fix: `--label session-red -- test --locked --test crewdesk_native_resume -- --nocapture`: **FAIL as expected**, 0 passed, 1 failed; valid resume returned Rejected, not Delivered. `target/refactor-kit-20261112/runs/session-red-a8563137/command.log`.
- With fix and resize assertions before helper consolidation: `--label session-resize-fixed -- test --locked --test crewdesk_native_resume -- --nocapture`: **PASS**, 1 passed. `target/refactor-kit-20261112/runs/session-resize-fixed-b24fff12/command.log`. An earlier resize-only attempt was rejected because the observer did not request the resize capability; correcting the fixture handshake resolved it.
- `--label session-unit -- test --locked --lib desktop_sessions::tests -- --nocapture`: **PASS**, 34 passed, 1 ignored (real-store baseline measurement); two other workspace library targets had zero matching tests. `target/refactor-kit-20261112/runs/session-unit-b8eab34d/command.log`.
- `cargo +1.96.1 fmt --all --check`: **PASS** after final formatting.
- `--label session-final -- test --locked --test crewdesk_native_resume -- --nocapture`: **PASS**, 1 passed, 0 failed, 0 ignored; final helper-consolidated fixture. `target/refactor-kit-20261112/runs/session-final-32a0235b/command.log`.
- Workspace all-target Clippy, locked bin build, full isolated tests, independent review, real packaged GUI test and release: NOT_RUN here; supervisor owns the final gate.

## Read-only index investigation

Sidebar and daemon both derive deterministic keys from agent, configured root path bytes plus profile, and session ID; no process-random salt. The independent scans in the integration test found the same key. Fresh daemon lookup is bounded to 40 ticks / 10 seconds and visible first 100 rows. Different environments/roots, a stale displayed row, or a large/slow/changing store can make lookup unavailable; this is a scoped limitation, not a reproduced failure for normal live history. No changes were made to this path or OpenCode.

Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: Codex 0.168.0 direct historical session resume
Files Modified: src/desktop_sessions.rs; tests/crewdesk_native_resume.rs; docs/team/sidebar-session-launch/session-implementation.md
Tests Executed: Isolated native resume integration and desktop_sessions library tests; format check
Verification Results: See evidence above; final consolidated integration 1 passed, scoped library tests 34 passed and 1 ignored, format check passed
Unresolved Issues: Full project gate, independent review, real GUI and release remain supervisor responsibilities; no claim of real-user GUI acceptance.
Handoff Notes: Keep the original executable identity, architecture, cwd, source fingerprint, argv and nonce checks. No Git mutations or live panes modified.
