# Claude quota compact — CLI/HUD implementation report

## Plan

Launch a native Claude child in the current pane with a one-process `--settings` overlay; retain the selected status-line attributes and forward its stdin bytes to the original command. Add a manual PostCompact hook. Forward only the quota/session fields to the hub with an invocation token and allow the hub to handle writes asynchronously.

## Changes

- `src/integrations/claude_compact.rs`: `run`, per-session overlay and native process registration/cleanup; `status [pN]`; silent internal status and PostCompact hooks; detached report worker with a bounded registration-race retry; Windows PowerShell-encoded wrapper usable from Git Bash or PowerShell; user/project/local status-line precedence.
- Tests `sample_requires_five_hour_and_valid_values`, `status_line_uses_highest_precedence_without_losing_attributes`, and `windows_hook_command_round_trips_bytes_through_both_shells`.
- Original settings and original HUD command are read but not rewritten. Claude inherits stdin/stdout/stderr. Existing `--settings` / `--setting-sources` arguments are rejected because their effective status-line precedence cannot be safely combined here. The native executable must be on PATH; shims are not accepted.
- The report process is separate from the HUD process, so waiting for hub RPC does not hold up the HUD. Early reports retry only `invalid_token` for two seconds. If a status process is terminated before it can start its report worker, that sample can be lost; subsequent samples can still report. Whether a particular Claude release kills descendants as a group is not established.

## Evidence

- `cargo +1.96.1 test --locked --lib integrations::claude_compact::tests -- --nocapture`: PASS, 2 tests (sample and settings) before the final worker change.
- `cargo +1.96.1 test --locked -p crew --lib integrations::claude_compact::tests::windows_hook_command_round_trips_bytes_through_both_shells -- --nocapture`: PASS, 1 test. A fake native executable with spaces and a single quote in its path round-tripped binary bytes including CRLF, ANSI escape and `0xff` via both Windows PowerShell and Git Bash. No model was called.
- An independent standalone Python/Rust fake-executable probe also returned identical bytes through both shells.
- `cargo +1.96.1 fmt --all --check`: FAIL while other owners were editing: shared `src/integrations.rs`, `src/lib.rs`, and `src/api/pane/submit.rs` needed formatting; owners were notified. My file was formatted subsequently.
- `cargo +1.96.1 test --locked -p crew --lib integrations::claude_compact::tests -- --nocapture`: PASS after the detached-worker change; 3 passed, 0 failed. Supervisor runs workspace Clippy and final checks.
- Official contracts: https://code.claude.com/docs/en/statusline (rate_limits.five_hour, stdin, shell behavior); https://code.claude.com/docs/en/hooks#postcompact (manual matcher, session_id and trigger); https://code.claude.com/docs/en/settings (settings precedence).

## Limitations / handoff

- Managed settings and `disableAllHooks` can override or disable the overlay; such Claude policy may prevent observation. Outside Windows, local project settings at a Git repository/worktree root may differ from the launch directory. Runtime changes such as `/cd` may also change Claude's effective project settings; the relay snapshots the initial statusLine. These cases have not been verified against a real Claude session.
- No real Claude model, live user configuration modification, live hub/pane, release build, or production service restart was used. Full fake-Claude-to-hub flow and cancellation behavior require the supervisor's isolated integration checks.

Agent Role: Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: CLI/HUD relay for Claude five-hour quota compact
Files Modified: src/integrations/claude_compact.rs; docs/team/claude-quota-compact/cli-report.md
Tests Executed: focused Cargo unit tests and standalone Windows fake shell probe above
Verification Results: three targeted tests passed after final worker adjustment; workspace formatting check failed due to concurrent shared changes
Unresolved Issues: final integrated tests, Clippy, managed settings, cancellation behavior and real Claude runtime remain unverified
Handoff Notes: supervisor owns routing, shared files, final checks, review, and delivery; stop by exiting Claude; status via `crewdesk-hub integration claude-compact status [pN]`.


## Review follow-up

- Windows-only run preflight; reject `-p` and `--print`. Windows Claude reads project and local settings from the launch directory, including inside Git subdirectories, per the official settings reference. Added root/subdirectory and non-Git coverage.
- Select the original HUD shell inside the status hook using inherited Claude environment; detect Git Bash from explicit valid `CLAUDE_CODE_GIT_BASH_PATH`, PATH Git directories, standard Program Files and per-user Git installations, falling back to PowerShell. Added shell-selection coverage. Propagation of settings `env` through an actual Claude session remains NOT_RUN.
- Relay a timestamped session-only Observe event when a valid session ID appears without five-hour quota; Report also carries the hook startup timestamp. This timestamp records hook execution, not when Claude generated the sample.
- Source was rustfmt formatted after changes; final targeted tests and workspace checks delegated to supervisor on the combined candidate.

## Fast HUD relay follow-up

- Windows `hook_command` emits an unquoted direct executable path only when Git Bash is detected and the absolute drive path contains safe ASCII characters. It normalizes `\\?\` drive paths to forward-slash form; UNC, special characters, dot traversal and trailing-dot components retain the encoded PowerShell fallback. PostCompact explicitly selects the documented `shell: bash` for the Git Bash path. PowerShell-only environments and unsafe executable paths use the existing encoded command. No global Claude settings were modified.
- Initial attempted direct command through PowerShell failed the fake-byte test: the child received empty stdin. The implementation was restricted to Git Bash and the existing encoded PowerShell fallback retained.
- `cargo +1.96.1 test --locked -p crew --lib integrations::claude_compact::tests::windows_safe_hook_path_uses_fast_direct_command -- --nocapture`: PASS, 1 passed, 0 failed; real Git Bash executed a fake executable and preserved CRLF, ANSI and non-UTF-8 bytes. The test also asserts drive/verbatim normalization and fallback for UNC, unsafe paths, traversal and PowerShell-only selection. The test itself took 115.25s under observed host load.
- The existing fallback byte test passed before this change; it was not rerun in this follow-up. Real configured Claude hooks and full workspace checks are assigned to the supervisor. Detection assumes the launcher and Claude discover the same Bash installation.
