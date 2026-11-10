# AutoFocus GUI enable follow-up

User report (2026-11-10): the button changes to On, but completed/waiting agents do not receive focus. The user requested actual screenshots.

Scope: `src/server/desktop/action/pane.rs`, one regression in `src/server/desktop/tests.rs`, and this follow-up report. Preserve prior UI/context-menu changes and R15 work. Main implements; independent reviewer owns `enable-review.md`. No git mutations or live hub restart.

Plan/acceptance: observe the current GUI; trace the native toggle to the existing scheduler; reproduce the Off-to-On pending-attention gap; make explicit GUI enable include existing Done/Blocked once, retaining typing/IME/history guards, per-pane eligibility and no terminal input; run focused checks and build a candidate.

## Observation and diagnosis

- Native screenshot: `D:/CrewDesk/target/autofocus-live-20261110.png`, 1920x1030, captured through agent-desktop. It visibly shows **AutoFocus on**, **p3 Claude Done**, and the focus border on **p1**.
- Live read-only `api snapshot` confirms active p1; p3 status done, auto_focus true, detected Claude, no explicit reported agent, no restore/host-lost state. A 45-second read-only sample observed p1 working, p3 done, p4 working without a focus change. This does not establish the order of the earlier toggle and completion event.
- `Tracker::observe` only emits changed Done/Blocked edges. While disabled, observation continues but native queues are cleared. A later GUI enable previously changed flags only; an unchanged Done/Blocked level was not queued again.
- The existing CLI integration explicitly expects mode enable not to replay Done (`tests/pane_autofocus.rs`). This fix deliberately changes the **explicit GUI enable** behavior only; programmatic `set auto-focus` retains its existing edge-only semantics.
- This confirms an Off-to-On usability gap, not every possible cause of a missed fresh completion. Without an explicit lifecycle source, a provider's approval prompt is not necessarily reported as Blocked; no hooks or third-party settings were changed.

## Change

Five production lines reinitialize the focus tracker only when a native enable transitions from Off to On. The next normal scheduler pass observes current states, then applies the existing idle/dwell, composition, history, scope and per-pane opt-out rules. A repeated enabled=true while already On does not reset the tracker. Blocked-to-On preserves existing edge-only behavior and queue generations.

The regression drives the real native action handler and scheduler with reported Done, reported Blocked and process-detected-only Done. It checks the click idle guard, IME deferral, eventual focus, no second jump after manually returning, and zero terminal bytes.

Independent review found that resetting on Blocked-to-On reordered pending events. A second regression reproduced the changed generation, then passed after restricting reset to Off-to-On. It verifies two native viewers retain their exact queues and that older blocked p7 receives focus before newer p3, with zero terminal bytes.

## Verification

| Check | Result | Evidence |
|---|---|---|
| New regression before fix | Expected FAIL | `enable must revisit existing Done`: active 9, expected 3; 0 passed, 1 failed |
| `cargo +1.96.1 test --locked -p crew --lib server::desktop::tests -- --nocapture` | PASS | Final candidate: 44 passed, 0 failed; 2.03s |
| `cargo +1.96.1 test --locked -p crew --lib server::autofocus::tests` | PASS | 6 passed, 0 failed |
| `cargo +1.96.1 fmt --all --check` | PASS | exit 0 |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS | Final candidate: exit 0; 12.21s |
| Independent review | APPROVE | `enable-review.md`, Terra xhigh; queue finding resolved by targeted recheck |
| Release hub build | PASS | `cargo +1.96.1 build --locked --release --bin crewdesk-hub`, Final candidate: exit 0; 4m 47s; target/autofocus-enable-final-build.log |
| Reviewer broad precheck, first attempt | FAIL / interrupted | Library: 1,389 passed, 5 ignored; pane_resume doctor colour probe timed out. `target/autofocus-enable-review-suite.log` |
| Exact failed test rerun | PASS | `cargo +1.96.1 test --locked -p crew --test pane_resume doctor_reports_daemon_hazards_without_leaking_them_into_panes -- --exact --nocapture`: 1 passed, 0 failed, 0.66s; no source change. Timeout cause unconfirmed. |
| Reviewer isolated serial full suite | PASS on pre-review-fix candidate | Cargo exit 0; `target/autofocus-enable-review-serial.log`. Final queue fix received focused tests rather than repeating the suite. |
| Updated production GUI/hub acceptance | NOT_RUN | Current hub remains running the existing binary |
| Hosted CI | NOT_RUN | Local task only |

Tests cleared inherited CREW* environment variables. The old default agent-desktop state root failed DACL validation. The tool's Windows troubleshooting guide documents a fresh absolute `AGENT_DESKTOP_HOME`; a task-local invocation using `C:/Users/eda/.agent-desktop-crewdesk-af-20261110` passed status, window discovery and screenshot. No existing ACL, global environment or browser settings changed. No physical clicks or keystrokes were sent.

Human: current failure appearance visually observed; updated live acceptance pending. Agent: native handler/scheduler regression passed. Control: focus guards remain; no terminal bytes, live restarts, git writes or paid calls.

## Delivery

Candidate: `D:/CrewDesk/target/autofocus-enable-20261110/crewdesk-hub.exe`, 13,874,176 bytes; SHA-256 `789C82A44D7AAB2F0061FECDA05E82D7CA89EB8075E83662AC9B8BCFCEB61703`; `--version` returned `crewdesk-hub 0.9.0`. Independent review APPROVE after queue-order repair. Final build completed at 2026-11-10 14:49 +08:00. Running GUI PID 38576 is `target/release/crewdesk.exe`; daemon PID 31884 is `target/test-main/release/crewdesk-hub.exe`. Updating source or building an executable does not replace that running daemon. Restarting it would interrupt the active panes, so production activation requires the owner's explicit restart authorization and a suitable stopping point. Final native inventory found the same GUI/window; the task's desktop state root has no active control sessions.

The candidate folder also contains the previously built context-menu GUI (`crewdesk.exe`, SHA-256 `05990C681D5C76F572C8340F376E624D9C0827CD3AE51220D6CF69F1A73AF633`) and its unchanged `crewdesk-cli.exe` / `crew.exe` companions. These three were copied, not rebuilt. Opening the GUI while the old daemon is still running will continue using the old daemon; it does not activate this hub repair.

```text
Agent Role: Implementer (main agent)
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; user's AutoFocus report
Assigned Task: Diagnose non-jumping AutoFocus using actual screenshots and repair GUI enable behavior
Files Modified: src/server/desktop/action/pane.rs; src/server/desktop/tests.rs; this follow-up; reviewer owns enable-review.md
Tests Executed: Two RED regressions; final 44 desktop tests; earlier 6 scheduler tests; fmt; clippy; native screenshot/read-only live snapshot
Verification Results: Final focused source checks and rebuilt release PASS; current symptom visually observed; review APPROVE; serial full suite passed before final queue fix; first parallel broad precheck interrupted after timeout
Unresolved Issues: Production activation and updated GUI acceptance NOT_RUN; fresh lifecycle events not reproduced live
Handoff Notes: Existing GUI/agent processes preserved; no commit/push/restart
```
