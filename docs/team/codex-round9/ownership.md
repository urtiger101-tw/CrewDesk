# Round 9 ownership and dispatch

Task revision: 1; repo D:\CrewDesk; shared dirty main worktree, existing rounds 1–8 preserved.
No worktree/branch operations: current brief overrides package worktree defaults.
Root Codex is lead implementer. Claude owns acceptance, integration and any commit.

| Task | Owner | Exclusive write scope | Dependency |
|---|---|---|---|
| T1 geometry | t1_geometry (team_rust_engineer, GPT-6.1 Sol xhigh) | src/desktop_acme/geometry.rs; t1-report.md | baseline |
| T1 review | reviewer (team_independent_reviewer, GPT-6.1 Terra xhigh) | review-t1.md only | T1 implementation |
| T2 clipboard | t2_clipboard (team_rust_engineer, GPT-6.1 Sol xhigh) | src/clipboard.rs; t2-clipboard-report.md | T1 accepted |
| T2 app integration | root | src/desktop_acme/app.rs, src/desktop_acme/host.rs; t2-report.md | T1 accepted |
| T2 review | reviewer | review-t2.md only | T2 implementation |
| T3 phase 1 | root | src/desktop_acme/theme.rs, palette.rs, canvas.rs; t3-report.md | T2 review |
| T3 phase 2 | t3_sidebar (team_desktop_engineer, GPT-6.1 Sol xhigh) | src/desktop_acme/sidebar.rs, sidebar_tests.rs, model.rs, host.rs (chrome_model only) | phase 1 review; host lease transferred from root |
| T3 phase 3 | root | src/desktop_acme/chrome.rs, terminal.rs, chrome_tests.rs | phase 2 review |
| T3 phase 4 | root | src/desktop_acme/chrome.rs, chrome_tests.rs | phase 3 review |
| T3 reviews | reviewer | review-t3-phase1.md through review-t3-phase4.md only | each phase implementation |
| Evidence / final integration | root | ownership.md, dispatch-plan.md, final-report.md, handoff.json, evidence/*, shots/*; scoped target/round9-* scratch | all stages |

File paths without prefix in production scope above are under src/desktop_acme. Report names are under docs/team/codex-round9.
Reviewer is independent of all production authors, with a scoped Rust/code review responsibility. No additional overlapping reviewer chain.
No protocol/daemon edits; no dependencies. Never build target/release or stop existing release processes.
Only isolated GUI/daemon process IDs may be stopped. Raw Ctrl+V policy remains OWNER DECISION and is not implemented.

Phase 1 scope clarification: root also owns chrome.rs titlebar language button for the first production use of the new Ghost kind. No other actor owns chrome.rs. All phase transitions remain serialized after independent review.

Phase 2 lease begins after review-t3-phase1.md APPROVE. t3_sidebar owns sidebar.rs, sidebar_tests.rs, model.rs, host.rs plus necessary canvas.rs UiAction entry variants, chrome.rs Settings/Machines entry dialog rendering and chrome_tests.rs compatibility/hit tests. Root does not edit those files during this lease. Settings reuses existing language/font/snap actions; Machines is a clear entry point to the existing machine workflow, no network execution. Root retains app/clipboard/reports/evidence only. Lease returns to root after phase2 review.

Phase 2 final source APPROVE (review-t3-phase2.md). Its source lease ends. Root now owns phase3 chrome.rs, chrome_tests.rs, terminal.rs and canvas.rs (icon ghost rendering only); no other author writes these files. Phase3 uses ChromeModel.agents optional metadata for tab glyphs; no model/host/protocol expansion needed. Header cwd remains unavailable and is omitted as allowed by the plan.
Phase3 also owns theme.rs for one shared animated state-glyph mapping used by tabs and pane headers (no token changes).
Phase3 root also owns host.rs tests only for the confirmed state-hover pointer repaint regression; production pointer routing remains unchanged.
Phase3 host.rs lease includes the working animation timer visibility condition and its regression, since tab/header animations remain visible when sidebar is closed; idle/unfocused/modal remain event-driven.

Phase4 begins after review-t3-phase3.md APPROVE. Root exclusively owns chrome.rs/chrome_tests.rs for bounded decorative visible-agent state dots; branch is omitted because current PaneMeta/GuiState supplies no cwd/branch and UI-thread subprocesses are prohibited. No other file owner is active.

Final handoff: all phase leases are closed; production sources frozen after phase4 gates and before full-suite execution. Root owns only report/evidence/handoff finalization and cleanup; reviewer may append the final visual supplement in review-t3-phase4.md. No production changes are authorized by this finalization note.
