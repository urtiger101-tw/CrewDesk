# Report B — Round 3c (second-review fixes: findings 1–3)

Implementer: B (implementer role, `agents/implementer/AGENTS.md`).
Worktree: `F:\CrewDesk-r3` (integration worktree, branch `feat/round3-guardrails`), HEAD
`511d886 docs(team): round 3c brief and second review` (unchanged by me).
Scratch target dir: `F:\CrewDesk-r3\target\B`.
No git state change of any kind was run. `git status --short` still shows only `CHANGELOG.md` and
`docs/crewdesk-cli.md` modified by the supervisor plus my edits.

## Outcome

**Round 3c items 1, 2 and 3 are fixed and covered by regression tests that I verified fail on the
old code and pass on the new code.** All required checks pass: `fmt --all --check`, `clippy
--locked --workspace --all-targets -- -D warnings`, `build --locked --workspace --bins`, the guard
suite (48 passed, single-threaded, 4.86 s), the `server` filter (134 passed) and the full
`--workspace --no-fail-fast` run, whose only failure is the three documented baseline tests in
`tests/plugin_pane_path.rs`.

Item 4 (docs) is the supervisor's and I did not touch `docs/crewdesk-cli.md` or `CHANGELOG.md`.

## Plan (what I did, in order)

1. Read the brief (Round 3c section), `review-codex-2.md` including its harness reproductions, and
   `report-B-3b.md`.
2. Item 1: read `api::handle`'s two-phase shape, then every API write path
   (`send_text`, `send_keys`, `submit`, `submit_with_settle`, `submit_claude_compact`,
   `agent_prompt`, `resume_pane`). Add the missing `st.guard.refuse(pid)?` inside `send_text`'s
   existing lock and audit the rest.
3. Item 2: change the long-option branch of `walk_short_options` to keep whether `split_once('=')`
   succeeded instead of collapsing "no `=`" and "empty value" into a single empty string.
4. Item 3: carry an input source down the startup-command path
   (`State::exec` → `create.rs` / `split.rs` → typed startup submit) so a human `:` create is typed
   while API / socket-CLI / desktop creates stay guarded.
5. Add regression tests, prove each one reproduces its finding by temporarily reverting the fix,
   restore the fix, then run every check the brief lists.

## Files and functions changed (all inside B's Round 3c owned set)

| File | Change |
|---|---|
| `src/api/pane/mod.rs` | `send_text`: `st.guard.refuse(pid)?` inside the same lock, right before `write_pane`; re-export `submit_human` |
| `src/guard/rules.rs` | `walk_short_options`: `--opt` with no `=` consumes the next token; `--opt=` / `--opt=""` never do |
| `src/api/pane/keys.rs` | `submit` split into `submit` (guarded) + `submit_human` (un-guarded) over a shared `submit_inner(.., guarded)` |
| `src/server/split.rs` | new `StartupSource { Human, Programmatic }`; `split` and `submit_startup` take it and pick `submit` / `submit_human` |
| `src/server/create.rs` | `new_window` takes `StartupSource` and passes it to `submit_startup` |
| `src/server/exec/session_cmds.rs` | the human `Cmd::SplitWindow` / `Cmd::NewWindow` arms pass `StartupSource::Human` |
| `src/server/conn.rs` | legacy CLI `split-window` / `new-window` pass `StartupSource::Programmatic` |
| `src/server/desktop/action/control/create.rs` | InvokeControl split/new-window pass `StartupSource::Programmatic` |
| `src/server/desktop/action/pane.rs`, `tab.rs` | `submit_startup` calls pass `StartupSource::Programmatic` |
| `src/server.rs` | `pub(crate) use split::StartupSource;` (the other modules use `server::*`) |
| `src/guard/tests.rs` | six new tests (below), ~456 lines |

No production behaviour changed outside the guard: the only writer that can now run un-guarded is
the typed startup command of a human `:` create, and every programmatic create still refuses
*before* it creates anything (`guard::admit_startup_command` in `api::pane::layout` and
`workspace::handle`, `conn::cli_startup_command_guard` in `run_cli_command`).

## Finding → fix → test

### Finding 1 (P1) — `PaneSendText` was not re-checked at write time

- **Cause** (confirmed as the review describes it): `guard::admit` takes and releases the `State`
  lock on its own, then `send_text` takes a **second** lock and writes. My Round 3b claim that it
  was "one uninterrupted lock" was wrong, and the reviewer's harness proved it. Fixed by adding
  `st.guard.refuse(pid)?` in `send_text` between `resolve_pane` and `write_pane`, inside the lock
  that performs the write. `refuse` is the lock-free helper, so nothing re-enters `admit`.
- **Test: `guard::tests::send_text_rechecks_after_admission`** — the real two phases:
  `guard::admit(&shared, PaneSendText{9, "echo review\r"})` → `api::handle(Guard(Hold | PauseAll))`
  → **`api::pane::handle`** (the real handler, entered directly so it is *not* re-admitted; the
  Round 3b test used `api::handle`, which just re-ran admission and therefore could never catch
  this gap). Both directions assert `pane_held` / `guard_paused` and zero bytes after `drain`.
  Verified against the un-fixed code: it fails with
  `called Result::unwrap_err() on an Ok value: Json(Object {"sent": Bool(true)})`, i.e. the
  reviewer's exact symptom.
- **Audit of every other API write**, at the same two-phase shape:
  - **Test: `guard::tests::send_keys_rechecks_after_admission`** — the entry-point variant for
    `PaneSendKeys` (documents that admission-only protection is not enough).
  - **Test: `guard::tests::every_api_write_rechecks_the_guard_after_admission`** — one table over
    every API input variant the spec gates: `PaneSendText`, `PaneSendKeys`, `PaneRun`,
    `PaneSubmit`, `AgentPrompt`, `AgentSendKeys` (each admission → guard → **domain handler** →
    refuse + zero bytes), for both hold and pause-all, plus `PaneResume` on its restored-agent
    fixture. This is the "audit once more" item 1 asks for, as an executable test rather than a
    claim.
  - Unchanged (already had the write-time check from Round 3b, re-read this round):
    `send_keys`, `submit` (both paste and Enter), `submit_with_settle` (both), `submit_claude_
    compact` (paste, Enter-adjacent `is_blocked`, and the writer-idle re-check),
    `agent_prompt` (paste and delayed Enter), `resume_pane`.

### Finding 2 (P1) — an empty attached value hid the following force flag

- **Cause:** `let (name, attached) = long.split_once('=').unwrap_or((long, ""));` made "no `=`"
  and "`=` with an empty value" indistinguishable, and `attached.is_empty() && VALUE_LONG...`
  consumed the next token in both cases. So `git clean --exclude= -fd` ate `-fd`, and
  `git push --push-option= --force` ate `--force`.
- **Fix:** replace the `attached` string with a `has_value: bool` from the `split_once`'s
  `Option`; only `!has_value` consumes the next token.
- **Test: `guard::tests::empty_attached_option_values_do_not_swallow_the_next_flag`** — all four
  review examples (`git clean --exclude= -fd`, `git clean --exclude="" -fd`,
  `git push --push-option= --force origin main`, `git push --push-option="" -f origin main`) plus
  `--exclude= -f`, `--exclude= -xfd`, `-fd --exclude=`, `--push-option= -f`,
  `-f --push-option=`; the allowed half keeps a *real* value consuming the next token
  (`git clean --exclude= -nfd` is a dry run, `git push --push-option= origin main`,
  `git push --push-option="" --force-with-lease origin main`). The existing
  `git_short_options_with_attached_values_parse_per_subcommand` still passes unchanged (all its
  Round 3b cases kept).
- Verified against the un-fixed predicate: fails on the first case with
  `left: None / right: Some("git-clean-force")`.

### Finding 3 (P2) — the human `:` startup command was refused

- **Cause:** the human `:` `new-window` / `split-window` reached the new pane's typed startup
  command through the shared, now-guarded `pane::submit`, so pause-all (or any hold covering the
  new pane) turned a person's own command into `startup command failed: all API input is paused`.
- **Fix:** a `StartupSource` value is threaded along the path the review names —
  `State::exec` (the human entry: `input::run_line` and the `:` prompt) → `exec_session_cmds` →
  `State::split` / `State::new_window` → `State::submit_startup` → `pane::submit_human`, which is
  `submit` without the two `refuse` calls and nothing else. Every programmatic caller passes
  `StartupSource::Programmatic` and keeps the guarded `submit`; those callers additionally refuse
  *before* creating anything, so the exemption cannot un-guard them.
- **Tests (both real: a spawned throwaway shell, command echoed, pane torn down afterwards):**
  - **`guard::tests::human_new_window_command_must_remain_exempt`** — pause-all active, pane `9`
    in a `test_state` session, human `State::exec(NewWindow { command: "echo R3C_HUMAN_EXEMPT" })`
    with an attached client; asserts the marker appears in the new pane's screen within 20 s.
  - **`guard::tests::human_split_window_command_must_remain_exempt`** — same for
    `SplitWindow { horizontal: true, command: ... }`, and in the same test the programmatic half is
    re-asserted: `PaneSplit --command "git clean -fd"` ⇒ `command_blocked`,
    `PaneSplit --command "echo ..."` under pause-all ⇒ `guard_paused`, `panes.len()` unchanged.
  - Verified against the un-fixed code (both arms flipped to `Programmatic`): both fail; the
    new-window one shows the new pane's screen holding only `cmd.exe`'s banner and prompt, i.e.
    the command was never typed.
  - The existing programmatic refusal tests still pass unchanged:
    `pane_split_command_is_refused_during_pause_all_and_by_command_rules`,
    `workspace_and_tab_create_commands_are_refused_before_creation`,
    `server::conn::tests::cli_creation_commands_are_refused_before_they_spawn`, and
    `api::pane::layout::tests::creation_commands_reach_new_panes_on_server_paths`.

## Checks actually run (Git Bash, isolated wrapper, this worktree)

Every cargo call used exactly this prefix; no bare `cargo`, no live environment:

```bash
R3_ROOT=/f/CrewDesk-r3 R3_TARGET=/f/CrewDesk-r3/target/B bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh <args>
```

Long runs were wrapped in `timeout 900` (the workspace test in `timeout 1800`), and the guard
suite ran with `-- --test-threads=1`. Every row below is the **final** state of the tree.

| # | Args after the prefix | Result |
|---|---|---|
| 1 | `fmt --all --check` | **PASS**, exit 0, no output (one intermediate run exited 1 with four rustfmt diffs in my new test code and one import order in `create.rs`; `fmt --all` fixed them, then this run was clean) |
| 2 | `clippy --locked --workspace --all-targets -- -D warnings` | **PASS**, exit 0, `Finished dev profile [unoptimized + debuginfo] target(s) in 11.94s` (re-run after the last test edit: 0.44 s, cached) |
| 3 | `build --locked --workspace --bins` | **PASS**, exit 0, `Finished ... in 0.41s` (uncached earlier run: 13.14 s) |
| 4 | `test --locked -p crew --lib guard -- --test-threads=1` | **PASS** — `48 passed; 0 failed; 0 ignored; 0 measured; 1617 filtered out; finished in 4.86s` |
| 5 | `test --locked -p crew --lib server` | **PASS** — `134 passed; 0 failed; 0 ignored; 0 measured; 1531 filtered out; finished in 2.02s` |
| 6 | `test --locked --workspace --no-fail-fast` | **FAIL only in the 3 documented baseline tests** — lib `1660 passed; 0 failed; 5 ignored`, every other target `ok`, `error: 1 target failed: -p crew --test plugin_pane_path` |

### `test --locked --workspace --no-fail-fast` detail

```text
test result: ok. 1660 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 43.05s   (lib)
...
test result: FAILED. 4 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.21s
failures:
    confirm_before_bindings_prepare_paths_when_confirmation_is_disabled
    fresh_panes_get_enabled_paths_and_record_their_own_snapshots
    restored_panes_resolve_the_current_plugins_and_keep_saved_path_overrides
error: test failed, to rerun pass `-p crew --test plugin_pane_path`
error: 1 target failed: `-p crew --test plugin_pane_path`
```

These three are exactly the baseline the brief names; the failure text is the same extra
`...\private\tmp\crewdesk-plugin-pane-<pid>-<n>\shims\...` PATH prefix the reviewer recorded. I did
not modify `tests/plugin_pane_path.rs`. Targets that matter for this change and passed:
`lib` 1660, `tests/guard_cli.rs` 4, `tests/pane_resume.rs` 6, `tests/inbox_cli.rs` 7,
`tests/cli_contract.rs` 10, `tests/dry_run_cli.rs` 5, `tests/pane_layout.rs` 1, proto 30,
sessions 20+2+4+13, every `lan_*` target, `tests/pane_host_lost.rs` 5.

### Scoped guard suite (all 48, from run 4)

```text
guard::tests::agent_prompt_text_is_not_rule_checked ... ok
guard::tests::claude_compact_respects_hold_and_pause_all ... ok
guard::tests::create_commands_are_guarded_before_anything_is_created ... ok
guard::tests::empty_attached_option_values_do_not_swallow_the_next_flag ... ok   <- new (item 2)
guard::tests::every_api_write_rechecks_the_guard_after_admission ... ok           <- new (item 1 audit)
guard::tests::git_short_options_with_attached_values_parse_per_subcommand ... ok
guard::tests::guard_config_defaults_to_block_and_accepts_set_and_toml ... ok
guard::tests::guard_state_refuse_reports_pause_before_hold ... ok
guard::tests::held_pane_refuses_every_api_input_variant ... ok
guard::tests::held_pane_refuses_send_keys_and_send_text_at_write_time ... ok
guard::tests::hold_between_paste_and_enter_must_stop_enter ... ok
guard::tests::hold_between_settle_and_enter_stops_pane_submit_enter ... ok
guard::tests::hold_is_dropped_when_pane_closes ... ok
guard::tests::human_new_window_command_must_remain_exempt ... ok                   <- new (item 3)
guard::tests::human_split_window_command_must_remain_exempt ... ok                <- new (item 3)
guard::tests::legacy_cli_send_keys_respects_hold_and_pause_all ... ok
guard::tests::older_daemons_reject_guard_variant ... ok
guard::tests::pane_split_command_is_refused_during_pause_all_and_by_command_rules ... ok
guard::tests::pause_all_between_paste_and_enter_must_stop_enter ... ok
guard::tests::pause_all_refuses_input_and_resume_restores ... ok
guard::tests::release_from_agent_pane_is_forbidden ... ok
guard::tests::resume_must_respect_hold_and_pause_all ... ok
guard::tests::rules_ignore_force_with_lease_and_prose ... ok
guard::tests::rules_match_force_push_and_rm_rf_variants ... ok
guard::tests::send_keys_rechecks_after_admission ... ok                           <- new (item 1)
guard::tests::send_text_rechecks_after_admission ... ok                           <- new (item 1)
guard::tests::workspace_and_tab_create_commands_are_refused_before_creation ... ok
guard::tests::write_helpers_refuse_a_hold_without_admission ... ok
```

(The filter `guard` also matches 20 pre-existing tests whose names contain "guard"; all passed.)

### Reproduction proofs (temporary reverts, then restored)

Each fix was reverted in place, the test re-run, and the fix restored; every restore was verified
with `grep`.

| Reverted | Test | Observed failure |
|---|---|---|
| `st.guard.refuse(pid)?` removed from `send_text` | `send_text_rechecks_after_admission` | `called Result::unwrap_err() on an Ok value: Json(Object {"sent": Bool(true)})` |
| same revert | `every_api_write_rechecks_the_guard_after_admission` | same, at the `PaneSendText` case |
| `has_value` replaced by `!attached.is_empty()` | `empty_attached_option_values_do_not_swallow_the_next_flag` | `assertion left == right failed: git clean --exclude= -fd / left: None / right: Some("git-clean-force")` |
| `StartupSource::Human` → `Programmatic` in `session_cmds.rs` | `human_new_window_command_must_remain_exempt`, `human_split_window_command_must_remain_exempt` | `the human startup command was not typed into 101: "...C:\\Users\\steven>"` (shell banner only), and the split variant likewise |

## Deviations, interpretations and limits

- **The human exemption is the typed-command path only.** `pane::submit_human` skips *only* the
  two `refuse` calls; `ensure_pane`, the bracketed-paste framing and the Enter are identical to
  `submit`. It has exactly one caller (`split::submit_startup` with `StartupSource::Human`), and
  the only `State::exec` callers are the human `:` prompt / `input::run_line`. The JSON API,
  socket CLI, desktop grid actions, `workspace::handle` and `Config.commands` all keep the guarded
  path. `Config.commands` runs through `exec_global`, not `exec`, so it never reaches the human
  arm either.
- **The exemption does not skip the pre-create refusal.** A human `:` create whose command is a
  blocked rule or that targets a shell that cannot take a typed command still fails before
  creation where the code already checked. What changed is only that pause-all / a hold no longer
  eats the *typed* command of a create the person already made. This asymmetry is deliberate and
  is what the review asked for ("API and socket-CLI creates stay guarded"); a pause-all + human
  `:` `split-window --command "git push --force"` therefore still creates the pane and types the
  command. If the supervisor wants the human create path rule-checked too, that is a one-line
  change in `session_cmds.rs` and needs a decision, not a silent default — listed below.
- **The "no write" guarantee is still per request stage.** A request refused by admission or by the
  write-time check before any byte writes zero bytes. A request refused *after* the paste (the
  `guard_blocked_before_enter` / `pane_held`-after-paste cases) has already put text into the
  composer. That is the partial-write semantics the review's finding 4 asks the docs to describe;
  I did not change the behaviour and did not touch the docs (supervisor's).
- **`walk_short_options` is still a heuristic.** `--opt=` now never consumes the next token, which
  matches git: an explicitly empty value is a value. It does not model `--opt value` written with
  an `=` inside the value, exotic short-option clusters below the value letter, or refspec forms
  with no rule. It is a refusal aid, not a sandbox; `guard-commands = off` disables it.
- **Concurrency tests are interleaving-based** (recording `QueuedWriter`, 2 s deadlines). On an
  extremely loaded machine the "paste observed" deadline could fire first; it has not in any run
  here.
- **Two new tests spawn real child shells** (`cmd.exe /D /Q` on Windows, `/bin/sh` elsewhere) and
  kill their own window at the end; they do not touch the live hub, and they clean up even on the
  assertion path because the kill happens before the assert. `next_id` is set to 100/200 so the
  spawned panes cannot collide with the fixture's pane ids.
- **`src/guard/tests.rs` is now 1704 lines**, well over the brief's ~600-line module guidance (the
  reviewer also flagged the 1248-line Round 3b state). Splitting it into a second file touches only
  B-owned code but is a structural change I did not make unasked; see `Unresolved Issues`.
- **Not run:** real ConPTY / live hub / GUI / desktop input verification, the reviewer's raw rustc
  harnesses (replaced by real in-tree tests), Linux/macOS runtimes, and the 5 permanently ignored
  lib tests. No `cargo test` was ever run against the live environment, and no service was
  restarted.

## Unresolved issues / handoff

1. **Finding 4 (docs) is the supervisor's** and is untouched: `docs/crewdesk-cli.md:76-77` still
   says "Nothing was written" for `guard_paused` / `pane_held`, which is no longer true for a
   request refused between paste and Enter, and §4.5a needs the write-time-check and human-`:`
   exemption wording. The text it should gain: (a) distinguish "refused before any write" from
   "paste done, Enter refused — the text stays in the composer, check before retrying"; (b) name
   the request-level write-time check and `pane resume`; (c) state that a human `:` create's
   typed startup command stays exempt while API / socket-CLI / desktop creates stay guarded.
2. **One design decision needs an owner:** should a human `:` create's `--command` also be
   rule-checked (`command_blocked`) even though it is exempt from pause-all / hold? Today it is
   not rule-checked on that path only. Making it checked is a one-liner in
   `src/server/exec/session_cmds.rs`; I did not pick that silently because the review's wording
   only demands the exemption, not a rule-check.
3. **`src/guard/tests.rs` module size** (1704 lines) — needs a split decision from the supervisor.
4. **`tests/plugin_pane_path.rs` (3 baseline failures)** — unchanged by me; still needs an owner if
   the shim-prefix PATH expectation is not going to change.

```text
Agent Role: Implementer B
Instruction File: F:\CrewDesk\AGENTS.md; F:\CrewDesk\agents\implementer\AGENTS.md; docs/team/r3-guardrails-attention/brief.md (Round 3c)
Assigned Task: Fix review-codex-2 findings 1-3 (PaneSendText write-time re-check plus a full API-write audit, empty attached option values in the git rules, human ':' startup-command exemption) in F:\CrewDesk-r3; run fmt/clippy/build/guard/server/full workspace checks; write report-B-3c.md
Files Modified: src/api/pane/mod.rs, src/guard/rules.rs, src/api/pane/keys.rs, src/server/split.rs, src/server/create.rs, src/server/exec/session_cmds.rs, src/server/conn.rs, src/server/desktop/action/control/create.rs, src/server/desktop/action/pane.rs, src/server/desktop/action/tab.rs, src/server.rs, src/guard/tests.rs, docs/team/r3-guardrails-attention/report-B-3c.md (this report)
Tests Executed: fmt --all --check (exit 0); clippy --locked --workspace --all-targets -- -D warnings (exit 0); build --locked --workspace --bins (exit 0); test --locked -p crew --lib guard -- --test-threads=1 (48 passed, 0 failed, 4.86s); test --locked -p crew --lib server (134 passed); test --locked --workspace --no-fail-fast (lib 1660 passed / 5 ignored; only the 3 baseline plugin_pane_path failures)
Verification Results: items 1-3 fixed with six new regression tests, each proven to fail against the un-fixed code before the fix was restored; send_text now re-checks under the write lock; --opt= no longer swallows the next flag; the human ':' typed startup command is exempt while programmatic creates stay refused (their existing tests still pass); clippy/build/fmt clean; no test holds the State lock while calling anything that locks shared, and no locking admit call was added under the lock
Unresolved Issues: docs finding 4 is the supervisor's (untouched); open decision whether a human ':' create --command should still be rule-checked; src/guard/tests.rs is 1704 lines against the ~600-line guidance; 3 baseline plugin_pane_path failures remain
Handoff Notes: Supervisor - re-run the reviewer's send-text / rules / human-startup harnesses against the new in-tree tests; finding 4 (docs) and the module split need an owner; no git write command was run by me and HEAD is unchanged
```