# Hub implementation report

**Candidate changed after the evidence below:** follow-up edits add a threshold latch, same-session binding, session-only observation, input generation/quiet-period checks, and bounded single-line composer recognition. The checks below predate these edits and must not be treated as evidence for the current candidate. Current-candidate tests, formatting, Clippy and independent review are pending.

Follow-up details: a 95% sample latches eligibility for its session/window, while preserving the latest displayed percentage; repeated reports preserve the attempted outcome. A new session invalidates the registration. Hook observation timestamps older than the last queued Enter are ignored, and the worker waits for a subsequent valid sample. The pre-paste guard requires the pane writer to be idle and quiet for 500 ms since its latest enqueue or completion; the pre-Enter guard requires no intervening input generation. A single visible Claude input row must be bounded immediately above and below by `─` rules, based on the supervisor's read-only live-pane observation. The new tests cover a blank first line of a multiline draft and pending human input. This minimizes the observed queue/paint race but does not prove that a PTY consumer has processed or repainted within 500 ms, and hook startup time is not proof of when Claude created a sample.

Current candidate: `cargo +1.96.1 test --locked --lib claude_compact -- --nocapture` compiled as far as the linker but was **BLOCKED** with Windows `LNK1104` opening the shared `target/debug/deps/crew-fc0b1d53e228e52d.exe`; no tests ran. The supervisor is running checks with an isolated target. No retry against the shared target was made.

## Plan and implementation

Keep one token-bound Claude process registration per pane. Accept only live, valid five-hour samples; process them asynchronously so the HUD hook does not wait for terminal input. Under the server lock, require the registered Windows process identity, detected Claude PID, non-blocked state and an empty, unboxed Claude composer with its VT cursor at the input start. Create and flush a persistent, exclusive per-session/reset marker before queueing any paste. Before queueing Enter, repeat the identity, status and sample checks and require the exact visible `/compact` under the cursor. Record the writer receipt separately from an observed same-session PostCompact hook; the hook is not proof of causation.

`src/claude_compact.rs` defines the IPC requests, registration, quota validation, persistent markers, asynchronous worker and status. `src/server.rs` owns its transient store. `src/api/pane/submit.rs` provides the specialized guarded write without changing normal pane submit. Older reset reports for the same session are ignored. A newer window arriving during a write keeps the worker eligible for the new window while the old attempt is never retried.

## Evidence

- `cargo +1.96.1 check --lib --locked`: PASS.
- `cargo +1.96.1 test --locked --lib claude_compact -- --nocapture`: PASS, 5 tests, 0 failed in the main library. Two additional workspace library binaries contained zero matching tests and are not counted as passes. The Hub tests cover 94.9%, invalid/expired values, durable duplicate claims across a fresh state and a new window, same-session PostCompact evidence only after an Enter attempt, draft preservation, one ordinary Enter, changed target and newer/stale reset reports.
- `cargo +1.96.1 clippy --locked --lib -- -D warnings`: PASS after fixing two reported `nonminimal_bool` diagnostics.
- `cargo +1.96.1 fmt --all --check`: PASS.
- Supervisor reported a read-only live Claude pane with an empty `❯` row and VT cursor at that row's input column; this matches the pre-paste guard. No live Claude input was sent by this implementer.
- Full workspace Clippy/tests, independent review and the isolated ConPTY end-to-end run: NOT_RUN by this implementer; supervisor owns these checks.

## Notes and limits

Windows process identity is mandatory; non-Windows fails closed. Composer verification is deliberately conservative and waits if Claude moves the VT cursor or uses a different input layout. The claim survives process restart, so an ambiguous paste or Enter is not automatically repeated. A manual same-session PostCompact after an Enter attempt is only an observed event, not evidence that this particular command caused it. Marker files contain session IDs and reset times but no transcript or token.

```text
Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: Claude five-hour quota compaction Hub backend and guarded submission
Files Modified: src/claude_compact.rs; src/server.rs; src/server/input_writer.rs; src/api/pane/submit.rs; docs/team/claude-quota-compact/hub-report.md
Tests Executed: cargo +1.96.1 check --lib --locked; cargo +1.96.1 test --locked --lib claude_compact -- --nocapture; cargo +1.96.1 clippy --locked --lib -- -D warnings; cargo +1.96.1 fmt --all --check
Verification Results: Earlier candidate passed the listed checks. The follow-up candidate reached linking but its shared-target scoped test was blocked by LNK1104; its tests were NOT_RUN by this implementer.
Unresolved Issues: Current-candidate workspace checks, independent review and isolated fake-Claude ConPTY end-to-end owned by supervisor; no live model interaction by this implementer.
Handoff Notes: Registry exposure and CLI are supervisor/CLI worker owned. Persistent markers are under CrewDesk home/claude-compact. The command waits on a recognizable cursor and never retries an ambiguous attempt in the same session/window.
```
