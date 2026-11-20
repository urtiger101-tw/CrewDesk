# Round 3 Implementer B Report — G1 Input Guard & G2 Handoff Cap

## Outcome

- **Verdict:** Complete. G1 (Input guard) and G2 (Handoff cap) are implemented in worktree `F:\CrewDesk-r3b` (branch `r3/guard`) with all required unit and CLI tests passing and all four required checks executed via `crewdesk-cargo.sh`.
- **Checks:** `fmt --all --check` PASS (exit 0), `clippy --locked --workspace --all-targets -- -D warnings` PASS (exit 0), `build --locked --workspace --bins` PASS (exit 0), `test --locked --workspace --no-fail-fast` PASS except the 3 documented baseline failures in `tests/plugin_pane_path.rs` (0 new failures).
- **Unresolved:** None blocking. Five tiny (1–2 line) supporting hunks outside the brief's explicit list were required for compilation/teardown (`EventKind::TaskGuard`, `Task.handoff_base: 0` in 2 struct literals, `guard.pane_removed(pid)` on pane close, and `guard` human-output formatting in `src/lib.rs`); none overlap with Implementer A's files. Noted under Deviations and Handoff Notes for supervisor review on merge.

## Plan

1. **G1 (Input guard):**
   - Build `src/guard.rs` (`Request`, `Hold`, `GuardState`, `CommandPolicy`, `admit`, `handle`), `src/guard/rules.rs` (shell command tokeniser and 6 rule matchers), `src/guard/cli.rs` (`guard` CLI parser, `--json` detection, human-readable formatter, `HELP`), and `src/guard/tests.rs`.
   - Wire `GuardState` onto `server::State` (`src/server.rs`), drop holds on pane close (`src/server/teardown.rs`, `src/server/panes.rs`), insert `Request::Guard` immediately before `Request::DryRun` in `src/api/mod.rs`, call `guard::admit` at the top of `api::handle`, expose `"held"` in `pane_json`, route `"guard"` in `src/api/cli/mod.rs` and `src/lib.rs`, register `guard.*` methods in `src/bridge.rs`, add `guard-commands = block|off` in `src/config.rs`, and add hold/pause checks in `src/claude_compact.rs` and `src/api/pane/submit.rs`.
   - Update `docs/crewdesk-cli.md` and add `tests/guard_cli.rs`.
2. **G2 (Handoff cap):**
   - Add `Task.handoff_base: u32` with `#[serde(default, skip_serializing_if = "is_zero")]` in `src/collab/schema/task.rs` and initialize `0` in `Task` literals.
   - Add `EventKind::TaskGuard` (`"collab.task.guard"`) in `src/collab/schema/event.rs`.
   - Add `MAX_HANDOFFS = 6` enforcement in `CollabState::offer_ready` (`src/collab/scheduler.rs`) and reset `handoff_base = offers` in `HumanOp::Resume` (`src/collab/human.rs`).
   - Add the 3 required tests in `src/collab/tests.rs`.

## Files and Functions Changed

### New files
- `src/guard.rs` (392 lines): `CommandPolicy`, `Request`, `Hold`, `GuardState` (`pane_removed`, `is_blocked`, `held_json`), `admit`, `admit_state`, `handle`.
- `src/guard/rules.rs` (374 lines): `check`, `split_commands`, `unwrap_command`, `check_command`, `git_subcommand`, `check_git_push`, `check_git_reset`, `check_git_clean`, `check_rm`, `check_powershell_remove_item`, `check_rd`.
- `src/guard/cli.rs` (305 lines): `HELP`, `parse`, `wants_json`, `format_human`, `run_human`.
- `src/guard/tests.rs` (607 lines): G1 unit and handler tests.
- `tests/guard_cli.rs` (275 lines): CLI integration tests for usage errors (exit 2), `guard check`, hold/release/status in human + `--json` + `api serve` bridge modes.

### Modified files
- `src/lib.rs`: added `mod guard;`; routed `guard` without `--json` through `guard::cli::run_human` and appended `guard::HELP` to API help output.
- `src/server.rs`: added `guard: crate::guard::GuardState` to `State`, `test_state()`, and `run()`.
- `src/server/teardown.rs`: called `self.guard.pane_removed(pid)` in `State::remove_pane`.
- `src/server/panes.rs`: called `self.guard.pane_removed(pid)` in `State::remove_orphan_leaf`.
- `src/api/mod.rs`: added `Request::Guard(crate::guard::Request)` before `Request::DryRun`; added `"held": st.guard.held_json(pid)` in `pane_json`; called `crate::guard::admit(shared, &req)?;` at the top of `handle`; dispatched `Request::Guard`.
- `src/api/cli/mod.rs`: added `"guard"` to `API_COMMANDS` and routed `"guard"` in `dispatch`.
- `src/bridge.rs`: added `guard.hold`, `guard.release`, `guard.pause-all`, `guard.resume-all`, `guard.status`, `guard.check` to `METHODS`.
- `src/config.rs`: added `guard_commands: crate::guard::CommandPolicy` (`#[serde(alias = "guard-commands")]`, default `Block`) and `"guard-commands"` handling in `Config::set`.
- `src/claude_compact.rs`: added `!st.guard.is_blocked(pane)` to `ready`.
- `src/api/pane/submit.rs`: added `st.guard.is_blocked(pane)` checks in `submit_claude_compact` (before paste and before Enter) and `submit_with_settle` (before Enter).
- `src/collab/schema/task.rs`: added `is_zero` and `Task.handoff_base: u32` with `#[serde(default, skip_serializing_if = "is_zero")]`.
- `src/collab/schema/event.rs`: added `EventKind::TaskGuard` -> `"collab.task.guard"`.
- `src/collab/tasks.rs`: initialized `handoff_base: 0` in `CollabState::create`.
- `src/collab/adapters/mod.rs`: initialized `handoff_base: 0` in test helper `task`.
- `src/collab/scheduler.rs`: added `pub const MAX_HANDOFFS: u32 = 6` and pause + single `collab.task.guard` emission in `offer_ready`.
- `src/collab/human.rs`: set `task.handoff_base = task.offers` on `HumanOp::Resume`.
- `src/collab/tests.rs`: added the 3 G2 tests.
- `docs/crewdesk-cli.md`: documented `guard` commands, human vs `--json` output, responsibility-check caveat, `guard-commands`, journal events, and `error.code` rows (`guard_paused`, `pane_held`, `command_blocked`, `forbidden`).

## Implementation per Spec Item & Tests

### G1 — Input guard
- **CLI & Bridge:** `guard hold <pN> [--reason T]`, `guard release <pN>`, `guard pause-all [--reason T]`, `guard resume-all`, `guard status`, `guard check <text>`. Human-readable output by default, `--json` prints `{"result": ...}`, usage errors exit 2. All 6 `guard.*` methods exposed in `bridge.rs`.
- **Wire & Compatibility:** `Request::Guard(crate::guard::Request)` placed immediately before `Request::DryRun` (which stays the last variant).
- **Authorization:** `hold` and `pause-all` allowed from any caller (fail-safe); `release` and `resume-all` return `forbidden` when `caller` (`CREWDESK_PANE_ID`) is set. Documented in `src/guard.rs`, `guard::HELP`, and `docs/crewdesk-cli.md` as a responsibility check, not authentication.
- **State & Teardown:** `GuardState { paused_all, held }` stored on `server::State` (no statics), in memory only, dropped on `remove_pane` / `remove_orphan_leaf`. Exposed in `pane_json` as `"held": {"reason", "since_ms"} | null` and in `guard status --json` as `{"paused_all", "held": [{pane, reason, since_ms}], "commands": "block"|"off"}`.
- **Admission & Rules:** `guard::admit` runs once at top of `api::handle` for `PaneSendText`, `PaneSendKeys`, `PaneRun`, `PaneSubmit`, `AgentSendKeys`, `AgentPrompt` (resolving agent targets to panes). `DryRun` is not checked; direct `write_pane` human typing is untouched. `submit_claude_compact`, `claude_compact::ready`, and `submit_with_settle` also check `st.guard.is_blocked(pane)`. Command rules (`git-push-force`, `rm-rf`, `remove-item-recurse-force`, `rd-s`, `git-reset-hard`, `git-clean-force`) apply to `PaneRun`, and to `PaneSendText`/`PaneSubmit` only when both `Pane::agent` and `detected_agent` are `None`. Controlled by `guard-commands = block|off` (default `block`, runtime `set`). Journal records `guard.hold`, `guard.release`, `guard.pause_all`, `guard.resume_all`, and `guard.blocked {pane, rule}` (never the command text).
- **Tests (all passed):**
  - `guard::tests::held_pane_refuses_every_api_input_variant`
  - `guard::tests::pause_all_refuses_input_and_resume_restores`
  - `guard::tests::release_from_agent_pane_is_forbidden`
  - `guard::tests::hold_is_dropped_when_pane_closes`
  - `guard::tests::rules_match_force_push_and_rm_rf_variants`
  - `guard::tests::rules_ignore_force_with_lease_and_prose`
  - `guard::tests::agent_prompt_text_is_not_rule_checked`
  - `guard::tests::older_daemons_reject_guard_variant`
  - `guard::tests::guard_config_defaults_to_block_and_accepts_set_and_toml`
  - `guard::tests::claude_compact_respects_hold_and_pause_all`
  - `tests/guard_cli.rs::guard_usage_errors_exit_2_without_starting_a_daemon`
  - `tests/guard_cli.rs::guard_check_and_hold_lifecycle_work_in_human_json_and_bridge_modes`

### G2 — Handoff cap
- **Schema:** `Task.handoff_base: u32` with `#[serde(default, skip_serializing_if = "is_zero")]`; untouched stores omit `handoff_base` and serialize byte-identically; legacy stores without `handoff_base` load with `0`.
- **Scheduler & Human Resume:** `MAX_HANDOFFS = 6`. `offer_ready` checks `offers.saturating_sub(handoff_base) >= MAX_HANDOFFS`, sets `task.paused = true`, updates `updated_ms`, and emits `collab.task.guard {task_id, reason: "max_handoffs", offers}` once. `HumanOp::Resume` sets `task.handoff_base = task.offers`.
- **Tests (all passed):**
  - `collab::tests::offer_loop_pauses_at_max_handoffs`
  - `collab::tests::human_resume_grants_a_fresh_budget`
  - `collab::tests::store_without_handoff_base_still_loads`
  - Existing `inbox_cli` / `tests/fixtures/collab/b-v1.fixtures.json` tests (7 passed; 0 failed).

## Verification Commands & Results

All commands were executed via the isolated wrapper in `F:\CrewDesk-r3b`:

1. `R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh fmt --all --check`
   - Result: **PASS** (`FMT_EXIT=0`, no diff).
2. `R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings`
   - Result: **PASS** (`CLIPPY_EXIT=0`, `Finished dev profile [unoptimized + debuginfo] target(s) in 0.55s`, 0 warnings).
3. `R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh build --locked --workspace --bins`
   - Result: **PASS** (`BUILD_EXIT=0`, `Finished dev profile [unoptimized + debuginfo] target(s) in 0.39s`).
4. `R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh test --locked --workspace --no-fail-fast`
   - Result: **PASS (baseline-only failures)** (`TEST_EXIT=101` due solely to the 3 baseline failures in `-p crew --test plugin_pane_path`: `fresh_panes_get_enabled_paths_and_record_their_own_snapshots`, `confirm_before_bindings_prepare_paths_when_confirmation_is_disabled`, `restored_panes_resolve_the_current_plugins_and_keep_saved_path_overrides`).
   - `crew` unit tests: `1630 passed; 0 failed; 5 ignored` (all 10 `guard::tests::*` and all 3 new `collab::tests::*` passed).
   - `tests/guard_cli.rs`: `4 passed; 0 failed`.
   - Every other integration test target and workspace crate (`crewdesk-proto`: 30 passed; `crewdesk-sessions`: 20 + 2 + 4 + 13 passed) passed with 0 failures.

## Deviations & Supporting Hunks

- **Supporting hunks outside the brief's exact file list (no overlap with Implementer A):**
  - `src/collab/schema/event.rs` (+2 lines): added `EventKind::TaskGuard => "collab.task.guard"` because `Outcome.events` is typed on `EventKind`.
  - `src/collab/tasks.rs` (+1 line) and `src/collab/adapters/mod.rs` (+1 line): initialized `handoff_base: 0` in the only two `Task { ... }` literals in the codebase so Rust compiles.
  - `src/server/teardown.rs` (+1 line) and `src/server/panes.rs` (+1 line): added `self.guard.pane_removed(pid)` so holds drop on pane close as required by G1 (`hold_is_dropped_when_pane_closes`).
  - `src/lib.rs` (hunk in `API_COMMANDS` dispatch arm): routed non-`--json` `guard` CLI calls through `guard::cli::run_human` and included `guard::HELP` in API help, because `guard::Request` carries no format flag while the CLI spec requires human-readable output by default and `--json` for JSON.
- **Socket naming in `tests/guard_cli.rs`:** used prefix `crewdesk-inputguard` because `crewdesk-guard-*` is a reserved socket namespace rejected by `brand::paths`.
- **Module size note:** all production modules are well under 600 lines (`src/guard.rs` 392, `src/guard/rules.rs` 374, `src/guard/cli.rs` 305, `tests/guard_cli.rs` 275); `src/guard/tests.rs` is 607 lines.

## Shared Report Block

```text
Agent Role: Implementer (Implementer B)
Instruction File: F:\CrewDesk\AGENTS.md; F:\CrewDesk\agents\implementer\AGENTS.md; F:\CrewDesk\docs\team\r3-guardrails-attention\brief.md
Assigned Task: Round 3 — G1 Input guard and G2 Handoff cap in worktree F:\CrewDesk-r3b (branch r3/guard)
Files Modified:
  New: src/guard.rs, src/guard/rules.rs, src/guard/cli.rs, src/guard/tests.rs, tests/guard_cli.rs, docs/team/r3-guardrails-attention/report-B.md
  Modified: src/lib.rs, src/server.rs, src/server/teardown.rs, src/server/panes.rs, src/api/mod.rs, src/api/cli/mod.rs, src/bridge.rs, src/config.rs, src/claude_compact.rs, src/api/pane/submit.rs, src/collab/schema/task.rs, src/collab/schema/event.rs, src/collab/tasks.rs, src/collab/adapters/mod.rs, src/collab/scheduler.rs, src/collab/human.rs, src/collab/tests.rs, docs/crewdesk-cli.md
Tests Executed:
  1. R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh fmt --all --check
  2. R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
  3. R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh build --locked --workspace --bins
  4. R3_ROOT=/f/CrewDesk-r3b R3_TARGET=/f/CrewDesk-r3b/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh test --locked --workspace --no-fail-fast
Verification Results:
  fmt: PASS (exit 0) [verified]
  clippy: PASS (exit 0, 0 warnings) [verified]
  build --bins: PASS (exit 0) [verified]
  test --workspace --no-fail-fast: PASS for all non-baseline targets (crew lib 1630 passed / 0 failed, guard_cli 4 passed / 0 failed, all other integration/workspace tests 0 failed); only the 3 baseline failures in tests/plugin_pane_path.rs failed [verified]
Unresolved Issues: None.
Handoff Notes:
  - No git state-changing commands were run; all changes remain uncommitted in F:\CrewDesk-r3b on branch r3/guard for supervisor review and merge.
  - Review the minimal supporting hunks in src/collab/schema/event.rs, src/collab/tasks.rs, src/collab/adapters/mod.rs, src/server/teardown.rs, src/server/panes.rs, and src/lib.rs (none overlap with Implementer A's owned files/hunks).
  - Assumptions: (1) guard check connects to the daemon via Request::Guard(Check) so it reflects live runtime guard-commands = block|off config; (2) guard.blocked journal events are emitted on command-rule refusals with {pane, rule} and never include command text; (3) git clean with -n/--dry-run is not treated as destructive git-clean-force; (4) hold/pause reason strings are sanitized via clean_text capped at 160 chars.
```
