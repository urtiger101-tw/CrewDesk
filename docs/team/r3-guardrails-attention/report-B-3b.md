# Report B — Round 3b (guard fixes, review findings 1–4)

Implementer: B (implementer role, `agents/implementer/AGENTS.md`).
Worktree: `F:\CrewDesk-r3` (integration worktree, branch `feat/round3-guardrails`).
Scratch target dir: `F:\CrewDesk-r3\target\B`.
No git state change of any kind was run (`add`/`commit`/`stash`/`checkout`/`reset`/`restore`/`clean`
all untouched); the working tree still holds A's changes plus mine.

## Outcome

**Findings 1–3 (P1) and the four programmatic bypass paths in finding 4 are fixed and covered by
regression tests.** The previously deadlocking test was diagnosed and fixed; every new test and
helper was audited for the same re-entrant-lock pattern.

All required checks pass in this worktree: `fmt --all --check`, `clippy --locked --workspace
--all-targets -- -D warnings`, `build --locked --workspace --bins`, the scoped
`test -p crew --lib guard` (5.8 s wall clock, well under the 2-minute limit) and the full
`test --workspace --no-fail-fast`, whose only failures are the three allowed baseline tests in
`tests/plugin_pane_path.rs`.

## Completion note (continuation run)

This is a continuation. A previous run of this agent had already written findings 1–4 into the
working tree but was stopped because `guard::tests::write_helpers_refuse_a_hold_without_admission`
deadlocked. This run:

1. fixed that deadlock (root cause below) and audited every new test/helper for the same pattern;
2. re-reviewed the previous diff against findings 1–4 and closed one remaining gap (the legacy CLI
   `split-window` / `new-window` `--command` path, see finding 4);
3. added one more regression test for that gap;
4. re-ran every check listed in the brief.

## The deadlock (diagnosis and fix)

**Test:** `guard::tests::write_helpers_refuse_a_hold_without_admission`, `src/guard/tests.rs`.

**Symptom:** the test never finished. `cargo test --lib guard` hung instead of failing, so the
run had to be killed with no test result line.

**Root cause:** the old body held the `State` guard for a whole block and called a helper that
locks `shared` itself:

```rust
let mut st = lock(&shared);                 // std::sync::Mutex guard held
st.guard.held.insert(9, Hold { .. });
crate::api::pane::send_keys(&mut st, 9, ..) // ok: takes &mut State
crate::api::pane::submit(&shared, 9, "echo hi", 0)   // <-- locks `shared` again => deadlock
crate::api::pane::resume_pane(&mut st, 9)   // ok, but the submit line never returned
```

`std::sync::Mutex` is not re-entrant, so the `submit(&shared, ..)` call blocked on a lock the same
thread already owned, forever. It is the *test* that was wrong: `pane::submit` is documented to
lock `shared` itself (it must, because it releases the lock for the Enter delay), so it can never be
called from under the lock.

**Fix:** the guard state is now installed by a small local helper under a short-lived lock that is
dropped before any helper runs, and each helper is called with no `State` guard held:

```rust
fn install_guard(shared: &Shared, hold: Option<Hold>, paused: Option<Hold>) {
    let mut st = lock(shared);
    st.guard.held.clear();
    st.guard.paused_all = None;
    if let Some(hold) = hold { st.guard.held.insert(9, hold); }
    st.guard.paused_all = paused;
}   // lock released here

install_guard(&shared, Some(Hold { .. }), None);
// each call takes (and releases) the lock on its own
assert_eq!(crate::api::pane::send_keys(&mut lock(&shared), 9, ..).unwrap_err().code, "pane_held");
assert_eq!(crate::api::pane::submit(&shared, 9, "echo hi", 0).unwrap_err().code, "pane_held");
assert_eq!(crate::api::pane::resume_pane(&mut lock(&shared), 9).unwrap_err().code, "pane_held");
```

The pause-all half was rewritten the same way. The test's assertions are unchanged — it still
proves that `send_keys`, `submit` and `resume_pane` refuse a hold and a pause-all on their own,
without admission, and write zero bytes. Nothing was weakened.

**Audit of the other new tests and helpers** (same pattern, and the "wait on a writer receipt while
holding the lock" variant):

| Test / helper | Lock use | Verdict |
|---|---|---|
| `drain()` (`src/guard/tests.rs:642`) | takes the lock to submit an empty FIFO job, drops the guard (temporary), then `wait_timeout` on the receipt | safe — `lock(shared).panes[..].writer.submit(..)` ends the temporary's lifetime at the `;` |
| `hold_between_paste_and_enter()` | drops the fixture lock (`}` block), then spawns the worker, then `api::handle(Guard)` from the test thread, then `drain` | safe |
| `hold_between_paste_and_enter_must_stop_enter` / `pause_all_between_paste_and_enter_must_stop_enter` / `hold_between_settle_and_enter_stops_pane_submit_enter` | the test's only lock uses are temporaries (`lock(..).panes.len()`, `bytes.lock()` on a separate `Mutex`), never across a wait | safe |
| `create_commands_are_guarded_before_anything_is_created` | binds `let mut st = lock(&shared)` and calls `admit_startup_command(&mut st, ..)` (takes `&mut State`, never locks) and `st.cfg.set` | safe; explicit `drop(st)` before `events_of_kind` |
| `pane_split_command_is_refused_during_pause_all_and_by_command_rules` / `workspace_and_tab_create_commands_are_refused_before_creation` | only temporaries plus `api::handle`, which locks on its own | safe |
| `legacy_cli_send_keys_respects_hold_and_pause_all` | `send(&mut lock(&shared), ..)` — the temporary `MutexGuard` lives for the whole call, but `exec_global_input`/`exec_global` take `&mut State` and never re-lock | safe (same shape as the existing `conn`/`exec` unit tests) |
| `held_pane_refuses_send_keys_and_send_text_at_write_time` | `let st = lock(&shared)` at the end, only `st.guard.refuse(..)` (pure) | safe |
| every other pre-existing guard test | temporaries, or `&mut State` helpers | safe, unchanged |

No test now holds the `State` lock while calling anything that locks `shared`, and no test waits on
a writer receipt with the lock held.

## Finding → fix → test

### Finding 1 (P1) — `PaneResume` bypassed hold and pause-all

- `src/guard.rs` `admit_state`: `ApiRequest::PaneResume { pane }` is now an `InputTarget::Pane`, and
  `admit` lists it in the gate's `matches!`, so the request-level check covers hold + pause-all
  (command rules do not apply: it writes a saved argv, not a new shell line).
- `src/api/pane/resume.rs` `resume_pane`: `st.guard.refuse(pane)?` runs first, inside the same
  `State` lock that performs the duplicate check and the single write, so a hold that arrives after
  admission still stops the write. Returned before any byte is written, and `resume_requested` stays
  false so a later legal resume works.
- Human release of a restored pane from the keyboard goes through the same function; the human
  *typing* exemption is untouched (`write_pane` direct paths).
- Test: **`guard::tests::resume_must_respect_hold_and_pause_all`** — real `api::handle` with a
  restored-agent fixture and a recording `QueuedWriter`: `Hold{p9}` ⇒ `pane_held` and zero bytes;
  `PauseAll` ⇒ `guard_paused` and zero bytes; `resume_requested` still false in both cases.

### Finding 2 (P1) — the delayed Enter was not re-checked at write time

- New `GuardState::refuse(&self, pane) -> Result<(), ApiError>` in `src/guard.rs`: a **non-locking**
  check for callers that already hold `State`. Pause-all is reported before a per-pane hold, matching
  the order of `admit_state`. Its doc comment says explicitly never to call the locking `admit` from
  under the lock. `GuardState::refuse_text` is the same check formatted as `code: message` for the
  untyped legacy CLI path.
- `GuardState::is_blocked` (pre-existing) stays for the compact path.
- Write-time checks added under the lock that performs each write:
  - `src/api/pane/keys.rs` `send_keys` — before `write_pane`;
  - `src/api/pane/keys.rs` `submit` — before the paste **and** again before the delayed Enter
    (`PaneRun` / `PaneSendText`-derived submits);
  - `src/api/agent.rs` `agent_prompt` — before `st.paste(..)` and again before the delayed `"\r"`;
  - `src/api/pane/submit.rs` `submit_with_settle` — before `paste_checked` and again, via the
    existing `is_blocked` branch, before `write_pane_checked(b"\r")`;
  - `src/api/pane/submit.rs` `submit_claude_compact` — before the `/compact` paste (the Enter-side
    and `claude_compact::ready` checks already existed);
  - `src/api/pane/resume.rs` `resume_pane` — finding 1 above.
- Tests: **`guard::tests::hold_between_paste_and_enter_must_stop_enter`** (the review's
  interleaving, for both `AgentPrompt` and `PaneRun`: worker thread pastes, test thread completes
  `Guard(Hold)`, assertions are `pane_held` and final bytes exactly `b"echo review"` — no `\r`),
  **`guard::tests::pause_all_between_paste_and_enter_must_stop_enter`** (same for `PaneRun` +
  `PauseAll`), **`guard::tests::hold_between_settle_and_enter_stops_pane_submit_enter`**
  (`PaneSubmit`, evidence `guard_blocked_before_enter`, no `\r`),
  **`guard::tests::write_helpers_refuse_a_hold_without_admission`** (the fixed test: each helper
  refuses on its own, plus `guard_state_refuse_reports_pause_before_hold` for the pure helper), and
  **`guard::tests::held_pane_refuses_send_keys_and_send_text_at_write_time`**.

### Finding 3 (P1) — git short options with attached values

- `src/guard/rules.rs`: the ad-hoc per-subcommand loops were replaced by one
  `walk_short_options(args, value_letters)` that classifies every token once:
  - `-e<pat>` / `-efoo` for `git clean` and `-o<opt>` for `git push` consume the rest of the token as
    a **value**, so no letter inside it is read as a flag;
  - `-e <pat>` / `-o <opt>` consume the next token;
  - grouped flags `-fd`, `-xfd`, `-nf`, `-uf` still yield each letter;
  - `--` makes every later token positional;
  - long options that take a value (`--exclude`, `--push-option`, `--repo`, `--receive-pack`,
    `--exec`) consume the next token only when no `=` value is attached;
  - `--force-with-lease[=ref]` and `--force-if-includes` are still not force.
- `check_git_push` now reads the shared walk (force flag, or a positional refspec starting with `+`).
  `check_git_clean` reads the shared walk (force and dry-run from the same classification).
- Test: **`guard::tests::git_short_options_with_attached_values_parse_per_subcommand`** — every
  example from the review is in it: `git clean -enode_modules -fd` ⇒ `git-clean-force`,
  `git clean -eignored -f` ⇒ `git-clean-force` (both were `None` before), `git clean -f -e
  node_modules` ⇒ `git-clean-force` (unchanged), `git push -ofoo` ⇒ `None`, `git push -ofoo
  --force-with-lease` ⇒ `None` (both were `git-push-force` before), plus separated forms,
  `--exclude=`, `--push-option=`, `-of`, `-uf`, `-nf`, `-nfd`, `-xfd`, `-e-f`, and
  `git push -o -f` (a value, not a flag).

### Finding 4 (P2 in the review, item 4 in the brief) — programmatic bypasses

- **`PaneSplit`** (`src/api/pane/layout.rs`): `guard::admit_startup_command(&mut st, Some(pid),
  command, "pane split --command")` runs before `startup_shell` / `split_pane`, so nothing is created
  when it fails. This covers both branches: the non-native path (the command is typed into the new
  pane through `pane::submit`) and the Windows PowerShell native-startup path (the command becomes
  argv), because the check happens before either is chosen.
- **`WorkspaceCreate` / `TabCreate`** (`src/workspace.rs`): the same call with
  `"workspace create --command"` / `"tab create --command"`, before `startup_shell` and before
  `new_workspace` / the tab is created.
- **`guard::admit_startup_command`** (new, `src/guard.rs`): refuses during pause-all
  (`guard_paused`) and applies the shell command rules when `guard-commands = block`
  (`command_blocked`), recording `guard.blocked {pane, rule}` without the command text. `pane` is
  the source pane (`None` for workspace/tab create, where there is no meaningful source), so the
  event still names something.
- **The legacy CLI create paths** (found during this run's completeness review, owned file
  `src/server/conn.rs`): `split-window --command` and `new-window --command` reach `State::split` /
  `State::new_window`, which also type the command into the new pane / pass it as startup argv and
  never pass through admission. New `cli_startup_command_guard` applies the same check before the
  split/window is created, and `run_cli_command` calls it for both arms. This was the one gap in the
  previous diff: only the JSON API creates were guarded.
- **Legacy CLI `send-keys` / `confirm-before`** (`src/server/exec.rs`, `src/server/conn.rs`):
  `exec_global` was split into `exec_global_input_inner(cmd, guarded)`. `exec_global` calls it with
  `guarded = false` (the human `:` prompt and `ClientMsg::Event` key paths keep their exemption);
  `exec_global_input` calls it with `guarded = true` and is what `conn_run` (the socket CLI) uses.
  The guarded arm checks hold/pause-all before the `write_pane` in `Cmd::SendKeys` and recurses
  guarded for `ToggleAutoFocus` / `ConfirmBefore`. Command rules are deliberately not applied to
  opaque key bytes. Recursion terminates because `Set` is a leaf and `commands::parse` shrinks the
  line.
- Tests: **`guard::tests::create_commands_are_guarded_before_anything_is_created`** (the helper
  directly: rule block, `guard-commands = off` allows, pause-all refuses even `echo hi`, the event
  carries no command text), **`guard::tests::pane_split_command_is_refused_during_pause_all_and_by_command_rules`**
  (real `PaneSplit`: `command_blocked` / `guard_paused`, `panes.len()` unchanged, zero bytes),
  **`guard::tests::workspace_and_tab_create_commands_are_refused_before_creation`** (real
  `WorkspaceCreate` / `TabCreate`: session count and tab count unchanged, zero bytes),
  **`guard::tests::legacy_cli_send_keys_respects_hold_and_pause_all`** (hold ⇒ `pane_held: ...`,
  pause-all ⇒ `guard_paused: ...`, `write_pane` from the human path still writes, unguarded
  `exec_global` untouched), and new
  **`server::conn::tests::cli_creation_commands_are_refused_before_they_spawn`** (via real
  `conn_run` + `proto::read_msg`: `split-window --command "git push --force"` ⇒ `command_blocked`
  and no pane; `split-window --command "echo hi"` and `new-window --command "echo hi"` under
  pause-all ⇒ `guard_paused` and no pane; a command-less `new-window -n free` still works, and the
  spawned shell is torn down at the end so the test leaks no child process).

## Files and functions changed (this round, all in B's owned set)

| File | Change |
|---|---|
| `src/guard.rs` | `GuardState::refuse` (new, non-locking write-time check), `GuardState::refuse_text`, `PaneResume` in `admit_state` + `admit`, `admit_startup_command` (new) |
| `src/guard/tests.rs` | deadlock fix in `write_helpers_refuse_a_hold_without_admission` (+ local `install_guard` helper); the finding regression tests listed above |
| `src/guard/rules.rs` | `walk_short_options` + value-letter tables replaced the per-subcommand loops; `check_git_push` / `check_git_clean` rewritten on top of it |
| `src/api/pane/resume.rs` | `resume_pane`: guard check before the write |
| `src/api/pane/keys.rs` | `send_keys`: check before write; `submit`: check before paste and before Enter |
| `src/api/pane/layout.rs` | split: `admit_startup_command` before creating anything |
| `src/api/pane/submit.rs` | `submit_with_settle`: check before the paste; compact: check before `/compact`; `submit_checked` visibility `pub(crate)` for the test |
| `src/api/agent.rs` | `agent_prompt`: check before the paste and before the delayed Enter (AgentPrompt / AgentSendKeys write path only) |
| `src/workspace.rs` | `WorkspaceCreate` / `TabCreate`: `admit_startup_command` before creating anything |
| `src/server/conn.rs` | `cli_startup_command_guard` + calls in `run_cli_command`; `exec_global_input` for the CLI arm; new `server::conn` test |
| `src/server/exec.rs` | `exec_global_input_inner(cmd, guarded)` split; guarded `SendKeys` / `ConfirmBefore` / `ToggleAutoFocus` |

Not touched: `src/attention.rs`, `src/attention/tests.rs` (A's), `CHANGELOG.md`, `AGENTS.md`
(supervisor's), and `docs/crewdesk-cli.md` — see `Unresolved Issues`.

## Checks actually run (Git Bash, isolated wrapper, this worktree)

Every cargo call used exactly this prefix; no bare `cargo`, no live environment:

```bash
R3_ROOT=/f/CrewDesk-r3 R3_TARGET=/f/CrewDesk-r3/target/B bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh <args>
```

Long runs were wrapped in `timeout 900` (the workspace test in `timeout 1800`) as instructed.

| # | Args after the prefix | Result |
|---|---|---|
| 1 | `fmt --all --check` | first run **exit 1**: one rustfmt diff in `src/server/conn.rs` (my new `assert!` on one line). Fixed by hand into rustfmt's shape. Final run **exit 0, no output** |
| 2 | `clippy --locked --workspace --all-targets -- -D warnings` | **PASS**, exit 0, `Finished dev profile [unoptimized + debuginfo] target(s) in 11.86s` (re-run after the last edit: 11.40 s) |
| 3 | `build --locked --workspace --bins` | **PASS**, exit 0, `Finished ... in 16.86s` |
| 4 | `test --locked -p crew --lib guard -- --test-threads=1` | **PASS** — `test result: ok. 42 passed; 0 failed; 0 ignored; 0 measured; 1617 filtered out; finished in 4.73s`; wall clock `real 0m5.848s` (limit was 2 minutes) |
| 5 | `test --locked -p crew --lib server::conn -- --test-threads=1` | **PASS** — `6 passed; 0 failed; ... finished in 0.03s` (includes the new `cli_creation_commands_are_refused_before_they_spawn`) |
| 6 | `test --locked --workspace --no-fail-fast` | **FAIL only in the 3 allowed baseline tests** (see below). Run 1 `real 2m26.800s`; re-run after the last edit `real 2m35.338s`, both with lib `1654 passed; 0 failed; 5 ignored` and 38 targets `ok` |
| 7 | `git diff --stat` / `git status --short` (read-only) | only expected files modified; no git write command was run |

Runs 1–4 were repeated after the final edit (`fmt` exit 0, `clippy` exit 0 in 11.89 s, `build` exit
0 in 10.09 s, `guard` `42 passed / 0 failed` in `real 0m5.879s`), so every number above is from the
final state of the tree.

### `test --locked --workspace --no-fail-fast` detail

Every target passed except `tests/plugin_pane_path.rs`, which is the documented baseline:

```text
Running tests\plugin_pane_path.rs
test result: FAILED. 4 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 10.86s
failures:
    fresh_panes_get_enabled_paths_and_record_their_own_snapshots          (tests\plugin_pane_path.rs:777)
    confirm_before_bindings_prepare_paths_when_confirmation_is_disabled   (tests\plugin_pane_path.rs:751)
    restored_panes_resolve_the_current_plugins_and_keep_saved_path_overrides (tests\plugin_pane_path.rs:991)
error: 1 target failed: -p crew --test plugin_pane_path
```

The failure text in all three is the same shape the reviewer recorded: the actual PATH list starts
with an extra `...\private\tmp\crewdesk-plugin-pane-<pid>-<n>\shims\be871114fb3b4dee` entry that the
old expectation does not have. It is a guard-shim PATH expectation in a file this round does not
own; I did not modify it, and I do not claim it is unrelated to the guard shim in general — it is
baseline per the brief.

Targets that passed and matter for this change:
`lib` 1654 passed / 5 ignored, `crewdesk_shim` 4, `tests/guard_cli.rs` **4 passed**,
`tests/inbox_cli.rs` 7, `tests/pane_resume.rs` 6, `tests/dry_run_cli.rs` 5,
`tests/cli_contract.rs` 10, `tests/pane_layout.rs` 1, `tests/profiles.rs` 2, `tests/lan_*` 46,
`tests/pane_host_lost.rs` 5, and every other target `ok`.

### Scoped guard tests (all 42, from run 4)

```text
guard::tests::agent_prompt_text_is_not_rule_checked ... ok
guard::tests::claude_compact_respects_hold_and_pause_all ... ok
guard::tests::create_commands_are_guarded_before_anything_is_created ... ok
guard::tests::git_short_options_with_attached_values_parse_per_subcommand ... ok
guard::tests::guard_config_defaults_to_block_and_accepts_set_and_toml ... ok
guard::tests::guard_state_refuse_reports_pause_before_hold ... ok
guard::tests::held_pane_refuses_every_api_input_variant ... ok
guard::tests::held_pane_refuses_send_keys_and_send_text_at_write_time ... ok
guard::tests::hold_between_paste_and_enter_must_stop_enter ... ok
guard::tests::hold_between_settle_and_enter_stops_pane_submit_enter ... ok
guard::tests::hold_is_dropped_when_pane_closes ... ok
guard::tests::legacy_cli_send_keys_respects_hold_and_pause_all ... ok
guard::tests::older_daemons_reject_guard_variant ... ok
guard::tests::pane_split_command_is_refused_during_pause_all_and_by_command_rules ... ok
guard::tests::pause_all_between_paste_and_enter_must_stop_enter ... ok
guard::tests::pause_all_refuses_input_and_resume_restores ... ok
guard::tests::release_from_agent_pane_is_forbidden ... ok
guard::tests::resume_must_respect_hold_and_pause_all ... ok
guard::tests::rules_ignore_force_with_lease_and_prose ... ok
guard::tests::rules_match_force_push_and_rm_rf_variants ... ok
guard::tests::workspace_and_tab_create_commands_are_refused_before_creation ... ok
guard::tests::write_helpers_refuse_a_hold_without_admission ... ok   <- was the deadlock
```

(The filter `guard` also matches 20 pre-existing tests whose names contain "guard"; all passed. The
`claude_compact`/`brand`/`plugin process` tests that failed in the reviewer's first run now pass
because `build --workspace --bins` ran before them.)

## Interpretations and limits (not claimed)

- **What "guarded" covers.** The guarantee is: every API path that *writes input to a pane* checks
  hold/pause-all under the same lock that performs the write, and the create paths check pause-all
  and the command rules before creating anything. I have not audited every `write_pane` caller in
  the tree for this claim; the human-input ones (keyboard, mouse paste, `:` prompt,
  `ClientMsg::Event`) are intentionally exempt and unchanged.
- **Rules are still a heuristic.** `walk_short_options` treats the whole remainder of a token after
  a value-taking short option as the value, which matches git's own parsing; it does not model
  exotic combinations such as `-fe<pat>` (git itself rejects most of those) or refspec forms it has
  no rule for. It is a refusal aid, not a sandbox; `guard-commands = off` turns it off entirely.
- **The `+refspec` rule** still flags any positional starting with `+`, including a refspec that only
  looks like one. Unchanged from R3.
- **Legacy CLI recursion.** `exec_global_input_inner` recurses for `ConfirmBefore`; a nested
  `confirm-before` chain is bounded by the parsed line length, not by an explicit depth limit.
- **Concurrency tests are interleaving-based.** They drive the interleaving deterministically with a
  recording writer and a 2 s deadline, but they are still timing-based: on an extremely loaded
  machine the "paste observed" deadline could fire first. It has not happened in any run here.
- **`PaneSendText` itself has no re-check after admission.** Its write happens in one uninterrupted
  lock (`send_text`: resolve + `write_pane`), so there is no window between admission and the write
  in which a hold could be observed; I did not add a redundant check there beyond the
  `guard.refuse` in `send_keys`/`submit`/`resume_pane`/`agent_prompt`.
- Not run: real ConPTY / live hub / GUI / desktop input verification, the reviewer's raw rustc
  harnesses (replaced by real tests), Linux/macOS runtimes, and the 5 permanently ignored lib tests.
  No `cargo test` was ever run against the live environment.

## Unresolved issues / handoff

1. **`docs/crewdesk-cli.md` guard section is now incomplete about the new paths.** It is in B's R3
   owned set but *not* in the Round 3b list, so I left the file unmodified. The wording it should
   gain: the write-time re-check (a hold between paste and Enter stops the Enter; `pane resume` is
   refused like input), `--command` on `pane split` / `workspace create` / `tab create` and on the
   legacy `split-window` / `new-window` being refused during pause-all and rule-checked before
   creation, and the legacy CLI `send-keys` obeying hold/pause-all. Please assign it.
2. **`tests/plugin_pane_path.rs` (3 baseline failures)** — unchanged by me; the shim-prefix PATH
   expectation needs an owner if the shim itself is not going to change.
3. **Finding 5 is A's** and is fixed per `report-A-3b.md`; `attention::tests` passes here too
   (`test -p crew --lib attention` is part of the lib run above: no `attention::*` failure).
4. **`guard::tests` module size** — `src/guard/tests.rs` is now ~1 250 lines. The brief asks for
   modules under ~600 lines; splitting the Round 3b additions into a second `tests` file would touch
   only B-owned files but is a structural change I did not do without being asked.

```text
Agent Role: Implementer B
Instruction File: F:\CrewDesk\AGENTS.md; F:\CrewDesk\agents\implementer\AGENTS.md; docs/team/r3-guardrails-attention/brief.md (Round 3b)
Assigned Task: Fix review findings 1-4 (PaneResume bypass, write-time guard checks, git short-option values, programmatic bypass paths) in F:\CrewDesk-r3; fix the deadlocking guard test; run fmt/clippy/build/scoped guard tests/full workspace tests
Files Modified: src/guard.rs, src/guard/rules.rs, src/guard/tests.rs, src/api/pane/resume.rs, src/api/pane/keys.rs, src/api/pane/layout.rs, src/api/pane/submit.rs, src/api/agent.rs (AgentPrompt write path only), src/workspace.rs, src/server/conn.rs, src/server/exec.rs, docs/team/r3-guardrails-attention/report-B-3b.md (this report)
Tests Executed: fmt --all --check (exit 0); clippy --locked --workspace --all-targets -- -D warnings (exit 0); build --locked --workspace --bins (exit 0); test --locked -p crew --lib guard -- --test-threads=1 (42 passed, 0 failed, 5.8 s wall); test --locked -p crew --lib server::conn (6 passed); test --locked --workspace --no-fail-fast (only the 3 baseline plugin_pane_path failures, 2m27s)
Verification Results: findings 1-4 fixed with regression tests; deadlock root cause identified (std::sync::Mutex is not re-entrant - the test held the State lock and called pane::submit which locks it again) and fixed without weakening any assertion; every new test audited for the same pattern; clippy/build/fmt clean; guard suite 42/42
Unresolved Issues: docs/crewdesk-cli.md guard section does not yet describe the new guarded paths (not in Round 3b's owned list, so untouched); 3 baseline plugin_pane_path failures remain; src/guard/tests.rs is ~1250 lines (module-size guidance)
Handoff Notes: Supervisor - finding 5 (attention) is A's and already fixed per report-A-3b.md; please assign docs/crewdesk-cli.md for the guard wording above, and re-run the reviewer's harnesses against the new real tests. No git write command was run by me; the tree also contains A's edits.
```