# Final integrated verification

Base: `8ae8a243df93df70f47b0fd38ea9d65c505a3a11`. Candidate is the current six-file integrated working-tree diff. Source SHA-256 values are recorded in `target/refactor-kit-20261112/integrated-source-hashes.json` and matched after the full gate. No source changes after testing.

Environment: Windows x86_64 MSVC, Rust/Cargo 1.96.1. Private product/config/home/socket paths, serial tests, separate Cargo target `target/refactor-kit-20261112/build-session`. User installed binaries untouched.

| Check | Result | Evidence |
|---|---|---|
| `cargo +1.96.1 fmt --all --check` | PASS, exit 0 | Integrated candidate; no format edits needed |
| `git diff --check` | PASS, exit 0 | Integrated source diff |
| `cargo +1.96.1 build --locked --workspace --bins` | PASS, exit 0, 49.98 seconds | `target/refactor-kit-20261112/runs/integrated-build-0dc37b83/command.log` |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS, exit 0, 88.1 seconds | `target/refactor-kit-20261112/runs/integrated-clippy-625cb396/command.log` |
| `cargo +1.96.1 test --locked --workspace --no-fail-fast -- --test-threads=1` | PASS, exit 0, 344.6 seconds | `target/refactor-kit-20261112/runs/integrated-tests-f91804a0/command.log` |

Full suite: **1614 passed, 0 failed, 6 ignored**, across 26 nonempty suites. 7 empty binary/doc harnesses are not counted as passing tests. Ignored cases remain unverified. This is functional test execution, not a performance benchmark.

## Regression and contract evidence

- FIX-CWD: old startup API regression failed with cwd None; 3 startup and 18 backend tests passed after correction. Actual isolated native GUI, PowerShell and native child all use a Chinese/space-containing launch directory; old build fell back to user home. See `native-verification.md`.
- FIX-SESSION: old 0.167.1 alias resolution failed NativeVersion; 34 focused session tests passed with one existing ignored measurement, and native ConPTY probe passed. Explicit version support only; wrong identity/version/architecture and deleted cwd remain rejected.
- RF-AUTOFOCUS: technique 026; before/after 17 targeted tests passed, no failures/ignores, 81 test/fixture hashes unchanged within the isolated refactor slice. Bugfix test changes are separate and intentional. Scope checker accepted exactly the two refactor files.
- Public API/JSON/protocol/schema/dependencies unchanged. Private startup signature changed to carry cwd; Local behavior corrected, LAN and existing-workspace behavior preserved. Config policy reads/conversions and call ordering unchanged.
- Full candidate write-set exactly six source/test files, with task documents separately owned. Selected secret-pattern scan found no matches; unrelated cleanup script remains untracked and excluded.

## Remaining gates and unverified items

- Independent Rust review: APPROVE, no blocking findings; see `rust-review.md`. Independent check, Clippy, fmt and full suite also passed (1614 passed, 0 failed, 6 ignored). Task-local runner static review APPROVE is in `runner-review.md`.
- Remote CI: NOT_RUN; workflows are manual/budget-opt-in or PR-gated, and no hosted run was dispatched or claimed.
- Actual sidebar physical GUI click: NOT_RUN, complete native UIA snapshots expose zero actionable refs. Pointer/action unit coverage and native process probe coverage are reported separately.
- Interactive vendor model session: NOT_RUN; no paid model inference used for acceptance.
- Release build and installation/replacement: NOT_RUN; not part of requested commit/push delivery.
- Native GUI control session ended; owned test GUI/daemons exited; four original user GUI/hub/wrapper process identities remained present.

Agent Role: Supervisor / integrated verification
Instruction File: agents/supervisor/AGENTS.md; atw-verification-router; atw-verify-build-test
Assigned Task: integrated candidate gate and native acceptance
Files Modified: task evidence/report only during verification
Tests Executed: commands above plus native before/after smoke
Verification Results: PASS automated gate and local startup cwd; listed items NOT_RUN
Unresolved Issues: listed NOT_RUN scopes only; source commits recorded in handoff.md
Handoff Notes: review this exact source hash set; keep bugfix/refactor commits separate
