# AutoFocus GUI enable — independent review

## Verdict: APPROVE

The previously reported Blocked-to-On queue-order regression is resolved. The native action now resets the tracker only for Off-to-On (`src/server/desktop/action/pane.rs:91`), so a Blocked-to-On action preserves the existing generation counter, observations and pending edges. The new regression at `src/server/desktop/tests.rs` sets two native viewers, records blocked p7 before p3, checks both exact queues after the action and verifies that p7 wins after the guard clears, with no PTY input. I independently ran this test: 1 passed, 0 failed. This was a targeted recheck of the prior finding, not a repeat review of unrelated changes.

| Prior finding | Disposition |
| --- | --- |
| Resetting the tracker on Blocked-to-On can reorder older p3/newer p2 blocked events into pane-ID order. | FIXED: tracker reset is restricted to Off-to-On; two-viewer regression independently passes. |

The Off-to-On regression also covers reported Done, detected-only Done and reported Blocked, idle and IME guards, one subsequent jump, no repeated jump for that status, and no terminal input. GUI enable intentionally revisits attention; CLI mode-change behavior was not changed by this diff. Actual native interaction and hosted CI were not independently verified here.

## Reviewer-owned checks

| Check | Result |
| --- | --- |
| `cargo check`; `cargo clippy -- -D warnings`; `cargo fmt --check` | PASS on the candidate before the queue-order fix |
| isolated `cargo +1.96.1 test --locked --workspace --no-fail-fast` | FAIL on the prior candidate in `tests/pane_resume.rs:207`, `pane color probe did not finish`; remaining run interrupted |
| same isolated wrapper with `cargo +1.96.1 test --locked --workspace -- --test-threads=1` | PASS on the prior candidate, cargo exit 0; previously failing pane_resume test passed |
| isolated `cargo +1.96.1 test --locked --lib enabling_native_autofocus_preserves_blocked_queue_order -- --nocapture` | PASS on the fixed candidate: 1 test; zero-test workspace member outputs excluded |
| Actual GUI acceptance and hosted CI | NOT_RUN by reviewer |

The runs used a unique private guard socket and isolated paths. Logs: `target/autofocus-enable-review-suite.log`, `target/autofocus-enable-review-serial.log`, and `target/autofocus-queue-review.log`. The serial pass predates the queue-order fix and does not establish the cause of the prior timeout. Review assumes required CI is green and merge conflicts are resolved; neither is established here.

## Odin calls in the initial review

| Call | Actual result |
| --- | --- |
| `project_analysis` | Project structure and configured Rust backend reported; no backend probe by this call |
| `find_symbol(set_auto_focus)` | LSP returned the function at `pane.rs:75` |
| `get_diagnostics_for_file(pane.rs)` | Zero findings on the previous candidate; `clean_build_proven=false` |
| `find_referencing_symbols(set_auto_focus)` | BACKEND_ERROR: expected one symbol, found zero |
| `call_hierarchy` incoming at the function | Empty result; index completeness not established |

The focused source inspection and targeted test, not the incomplete reference/hierarchy result, support the finding disposition. Odin diagnostics above predate the latest fix.

Agent Role: Reviewer, independent and read-only
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: Review GUI AutoFocus enable and recheck the queue-order finding
Files Modified: docs/team/ui-autofocus-polish/enable-review.md only
Tests Executed: Initial check, clippy, fmt and isolated full suite; focused queue-order regression on fixed candidate
Verification Results: Original finding FIXED; focused test PASS; serial full suite PASS on previous candidate; earlier parallel suite FAIL at pane_resume
Unresolved Issues: Cause of earlier timeout unconfirmed; current candidate full suite, live GUI and hosted CI NOT_RUN by reviewer
Handoff Notes: No production source or git state changed by reviewer.

APPROVE
