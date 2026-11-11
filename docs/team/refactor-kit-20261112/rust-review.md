# Independent Rust review

Candidate: six-file working-tree diff against `8ae8a243df93df70f47b0fd38ea9d65c505a3a11`. I did not implement the reviewed changes. No prior Rust-review report for this task exists; previous-finding disposition: N/A.

No blocking findings. Source-level conclusions:

- `src/desktop_backend.rs:309` creates a workspace only when the session list is empty. `:368` captures the local process cwd and explicitly supplies `None` for LAN; `:404` moves that value to the worker. The downstream `src/workspace.rs:487` and `src/server/spawn.rs:100` paths consume and validate the cwd. The tests exercise framed API requests for first workspace, existing workspace and `None`; the recorded pre-fix test fails on `None` versus the launch cwd. The independent full suite passed these cases. The reported native before/after test is supplementary evidence, not an independently repeated GUI test.
- `src/desktop_sessions.rs:1499` adds the single version `0.167.1` to the existing allowlist. `:1525` retains parent identity, exact dependency/alias version, platform identity/version/OS/CPU and PE architecture checks. The new test verifies the actual alias-shaped fixture and rejects wrong identity, version and PE architecture; existing 0.166.0/0.167.0 tests remain. The old allowlist necessarily rejects the new fixture before resolving its package; the implementation report also records a pre-fix `NativeVersion` failure. `src/desktop_sessions.rs:783`, `crates/crewdesk-sessions/src/lib.rs:626`, and `src/server/desktop/resume.rs:13` retain source/cwd revalidation, separate argv/cwd and nonce reservation/deduplication. The native probe test still asserts deleted-cwd rejection, exact arguments, no shell injection and duplicate nonce delivery; it now uses 0.167.1 metadata.
- `src/server/autofocus.rs:120` copies the same four config fields and millisecond conversions formerly constructed inline. The three original call sites remain at their prior execution points, after the same guards and in the same order relative to candidate/viewer reads. The diff changes no autofocus tests.

Independent checks, Rust 1.96.1, Windows, isolated target and private test environment:

| Command | Result |
| --- | --- |
| `cargo +1.96.1 check --locked --workspace` | PASS, exit 0 |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS, exit 0; `target/refactor-kit-20261112/runs/review-clippy-faf275cc/command.log` |
| `cargo +1.96.1 fmt --all --check` | PASS, exit 0 |
| `cargo +1.96.1 test --locked --workspace --no-fail-fast -- --test-threads=1` | PASS, exit 0; 1614 passed, 0 failed, 6 ignored, 26 nonempty suites; `target/refactor-kit-20261112/runs/review-tests-bc565e3e/command.log` |
| `git diff --check 8ae8a243df93df70f47b0fd38ea9d65c505a3a11` | PASS, exit 0 |

Odin call: `project_analysis(project="crewdesk")` returned `INVALID_ARGUMENT: Unknown configured project: crewdesk`. No Odin semantic result is claimed; source and callers were inspected directly. No configuration or service was changed. Six SHA-256 hashes were independently rechecked against `target/refactor-kit-20261112/integrated-source-hashes.json`: all match. Unrelated untracked cleanup script remains outside the review scope. Review assumes green remote CI and resolved merge conflicts where applicable; remote CI is NOT_RUN. Physical sidebar click and interactive vendor model session are NOT_RUN; ignored tests are not passing tests.

Agent Role: Independent Rust reviewer
Instruction File: `AGENTS.md`; `agents/reviewer/AGENTS.md`; `docs/principles.md`; `review-brief.md`; `behavior-contract.md`
Assigned Task: Review the six-file integrated startup cwd, native resume and autofocus changes.
Files Modified: `docs/team/refactor-kit-20261112/rust-review.md` only; isolated Cargo test artifacts under `target/`.
Tests Executed: check, Clippy, fmt, full isolated workspace tests and diff check as above.
Verification Results: all checks exit 0; six candidate hashes match; no blocking findings.
Unresolved Issues: Odin project unavailable; physical GUI click, interactive vendor session and remote CI NOT_RUN; six ignored tests.
Handoff Notes: Approval applies to the recorded six-file hash set; preserve the separate bug-fix and refactor boundaries.

APPROVE
