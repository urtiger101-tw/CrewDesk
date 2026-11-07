# TASK P2 (Codex GPT-6.1-Sol xhigh): diagnose and fix the three CrewDesk test binaries that fail on hosted Windows CI

Worktree: `D:\CrewDesk-ci-fix`, branch `fix/hosted-ci-linux-deps` (HEAD e38f8fe). Work only in this worktree.
Note: p1 (Sigma) is editing the GUI in a different worktree (`D:\CrewDesk-gui-input`); do not touch `ui/` or `src/desktop_slint/`.

## Context
CrewDesk hosted CI (workflow_dispatch, `allow_hosted_minutes=true`, **paid minutes — do not trigger it**) run 42393406940 failed. Logs are downloaded to `target/ci-logs-42393406940/` (`crewdesk-ci-logs-windows-2025/tests.log`, `receipt.json`; the ubuntu folder too). The Linux controller-fixture failures are already fixed in e38f8fe (serde key order). Still failing on **hosted Windows** (never ran before because tests used to stop at the first failure; now `--no-fail-fast`):
1. `tests/inbox_cli.rs`: errors `name_taken` and `failed to fill whole buffer`.
2. `tests/pane_host_lost.rs:90`: `Os { code: 183, kind: AlreadyExists }`.
3. `tests/pane_utf8.rs:143`: PowerShell output timeout.
`tests/client_nesting.rs` passed on hosted Windows after 694104c (60 s deadline).

## Required
1. For each binary: read the failing test and the code under test, read the exact log lines, and state the **root cause** (shared state between tests or processes, fixed names/ports/pipes/temp paths, parallel test threads, runner differences such as a missing PowerShell profile/execution policy, slower hosts, encoding). Reproduce locally where possible, e.g. `cargo test --test inbox_cli -- --test-threads=8` repeated, or by simulating the runner difference. Record the reproduction or explain why it cannot be reproduced.
2. Fix the root cause (prefer making tests isolated and deterministic: unique per-test names/dirs, bounded waits with diagnostics, no reliance on host profile). If the product code has a real bug (for example a name collision that a user could hit), fix the product and say so. Do not weaken assertions or just raise timeouts without evidence.
3. Run, locally on Windows, each of the three binaries **20 times in a loop** (and with default test threads) after the fix, and the full `python scripts/crewdesk_ci.py` local equivalent if it exists without hosted minutes (otherwise `cargo test --all-targets --no-fail-fast`), and `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`.

## Hard rules
- TDD/RED evidence where a deterministic reproduction exists; otherwise a stress reproduction count before and after.
- No git add/commit/stash/checkout/push. No new dependencies. Do not start any hosted CI run. Do not kill the user's running `crew.exe` / CrewDesk processes; any server you start in tests must use its own socket/state and be closed.

## Report
Write `docs/team/REPORT-P2-windows-ci-tests.md`: per binary root cause + evidence, fix, files changed, stress results (N/N), commands and results, what remains unverified (hosted Windows rerun = NOT_RUN until the user approves minutes). End your final message with a line containing only `P2 DONE`.
