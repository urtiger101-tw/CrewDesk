# RF-AUTOFOCUS implementation report

Status: READY_FOR_INDEPENDENT_REVIEW. Approved option A; technique **026 Extract Function** only.
Base: `8ae8a243df93df70f47b0fd38ea9d65c505a3a11`.
Worktree: `D:/CrewDesk/target/refactor-kit-20261112/worktrees/autofocus`.

## Plan and completed change

1. Read the worktree root/implementer instructions, brief, task card, protected behavior contract, diagnosis, execution/catalog skills and verification workflow.
2. Establish GREEN targeted baseline before source edits; freeze tests and fixtures.
3. Extract one reusable internal config-to-Policy constructor, replace exactly three constructions at their original program points, inspect diff and run the allowlist checkpoint.
4. Rebuild sibling binaries and run the same targeted checks; verify frozen test hashes and hand off for independent review/final integration checks.

Changed production files only:

- `src/server/autofocus.rs:120`: add `pub(super) fn policy_from_config(cfg: &crate::config::Config) -> Policy`; use it at `State::autofocus_update` line 239 and `State::queued_autofocus_target` line 335.
- `src/server/desktop.rs:343`: use `autofocus::policy_from_config` at the existing `State::desktop_autofocus_update` construction point.

```text
src/server/autofocus.rs | 23 +++++++++++------------
 src/server/desktop.rs   |  7 +------
 2 files changed, 12 insertions(+), 18 deletions(-)
```

The helper is shared by the three exact approved sites. It copies mode/scope and applies the same `Duration::from_millis` conversions in the original field order. No caching or additional validation was introduced. Both files retain CRLF.

## Before/after contract comparison

- Existing public/internal declarations are unchanged; the only added declaration is server-internal `pub(super) policy_from_config`.
- Each call borrows the current `self.cfg` at the original construction point and returns the same four copied policy fields; no configuration snapshot is moved or retained.
- Early returns for mode Off, missing clients/viewers and queued-target lookup remain at their original positions. Candidate/viewer collection, locks, queue updates, timestamps, effects and policy-decision calls are unchanged.
- Existing error/log/protocol/serialization/security/persistence/dependency paths are untouched. This slice contains no bug fix or feature.
- `verify-structure.py` exit **0**: byte-for-byte comparison against the saved originals confirms that the only source transformation is the approved helper plus the three replacements; existing declarations and CRLF match expectations.

## Baseline and candidate commands

Toolchain: cargo `1.96.1 (356927216 2026-06-26)`, rustc `1.96.1 (31fca3adb 2026-06-26)`, Python `3.14.7`.
Both runs use `CARGO_TARGET_DIR=D:/CrewDesk/target/refactor-kit-20261112/build-autofocus`, `CARGO_BUILD_JOBS=2`, private task-local HOME/product/config/state/log/socket/plugin/XDG/Codex/Claude/OpenCode/TMP paths, the real Windows USERPROFILE and existing Cargo/Rustup homes, target debug on PATH, and matching CREWDESK_TEST_PACKAGE_BIN. Inherited CREW/CREWDESK/TMUXLIKE controls were removed. Tests run serially.

Entry points, each exit **0**:

```powershell
& 'D:/CrewDesk/target/refactor-kit-20261112/autofocus-evidence/run-targeted.ps1' -Phase baseline
& 'D:/CrewDesk/target/refactor-kit-20261112/autofocus-evidence/run-targeted.ps1' -Phase candidate
```

The baseline finished GREEN before the only source edit. The table records the exact Cargo commands executed in each phase.

| Command | Baseline exit | Candidate exit | Candidate output |
|---|---:|---:|---|
| `cargo +1.96.1 build --locked -p crew --bin crewdesk-hub --bin crewdesk-cli` | 0 | 0 | PASS |
| `cargo +1.96.1 test --locked -p crew --lib autofocus -- --test-threads=1` | 0 | 0 | test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 1434 filtered out; finished in 0.74s |
| `cargo +1.96.1 test --locked -p crew --lib server::desktop::tests::native_composition_and_tui_typing_share_the_existing_focus_guard -- --exact --test-threads=1` | 0 | 0 | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1445 filtered out; finished in 0.00s |
| `cargo +1.96.1 test --locked -p crew --lib server::desktop::tests::native_jump_records_dwell_and_consumes_only_the_selected_edge -- --exact --test-threads=1` | 0 | 0 | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1445 filtered out; finished in 0.00s |
| `cargo +1.96.1 test --locked -p crew --lib server::desktop::tests::disabling_global_focus_clears_native_pending_edges_without_ansi_clients -- --exact --test-threads=1` | 0 | 0 | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1445 filtered out; finished in 0.00s |
| `cargo +1.96.1 test --locked -p crew --lib server::desktop::tests::queue_refresh_replaces_stale_generations_and_preserves_independent_viewer_edges -- --exact --test-threads=1` | 0 | 0 | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1445 filtered out; finished in 0.00s |
| `cargo +1.96.1 test --locked -p crew --test pane_autofocus -- --test-threads=1` | 0 | 0 | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 27.30s |
| `cargo +1.96.1 fmt --all --check` | 0 | 0 | PASS |

Each phase executes **17 non-skipped tests: 12 + 1 + 1 + 1 + 1 + 1**, with zero failures and zero ignored tests. `pane_autofocus` passed baseline in 27.46s and candidate in 27.30s using its owned private fake-agent endpoint.

Coverage rationale:

- `priority_modes_scope_stale_occupants_optout_and_focused_targets` checks Off/Blocked/On behavior, Window/Session/All scope, queue ranking and stale/focused candidates.
- `exact_typing_and_dwell_thresholds_and_all_viewer_guards` checks the 2499/2500ms idle and 3999/4000ms dwell boundaries and shared-viewer guards.
- Config defaults/aliases/key overrides and the two native-enable tests exercise current config and scheduler behavior, including Off/Blocked modes and pending-order preservation.
- Four exact desktop tests add composition/TUI typing protection, jump dwell/consumption, mode-off clearing without ANSI clients, and stale-generation/independent-viewer queue preservation.
- The integration fake-agent flow checks attention edges, queued notification/release behavior and absence of terminal input injection.

Full exact outputs are preserved in `D:/CrewDesk/target/refactor-kit-20261112/autofocus-evidence/baseline-*.log`, `candidate-*.log` and both `*-summary.json` files.

## Scope checkpoint and frozen tests

```powershell
git diff --check
python 'C:/Users/eda/.refactor-agent-team-kit/tools/check_scope.py' --manifest 'D:/CrewDesk/docs/team/refactor-kit-20261112/autofocus-task.json'
python 'D:/CrewDesk/target/refactor-kit-20261112/autofocus-evidence/verify-structure.py'
```

All exit **0**. Scope output: `SCOPE CHECK: PASS (2 changed/untracked paths; 2 allow patterns)`.
Frozen test/fixture inventory: **81 files, all SHA-256 hashes unchanged**. Full inventories are `test-hashes-before.json` and `test-hashes-after.json`. Selected hashes (identical before/after):

| File | SHA-256 |
|---|---|
| `src/server/autofocus/tests.rs` | `54C3C50131EE5F0FFAABB6B7CA2D24BBF5CC042F8CB36BD52A2506B3307D90E5` |
| `src/server/desktop/tests.rs` | `694FFF624F607619958D4F887C343B0D7A8976386700470EFB351E892AA96D0A` |
| `tests/common/mod.rs` | `E0062C3544EAED18AF3DCCC67A8E15F6CA34BA710FA7F25CFA100510B883C840` |
| `tests/fixtures/autofocus_agent.py` | `4D43B7649E4DB0C58732A5CCEC75DE9AB995B9BB128D59738403A447B1628C57` |
| `tests/pane_autofocus.rs` | `71D8AA6FA6F8BBC37A09CAEECC1F7195AD73E9E35D12FC4DBD05F4E7FAD6FA0C` |

Final worktree status:

```text
M src/server/autofocus.rs
 M src/server/desktop.rs
```

Only the two allowed source files are changed inside the worktree. The assigned implementation report is outside the worktree; runner, backups, hashes, patch and verbose logs are under ignored task `target/` artifacts. Existing tests, fixtures, dependencies, generated code, public contracts and all other production paths remain unchanged.

## Unverified scope and handoff

- Independent reviewer findings: **NOT_RUN by this implementer**; supervisor owns the separate read-only review.
- Full isolated workspace test suite, full workspace/all-target Clippy and remote CI: **NOT_RUN**, reserved for supervisor integration/final gate.
- Actual GUI interaction/visual acceptance: **NOT_RUN**. Evidence here is source comparison, library tests and private fake-agent integration.
- No Git mutation, service/global configuration change, running application replacement, dependency installation or subagent invocation was performed.
- No unexplained command/test failures occurred. Early discovery queries for absent optional paths returned nonzero and were resolved by locating the actual runner/kit paths before execution; these were not test/build failures.

Human: source contract preserved; live GUI acceptance remains unverified. Agent: private fake-agent integration passed in both phases. Control: changes stayed in the approved allowlist and private test endpoints; live services and user state were not selected.

## Rollback

The isolated patch is `D:/CrewDesk/target/refactor-kit-20261112/autofocus-evidence/autofocus.patch`. The supervisor can discard only this worktree's uncommitted two-file diff, or apply this exact patch in reverse if these files still match the candidate:

```powershell
git -C 'D:/CrewDesk/target/refactor-kit-20261112/worktrees/autofocus' apply --reverse 'D:/CrewDesk/target/refactor-kit-20261112/autofocus-evidence/autofocus.patch'
```

Rollback was **NOT_RUN**. Stop on a patch conflict; preserve unrelated work. After an eventual isolated commit, revert only that refactor commit.

```text
Agent Role: Implementer / crewdesk_autofocus_refactor
Instruction File: AGENTS.md; agents/implementer/AGENTS.md; autofocus-brief.md; autofocus-task.json; behavior-contract.md
Assigned Task: RF-AUTOFOCUS option A; technique 026 only
Files Modified: src/server/autofocus.rs; src/server/desktop.rs; assigned autofocus-implementation.md report
Tests Executed: baseline 17/17 passed; candidate 17/17 passed; sibling hub/CLI builds and fmt checks exit 0
Verification Results: GREEN targeted baseline and candidate; scope PASS; exact structural transformation PASS; 81 test/fixture hashes unchanged
Unresolved Issues: independent review, full integration tests/Clippy/CI and live GUI acceptance NOT_RUN by implementer
Handoff Notes: uncommitted isolated worktree diff ready for supervisor review/integration; no protected contract drift observed; rollback patch saved
```
