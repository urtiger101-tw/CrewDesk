# Scoped independent review — New pane and context menus

Reviewed 2026-11-10 by the assigned independent Reviewer (`gpt-6.1-sol`, xhigh).
I did not implement these changes. Only this report was edited.

## Decision and findings

No confirmed blocking correctness, target-routing, cancellation or minimum-window
regression was found in the current task diff. Earlier AutoFocus/colour/radius
changes were preserved and excluded from this new review.

| Previous finding | Disposition |
| --- | --- |
| Context-menu review | First review; no previous finding |
| Prior AutoFocus review | APPROVE, no outstanding finding; not re-reviewed |

- `src/desktop_acme/chrome.rs:192`: New Pane reserves a measured toolbar slot
  before tab-width allocation. The bilingual 720px minimum-window test checks
  non-overlap with the active tab, new-tab controls, overflow and caption area.
  A Host press/release test confirms exactly one `GuiAction::NewPane`.
- `src/desktop_acme/host/pointer.rs:119`: right-click opens the contextual menu
  before terminal press handling, records no terminal press and preserves focus
  and selection. The Host test verifies no paste request or backend input on
  opening, and verifies Escape dismissal. The existing backdrop swallows an
  outside click; the associated Host test verifies no backend operation.
- `src/desktop_acme/host/actions.rs:46`: copy, paste and pane creation use the
  selected pane ID. Copy is enabled only for that pane's nonempty selection.
  Paste resolves its `GridTarget` and the text clipboard service sends the stored
  target directly (`host/clipboard.rs:18`), preserving asynchronous target
  binding through image/file-to-text fallback. Existing backend paste handling
  rejects stale daemon/grid targets. Context actions do not require a focus
  change to complete first.
- `src/desktop_backend/send.rs:159`: `NewPaneAt` verifies the explicit pane is
  present and maps it to the existing `GridAction::NewPane`; ordinary New Pane
  continues using the active pane. The focused backend test covers both routes
  and rejects a missing explicit pane without enqueueing an operation.
- `src/desktop_acme/menu.rs:144`: enabled states are recomputed at selection;
  closing panes/tabs and renaming tabs retain existing confirmation/dialog flows.
  Context menu placement at the bottom-right of the 720x440 minimum window is
  bounded in both languages. Ctrl+V still requests bracketed text paste through
  the existing key path.

## Reviewer-owned verification

All commands ran from `D:/CrewDesk` with toolchain 1.96.1. Focused test processes
cleared inherited Crew-related variables; the first context run additionally
used an owned private home/config/state/socket under ignored `target/`.

| Check | Result |
| --- | --- |
| `cargo +1.96.1 check --locked` | PASS, 20.91s including build-lock wait |
| `cargo +1.96.1 fmt --all --check` | PASS |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS, 21.09s including build-lock wait |
| `cargo +1.96.1 test --locked -p crew --lib context_` | PASS, 8 tests; includes 3 unrelated matching unit tests |
| `cargo +1.96.1 test --locked -p crew --lib desktop_acme::host::tests::chrome_menu` | PASS, 18 tests |
| `cargo +1.96.1 test --locked -p crew --lib clipboard_text_and_path_fallback_keep_the_requested_pane` | PASS, 1 test |
| `cargo +1.96.1 test --locked -p crew --lib new_pane_button_fits_the_minimum_window_in_both_languages` | PASS, 1 test |
| `cargo +1.96.1 test --locked -p crew --lib pasted_text_is_sent_as_a_bracketed_paste` | PASS, 1 test |
| `git diff --check` and conflict-marker search in scoped Rust files | PASS / no markers |
| Full workspace tests, release build, native GUI/OS clipboard acceptance, hosted CI | NOT_RUN by this reviewer |

Test filters overlap; their counts are not a unique-test total. The implementer's
broader test/build results are separate evidence. Review assumes required CI
becomes green and merge conflicts remain resolved; it does not assert hosted CI
success or installation of the candidate into the running app.

## Odin calls and capability results

All calls used project `crewdesk`; no write, restart or shell tool was invoked.

| Call | Actual result |
| --- | --- |
| `project_analysis(max_evidence=3,sample_files=1)` | Live structure/configuration; Rust backend configured; no backend started by this call; write/shell/inspection/debug disabled |
| `find_symbol(menu_rows,menu.rs,exact)` | Found real LSP function `menu_rows`, lines 144-226 |
| `find_referencing_symbols(menu_rows,menu.rs)` | Empty locations; not proof that no callers exist |
| `get_diagnostics_for_file(host/pointer.rs)` | Current, version-verified pull diagnostics, 0 findings; explicitly `clean_build_proven=false` |
| `call_hierarchy(menu.rs,line=143,character=14,incoming)` | Returned real incoming calls from `menu_items`, `menu_rect`, `menu`, and a menu test; explicitly `index_complete_proven=false` |

Semantic lookup and call hierarchy were available. Reference-query completeness
remains unproven; source inspection and observed Cargo results also support the
review. No missing capability was represented as a successful verification.

## Lightweight acceptance

- Human: simulated Host interaction, routing and minimum-window bounds PASS;
  actual native clicking, popup appearance and OS clipboard access NOT_RUN.
- Agent: existing typed action/wire routing retained and targeted mapping tested.
- Control: close confirmations remain; opening/dismissing menus is inert; no
  restart, publication, destructive action, source edit or git mutation occurred.

Agent Role: Reviewer, independent and read-only
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: One scoped review of visible New Pane and right-click copy/paste/pane operations
Files Modified: docs/team/ui-context-menu/review.md only
Tests Executed: check, fmt, workspace/all-target clippy, focused context/Host/clipboard/Ctrl+V/min-window tests, diff and conflict checks
Verification Results: All reviewer-owned checks PASS; no confirmed blocking finding
Unresolved Issues: Native GUI/OS clipboard and hosted CI NOT_RUN; Odin reference/index completeness unproven
Handoff Notes: Preserve prior approved UI work; no source changes, git mutations, service restarts, subagents or R15 brief access

APPROVE
