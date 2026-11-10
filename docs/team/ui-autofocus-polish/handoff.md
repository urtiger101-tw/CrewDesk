# AutoFocus and sidebar polish

Task brief: fix the unclickable AutoFocus control, distinguish sidebar agents by
colour, and soften component corners. The main agent implements this user request.

Owned scope: `src/desktop_acme/{chrome.rs,chrome_statusbar_tests.rs,theme.rs,
sidebar.rs,sidebar_tests.rs,terminal.rs,view.rs}`, focused host/backend tests if needed,
and this task directory. Preserve unrelated changes and running services.

Plan: reproduce the missing AutoFocus hit target, connect the existing action,
retain backend-confirmed state, add readable identity colours alongside state
colours, and increase shared corner radii including snapped pane frames.

Acceptance: AutoFocus hit targets stay within the visible status bar and dispatch
one toggle; identity colours remain readable in both themes; pane geometry and
terminal cell mapping are unchanged. Validate focused Rust tests, fmt and clippy;
perform one independent review. Native GUI acceptance requires working desktop
automation; do not equate scene/unit checks with live GUI evidence.

## Implementation

- `chrome.rs`: register the existing `ToggleAutofocus` action on the visible
  portion of the status chip and draw hover/press feedback. Keep the displayed
  mode tied to the daemon response. The original status chip had no hit target.
- `sidebar.rs`, `theme.rs`: stable identity accents for Codex (blue), Claude
  (orange), agy/Antigravity (purple), Sigma (green), Gemini (pink), OpenCode
  (gold), with deterministic fallback colours. Colour the name and icon; retain
  separate working/blocked/done state colours and text.
- `theme.rs`, `terminal.rs`: shared radii 6/10/14/18 logical pixels; rounded
  snapped and free pane frames/body backgrounds. Preserve terminal grid geometry.
  `view.rs` only updates the stale square-corner comment/test name.

## Verification evidence (2026-11-10)

| Check | Result | Evidence |
| --- | --- | --- |
| Regression before fix: `cargo +1.96.1 test --locked --lib autofocus_chip_is_clickable_in_both_languages_and_modes` | Expected FAIL | `left: []`, `right: [ToggleAutofocus]`; 0 passed, 1 failed |
| `cargo +1.96.1 test --locked --lib desktop_acme::` | PASS | 377 passed, 0 failed; 4.00s. Other workspace crates had zero matches and are not counted as verification. |
| `cargo +1.96.1 fmt --all --check` | PASS | exit 0 |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS | exit 0; finished in 27.87s |
| Independent focused `cargo +1.96.1 test --locked --lib autofocus` | PASS | Reviewer reported 10 passed; see `review.md` for own evidence and environment. |
| `cargo +1.96.1 test --locked -p crew --test pane_autofocus -- --nocapture` | PASS | 1 passed, 0 failed; 27.60s. Private endpoint, state directory and owned PID; `target/ui-autofocus-integration.log`. |
| Native automation `agent-desktop status` | BLOCKED | `PERM_DENIED: IO error: private file DACL grants an untrusted principal` |
| Live GUI click / screenshot / visual acceptance | NOT_RUN | Native automation unavailable; no permission or global configuration changes. |
| Hosted CI / full isolated workspace suite | NOT_RUN | Focused scope; no remote or full-suite run. |
| `cargo +1.96.1 build --locked --release --bin crewdesk` | PASS | exit 0; optimized build finished in 6m 20s; `target/ui-autofocus-release.log`. |
| `target/release/crewdesk.exe --version` | PASS | `crewdesk-hub 0.9.0` (the GUI executable delegates argument mode to the shared CLI). |
| Independent review | APPROVE | `review.md`; no confirmed blocking finding. |
| `git diff --check` | PASS | No whitespace errors. |

Human acceptance: component scene tests, pointer dispatch, contrast and backend
integration pass; real GUI acceptance remains NOT_RUN. Agent acceptance: the
existing backend command and isolated daemon focus flow pass. Control acceptance:
tests use an owned endpoint, existing GUI/hubs remain running, no commit/push or
global setting changes.

## Delivery status

Release GUI: `D:/CrewDesk/target/release/crewdesk.exe`, 23,090,176 bytes, built
2026-11-10 13:33:21 +08:00. SHA-256:
`C932568B3A698813E6C97D17B1F2066CE4D64AAD8481D9B9F477111F50EB35DF`.
This task rebuilt the GUI binary; sibling CLI/hub binaries were not rebuilt.
Production daemon/protocol code is unchanged.

The observed running GUI (PID 1236) still uses
`target/test-main/release/crewdesk.exe`; existing hubs (PIDs 23136 and 31884)
remain running from that directory. The isolated test daemon exited. No desktop
control session was acquired because the initial status probe failed.
To use the candidate, close the current GUI window and launch the new executable;
the unchanged hub does not need a restart. No commit, push or deployment occurred.
Unrelated pre-existing untracked files were preserved.

Agent Role: Implementer (main agent)
Instruction File: agents/implementer/AGENTS.md; root AGENTS.md; user Fix-First instructions
Assigned Task: AutoFocus click fix, sidebar agent colours, rounded components
Files Modified: 8 Rust files listed above; this handoff. Reviewer owns review.md.
Tests Executed: RED regression, 377 desktop tests, 1 isolated focus integration test, fmt, clippy, release build, CLI version check; independent reviewer checks in review.md
Verification Results: All selected final checks PASS; independent review APPROVE
Unresolved Issues: Live native GUI acceptance BLOCKED by agent-desktop private-file DACL error; hosted CI/full suite NOT_RUN
Handoff Notes: Candidate executable built; running GUI not switched; no commit/push/restart
