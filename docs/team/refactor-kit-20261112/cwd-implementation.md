# FIX-CWD implementation

## Plan and scope

Reproduce the missing launch directory at the existing startup/API boundary, then capture the Local GUI caller's cwd before its connection worker starts and forward it in the existing WorkspaceCreate field. Keep existing workspaces and LAN defaults. Validate in the assigned isolated Cargo target. This is the authorized bug fix, not the pending behavior-preserving refactor.

Worktree: `D:/CrewDesk/target/refactor-kit-20261112/worktrees/cwd`.
Base: `8ae8a243df93df70f47b0fd38ea9d65c505a3a11`.
Build target: `D:/CrewDesk/target/refactor-kit-20261112/build-cwd`.

## Changes

- `src/desktop_backend.rs:309`: private startup accepts the captured cwd and uses it in WorkspaceCreate only when SessionList is empty.
- `src/desktop_backend.rs:368`: with_target captures current_dir on its caller thread for Local before spawning the worker; LAN supplies None.
- `src/desktop_backend.rs:404`: move the captured value into the connection worker and startup call.
- `src/desktop_backend/tests.rs:110`: a reusable private IPC fixture reads actual framed API requests through production startup -> api_call -> connect_to. It responds to SessionList and WorkspaceCreate without starting any daemon or pane.
- Three regressions at lines 168, 184 and 196 verify the new-workspace cwd, no create for an existing workspace, and the unchanged hub default when no Local cwd is supplied.

Production diff is +10/-3; tests add 97 lines. Exact diff: `D:/CrewDesk/target/refactor-kit-20261112/cwd-evidence/change.diff`.
No public signature, API/JSON type, protocol framing, persisted schema, dependency, shell configuration or process lifecycle change. The changed startup signature is private. Only the two assigned source files are modified in the worktree. No Git mutations were performed.

## RED evidence

Before production edits, the regression called the original startup function and traversed its actual private IPC request path. Only its call plumbing changed afterward to supply the new private argument; the expected cwd assertion was retained.

Command (disposable pwsh process, task-specific private CrewDesk paths/socket, disabled session/native roots, isolated Cargo target):

```text
pwsh -NoProfile -File D:/CrewDesk/target/refactor-kit-20261112/cwd-evidence/run-targeted.ps1 -Filter desktop_backend::tests::startup_ -Log D:/CrewDesk/target/refactor-kit-20261112/cwd-evidence/red.log
```

Underlying command:

```text
cargo +1.96.1 test --offline --locked -p crew --lib desktop_backend::tests::startup_ -- --test-threads=1
```

Actual output:

```text
running 2 tests
test desktop_backend::tests::startup_creates_first_workspace_in_gui_launch_directory ... FAILED
test desktop_backend::tests::startup_preserves_existing_workspace_without_creating_another ... ok
assertion `left == right` failed
  left: None
 right: Some("D:\\CrewDesk\\target\\refactor-kit-20261112\\worktrees\\cwd")
test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 1446 filtered out; finished in 0.00s
cargo_exit=101
```

Full output: `D:/CrewDesk/target/refactor-kit-20261112/cwd-evidence/red.log`.

## GREEN and affected verification

The supervisor's inspected `run_checks.py` runner preserves the real USERPROFILE/Cargo/Rustup locations and creates private homes/socket/config/temp/session roots. The initial RED lib tests used their explicit fixture endpoint; no default endpoint or child daemon was used.

```text
python D:/CrewDesk/target/refactor-kit-20261112/run_checks.py --project D:/CrewDesk/target/refactor-kit-20261112/worktrees/cwd --target D:/CrewDesk/target/refactor-kit-20261112/build-cwd --label cwd-green -- test --offline --locked -p crew --lib desktop_backend::tests::startup_ -- --test-threads=1
exit_code: 0
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 1446 filtered out; finished in 0.00s

python D:/CrewDesk/target/refactor-kit-20261112/run_checks.py --project D:/CrewDesk/target/refactor-kit-20261112/worktrees/cwd --target D:/CrewDesk/target/refactor-kit-20261112/build-cwd --label cwd-backend -- test --offline --locked -p crew --lib desktop_backend:: -- --test-threads=1
exit_code: 0
test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 1431 filtered out; finished in 0.01s

rustfmt +1.96.1 --edition 2024 --config skip_children=true --check src/desktop_backend.rs src/desktop_backend/tests.rs
rustfmt_check_exit=0

git diff --check -- src/desktop_backend.rs src/desktop_backend/tests.rs
diff_check_exit=0
```

GREEN full output and exact command JSON: `D:/CrewDesk/target/refactor-kit-20261112/runs/cwd-green-ace4d475/command.log` and `result.json`.
Affected-scope output and exact command JSON: `D:/CrewDesk/target/refactor-kit-20261112/runs/cwd-backend-2c1cb54a/command.log` and `result.json`.
Formatting/diff-check logs: `D:/CrewDesk/target/refactor-kit-20261112/cwd-evidence/fmt-check.log` and `diff-check.log`.
Formatting was applied only to the two owned files, with skip_children=true; no unrelated files were formatted.

## Acceptance and limits

- Human: native GUI launch from a separate directory and actual pane process cwd are NOT_RUN in this implementation slice.
- Agent: PASS for actual startup/API request propagation and protected existing-session/hub-default cases. The fixture is an API peer, not a real daemon/PTY, and does not establish downstream shell behavior by itself.
- Control: no service restart, binary replacement, dependency installation, Git mutation or global configuration edit. Before/after observation retained all four existing GUI/hub process IDs; inventories are in `cwd-evidence/processes-before.json` and `processes-after.json`.
- Full fmt, workspace Clippy, complete isolated suite, native GUI/PTY smoke, independent review and remote CI: NOT_RUN by this implementer; integration/final checks and the required independent review remain supervisor responsibilities.
- Refactoring technique ID: N/A (authorized bug fix).

## Shared report block

```text
Agent Role: Implementer (FIX-CWD)
Instruction File: D:/CrewDesk/AGENTS.md; agents/implementer/AGENTS.md; docs/team/refactor-kit-20261112/cwd-brief.md; brief.md revision 2; behavior-contract.md
Assigned Task: Preserve the Local GUI launch directory in first-workspace startup without changing existing workspaces or LAN defaults.
Files Modified: src/desktop_backend.rs; src/desktop_backend/tests.rs; external cwd-implementation.md report; scratch evidence under target/refactor-kit-20261112 only.
Tests Executed: RED startup 2 tests (1 failed, 1 passed), exit 101; GREEN startup 3 passed, exit 0; desktop_backend scope 18 passed, exit 0; owned rustfmt check exit 0; diff-check exit 0.
Verification Results: PASS scoped automated regression/affected tests and formatting; the RED failure was cwd None versus the actual caller cwd. Public API/protocol/schema unchanged. Existing GUI/hub process IDs unchanged.
Unresolved Issues: Native GUI/pane cwd acceptance, complete CI checks and independent review are NOT_RUN by this implementer.
Handoff Notes: Exact diff/logs and source lines above. Main agent integrates; no commits or Git mutations made. Other work preserved. No subagents launched.
```
