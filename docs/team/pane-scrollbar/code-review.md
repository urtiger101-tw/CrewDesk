# Pane scrollbar independent code review

Scope: current changes under `src/desktop_acme`, including the untracked `host/tests/scrollbar.rs`. I did not author the implementation. The preceding `review.md` reported that review was not started and contained no behavioral findings.

## Findings

No unresolved high-confidence defects were found in the scoped static review. The implementation was being edited while reviewed; this report covers the current observed fixes, not later changes.

| Review finding | Disposition | Evidence and limit |
| --- | --- | --- |
| Hidden pane or alternate screen discarded the local scroll offset although the daemon retained it. | Addressed in source; execution pending. | `src/desktop_acme/app.rs` now retains offsets for panes absent from the frame and for alternate-screen panes. The regression `scrollbar_preserves_history_across_hidden_and_alternate_panes` was added. The initial failure and fix are inferred from source; no GUI reproduction was run. |
| A one-row pane with an 18 px track had a full-height 24 px minimum thumb, preventing mouse dragging and track paging. | Addressed in source; execution pending. | `src/desktop_acme/terminal.rs` caps the minimum at half the track and adds assertions for both endpoints of an 18 px track. Layout leaves can be one row (`src/layout.rs`, `minimum_size`). The initial failure and fix are inferred from geometry; no GUI reproduction was run. |
| Scrollbar could lose hit priority to snapped pane divider. | Addressed in source; execution pending. | `host/pointer.rs` checks the topmost scrollbar hit before resize bands, with `scrollbar_wins_over_snapped_divider_resize_band` added. No GUI reproduction was run. |

A locally enqueued `SetScroll` can still be rejected asynchronously after a target epoch changes. This is an existing shared wheel/history protocol limitation and was not treated as a new finding for this scoped UI change. The reviewer did not run Cargo or contact the daemon.

## Evidence and limitations

- Read the requested diff, surrounding layout, input, transport and server capture/export code; inspected the new scrollbar tests.
- Existing `target/pane-scrollbar-tests.log` reports 394 tests passed, but predates the final fixes; it is not independent execution evidence for those fixes. The lead is running affected checks.
- GUI, daemon integration, release build, full suite and final post-fix tests: NOT_RUN by this reviewer.
- Odin `project_analysis(crewdesk)`: project configured; backend not probed by that call.
- Odin `find_symbol(scroll_to, app.rs)`: found `impl App/scroll_to` through Rust LSP.
- Odin `get_diagnostics_for_file(terminal.rs)`: current LSP document returned zero diagnostics; not a build proof.
- Odin `find_referencing_symbols(impl App/scroll_to)`: backend error, symbol not found; no reference result claimed.
- Odin `call_hierarchy` at `scroll_to`: returned empty hierarchy with index completeness unproven.

## Review Summary

| Severity | Count | Status |
| --- | --- | --- |
| CRITICAL | 0 | pass |
| HIGH | 0 | pass |
| MEDIUM | 0 | pass |
| LOW | 0 | pass |

Agent Role: Reviewer
Instruction File: D:/CrewDesk/AGENTS.md; D:/CrewDesk/agents/reviewer/AGENTS.md
Assigned Task: Independent static review of pane scrollbar geometry, hit routing and history behavior.
Files Modified: docs/team/pane-scrollbar/code-review.md only.
Tests Executed: None by reviewer; inspected existing test log.
Verification Results: Scoped source review complete; reported fixes verified by inspection only. Final affected tests and native GUI acceptance remain pending.
Unresolved Issues: No unresolved high-confidence code findings; execution evidence for final fixes not yet available to this reviewer.
Handoff Notes: Lead owns the final affected checks and release decision. The requesting lead specified Terra for this task; reviewer model identity was not independently verified.

APPROVE
