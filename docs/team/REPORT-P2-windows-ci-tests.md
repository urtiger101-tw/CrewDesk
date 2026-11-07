# P2 — hosted Windows CI test isolation fixes

Base: `e38f8fe1204e634dc0f8bdf6f3c2bb816ac50771`, branch `fix/hosted-ci-linux-deps`, plus the scoped working-tree changes. Windows local execution uses Rust 1.96.1 and locked dependencies.
Source hashes and raw local evidence: `target/p2-windows-ci/`. No hosted CI run, git add/commit/stash/checkout/push, GUI edit, or user-process termination was performed.

## Root causes and evidence

### inbox_cli

**Confirmed fixture identity collision.** Hosted `tests.log:948,973` retains exactly the same root for two concurrent tests: `crewdesk-inbox-360-1794071298582069700`. The old allocator used only the parent test-binary PID plus `SystemTime::now().as_nanos()`, then `create_dir_all`. Formatting a clock read as nanoseconds does not make it unique; both tests therefore shared the directory, socket, state, config, and inbox.

The independent tests both create workspace `crew-codex`; product code correctly rejects the duplicate (`src/workspace.rs:498-503`). Hosted log `:927-940` shows that `name_taken` is the workspace collision, not an agent rename problem. A panicking sibling's Drop stops the shared daemon; this explains the other thread's truncated framed response (`failed to fill whole buffer`, `:952-965`; `src/proto.rs:84,90`). That shutdown ordering is source-supported inference: the downloaded artifacts do not contain the retained daemon log needed to establish exact scheduling.

### pane_host_lost

**Non-exclusive fixture identity.** Its old directory likewise used only PID plus wall-clock time. Hosted `tests.log:1008-1011` confirms `create_dir` failed with Windows error 183 / `AlreadyExists`. Concurrent active tests all allocate through this constructor. The log does not retain the colliding path, so another same-tick test versus a stale directory cannot be distinguished directly. The deterministic regression reproduces both the same-tick collision and stale-candidate reuse; the fix handles both.

### pane_utf8

**Shared probe-file ownership race, supported by the log and deterministic allocator reproduction.** All three concurrent tests used PID plus wall-clock time to name a `.ps1`; each ProbeFile Drop removed that filename. A fast test could therefore delete the script another test was about to execute. Hosted `tests.log:1075-1079` shows PowerShell started successfully but reported `CommandNotFoundException` for the missing probe path. It is not evidence of a profile, execution-policy, encoding, or slow-start failure. The artifact lacks both allocation traces, so the precise interleaving remains inferred.

## Fix and deterministic RED/GREEN

Changed only:

- `tests/common/unique_temp.rs` (new): PID/time plus an atomic per-process sequence; reserve with exclusive `create_dir`, retry only `AlreadyExists`, and retain contextual diagnostics for other failures.
- `tests/inbox_cli.rs`, `tests/pane_host_lost.rs`: derive the socket and all fixture paths from the successfully reserved directory.
- `tests/pane_utf8.rs`: reserve separate probe/server directories; each ProbeFile owns its root, script, and nested home. Drop removes only that root. Bootstrap sockets derive from that unique root using the required `crewdesk-` namespace.

No product code, dependency, existing assertion, test timeout, or ignored-test policy changed. Fixed peer/workspace names remain intact.

Deterministic RED: the allocator was first extracted with the old PID/time behavior. With a fixed timestamp, 16 concurrent allocations produced **1** directory; a restarted sequence reused a pre-existing directory. Both regressions failed (**0/2**, test exit **101**), without starting a test daemon. The guardian recorded unchanged protected identity and no new project survivors. Evidence: `target/p2-windows-ci/red/`.

GREEN retains both regressions: roots and derived sockets are distinct, deleting one root leaves the other probe scripts readable, and an existing sentinel survives a stale-candidate retry. They run inside each affected binary. The first real run also caught an invalid socket prefix in the initial patch; it was corrected before the final runs. Final targeted evidence: `target/p2-windows-ci/green-final/`.

## Default-thread stress results

Each command ran **20 times**, without `--test-threads`; the stress child removes any inherited `RUST_TEST_THREADS` override. All runs use private local state and the packaged refusal-only legacy `crew.exe` guard.

| Binary | Command | Result | Active tests per invocation |
| --- | --- | --- | --- |
| inbox_cli | `cargo +1.96.1 test --locked --test inbox_cli` | **20/20 PASS** | 7 passed |
| pane_host_lost | `cargo +1.96.1 test --locked --test pane_host_lost` | **20/20 PASS** | 5 passed; 1 existing ignored |
| pane_utf8 | `cargo +1.96.1 test --locked --test pane_utf8` | **20/20 PASS** | 5 passed |

Per-run output, duration, command, exit code, and protected-process observations: `target/p2-windows-ci/stress/{inbox_cli,pane_host_lost,pane_utf8}.json` and their numbered `.log` files. The known simultaneous host/shell-loss boundary remains ignored; it is not counted as passing execution.

## Local verification and control

- `cargo +1.96.1 build --locked --bins`: **PASS** (fixture/package preparation).
- `cargo +1.96.1 fmt --all --check`: **PASS**.
- `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`: **PASS**.
- `cargo +1.96.1 test --locked --workspace --all-targets --no-fail-fast`: **FAIL**, exit **101**; **912 passed, 1 failed, 5 ignored**. All three requested integration binaries pass in this full run too. The separate failure is described below; the full-suite gate is not marked PASS.

`scripts/crewdesk_ci.py` does not exist. The actual `.github/workflows/crewdesk_ci.py` explicitly supports disposable hosted runners only, so the authorized Cargo fallback runs locally instead. We did not impersonate hosted-runner environment variables or dispatch a workflow.

All local test batches use the existing `scripts/crewdesk_guarded_checks.ps1`, explicit private namespaces, and a verified local package directory. Its read-only before/after doctor observations compare the original daemon's PID/start time/executable. The 60 stress invocations also check the identities of all eight pre-existing crew/CrewDesk processes. The full-run failure retained a stable protected identity and no new project survivors, so the existing guardian released its block normally. Validation receipt: `target/p2-windows-ci/validation/receipt.json`.

Final read-only inventory confirms all **8** baseline process identities remain unchanged, no CrewDesk process remains from this worktree, and no guardian block remains. Evidence: `target/p2-windows-ci/process-preservation.json`. Final source hashes still match the files exercised by the 20-run stress loops.

Independent Sol diagnosis and Terra code review were read-only; the review's socket-prefix finding was resolved and rechecked: **APPROVE**. Reviewer did not rerun tests. The implementer owns the recorded execution evidence.

## Additional full-suite finding for the lead

The sole full-run failure is `api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted`, at **`src/api/pane/submit.rs:880`**: expected `submitted`, received `unconfirmed` with `composer_target_not_confirmed`. This source file is unchanged by this task, and the changed integration-test helpers are not part of the library unit-test binary.

Diagnostic command: `cargo +1.96.1 test --locked --lib api::pane::submit::tests::bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted -- --exact --nocapture`, repeated **20/20 PASS** under the same local guardian. Evidence: `target/p2-windows-ci/submit-isolated.json` and `diagnostic-submit/receipt.json`. The synthetic Windows fixture echoes a 280-character prompt byte-by-byte and submits with a 250 ms settle; load-sensitive fixture timing is a hypothesis, not a confirmed cause. That separate test/source remains unchanged for lead follow-up. Isolated success does not erase the full-run failure.

**NOT_RUN:** hosted Windows-2025 rerun (requires explicit paid-minutes approval), hosted Linux rerun, release packaging, and native GUI acceptance. Local Windows results establish the exercised isolation and cleanup behavior, not a hosted CI pass.
