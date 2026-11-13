# Independent review of the status bar and sidebar session launch

Reviewed the candidate on `codex/sidebar-session-launch-version` over `bed58fa66abd28f47a2358367fa65ec1de67214f`. The reviewer did not author the candidate. The scoped diff has no unmerged index entries and passes `git diff --check`. No actionable defects were found in the candidate. Final delivery depends on the applicable CI and merge requirements. The supervisor is recording the actual remote check state.

## Findings and acceptance

| Requirement | Result and evidence |
|---|---|
| Package version and status bar | The `crew` manifest and lock entry both carry 0.10.1. The status bar draws the compile-time version in the muted foreground against the right inset. Layout gives the label an explicit measured width and leaves the existing AutoFocus hit target in the clipped bar. Status dots and shortcut text use the remaining width. The visibility calculation leaves at least an ellipsis width for an active notice. The 0.10.1 scene test passed at the host's 720 logical pixel minimum in English and Traditional Chinese with 100 agents, with and without a warning. |
| Exact Codex compatibility | The production diff adds 0.168.0 for `CodexRollout`, with the established zero PE revision normalization. 0.166.0, 0.167.0 and 0.167.1 remain in the allowlist. The 0.168.1 negative check and older alias identity and architecture tests passed. The same bounded package checks still verify matching parent and platform identity/version, the exact Windows x64 alias, canonical containment and PE architecture. The existing direct executable path checks PE identity and version before applying the same profile allowlist. |
| One-click launch and pane focus | The current host pointer test passed and sends one `GuiAction::Resume` with `new_tab: false`. The isolated Windows native integration test passed on the 0.10.1 candidate. It exercises a valid session, a deleted cwd and a replayed nonce. Grid snapshots show the original and resumed panes in the original tab and the newest resumed pane focused before and after foreground resize. |
| Source, cwd and argv | The daemon resolves the opaque key against its own store scan. The shared resume boundary rechecks source identity, session ID, local canonical cwd and the verified native profile. The test captures the process cwd and the distinct arguments `resume`, session ID, `-C` and cwd from a native x64 fixture. Its final record count proves the duplicate nonce did not start an extra process. |
| Control and live work | The real-store probe resolved one Codex and one Claude launch plan using read-only store access. This review used a private fixture daemon for executable behavior evidence. Real vendor launch and native GUI observation by the reviewer are NOT_RUN. An already running Hub retains its loaded executable version until restarted. Deployment verification belongs to the supervisor. |

The supervisor observed an installed OpenCode 1.19.5 with `--session` support, a `session` table and a zero-byte WAL sidecar in its live store. The candidate retains the existing 1.19.3 profile and the sidecar refusal. OpenCode 1.19.5 activation remains outside this fix and was NOT_RUN.

## Verification evidence

- Reviewer ran isolated `cargo +1.96.1 check --locked --workspace` with exit 0. `target/refactor-kit-20261112/runs/sidebar-session-review-check-bd9d6572/result.json`.
- Reviewed raw exit-0 results from the shared candidate gate for `cargo +1.96.1 fmt --all --check`, `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`, and `cargo +1.96.1 build --locked --workspace --bins`. Run directories `sidebar-session-format-9677726e`, `sidebar-session-clippy-531a5fb9`, and `sidebar-session-debug-binaries-61b29247` under `target/refactor-kit-20261112/runs`.
- Inspected the shared candidate test log and exit-0 result for `cargo +1.96.1 test --locked --workspace --no-fail-fast` in `target/refactor-kit-20261112/runs/sidebar-session-workspace-tests-88bb54c3`. The aggregate recorded 1,618 passed, 0 failed and 6 ignored across 33 test result sections. The status-bar, host pointer, previous alias and exact-version checks are individually recorded as passing. The Windows native resume target passed its single test.
- Read the fixture's before-fix log in `target/refactor-kit-20261112/runs/session-red-a8563137/command.log`, where the valid 0.168.0 launch was rejected, and its passing final scoped run in `target/refactor-kit-20261112/runs/session-final-32a0235b/command.log`.
- Independently inspected installed npm package metadata and PE headers without launching Codex. The parent is `@openai/codex@0.168.0`, the alias is `npm:@openai/codex@0.168.0-win32-x64`, and the platform package identifies itself as `@openai/codex@0.168.0-win32-x64` with `win32` and `x64`. The executable at the fixed vendor path has DOS and PE signatures and machine type `0x8664`. Its SHA-256 is `ad8296f7d95eea56bc4bab33cef025eb000340a7252ddb83dd41041ebcc65d0b`.
- Inspected the supervisor's `target/session-sidebar-20261114/read-only-session-probe.rs` and `real-store-resume-probe.log`. The two positive results check the executable file, directory, executable basename and agent's resume subcommand without spawning the agent. Exact ID and cwd delivery have separate native fixture evidence.

## Odin calls

| Call | Result |
|---|---|
| `project_analysis(crewdesk)` | Read-only configured Rust project, trace `9f7a6b18-edb3-4d95-bee5-caa45645d5bb`. |
| `find_symbol(desktop_sessions.rs, compatible)` | One exact LSP symbol, trace `46b3a871-6c16-4296-806e-7b66efcde07a`. |
| `find_symbol(chrome.rs, statusbar)` | One exact LSP symbol, trace `e4cdcf6a-8ff4-4c0d-b5b7-4fd28ecbbd7d`. |
| `find_referencing_symbols(desktop_sessions.rs, compatible)` | References in the direct native and npm resolvers and two tests, trace `5f0c7793-1ef4-47d9-8669-37949745b0cb`. |
| `call_hierarchy(desktop_sessions.rs, compatible, incoming)` | Same production callers and tests, trace `80beb801-e321-4588-93b6-357212fd8c34`. |
| `get_diagnostics_for_file(desktop_sessions.rs)` | Current diagnostics with four configuration hints, zero errors and zero warnings, trace `d21fba5f-2ce0-4cb3-a460-35457fed92b6`. |
| `get_diagnostics_for_file(chrome.rs)` | First request cancelled by rust-analyzer with retry requested. Retry returned current clean document diagnostics, trace `c67e0184-636a-4c3e-befe-0f4527208ef7`. |

## Reviewed source SHA-256

```text
03d42094cf3bc2c777edc4517bb00aa12388c040ab06c6b6f5f8c187a279618b  CHANGELOG.md
9cc781ef1b801a1fd50bf8484a6c3928a6441435e18d1aae72c12e1fefff1f61  Cargo.toml
ba603a57143bd09daf6b459c9fb9ed36cf4bf4df563e2653a2999c9ed359fb40  Cargo.lock
460dee3ff599feab12f5ddcb3036875446dafc496746a7b07f977f53afb2ac1e  src/desktop_acme/chrome.rs
13af0840e17a7eed7103c18de18c404f4fafd2edddab55632564c4eb7d16029e  src/desktop_acme/chrome_statusbar_tests.rs
99adb574390a945bbf512b9b24f73b7301e529d796ba7432971f8de48abc5ac8  src/desktop_sessions.rs
569c26153b9dcb214e5485fdc4ea53a3ca6a58f98fe591039a98f34ce13d8025  tests/crewdesk_native_resume.rs
```

```text
Agent Role: Reviewer
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: Independent review of CrewDesk 0.10.1 status bar and sidebar native resume
Files Modified: docs/team/sidebar-session-launch/review.md
Tests Executed: Independent isolated Cargo check. Inspected shared format, Clippy, build and test results.
Verification Results: Isolated check, format, Clippy, debug bin build and workspace tests passed. No candidate defects found.
Unresolved Issues: Real GUI and vendor launch NOT_RUN by reviewer. OpenCode 1.19.5 remains outside the fix.
Handoff Notes: Apply the actual remote CI and merge requirements for delivery. Preserve the running Hub and active panes during replacement.
```

APPROVE
