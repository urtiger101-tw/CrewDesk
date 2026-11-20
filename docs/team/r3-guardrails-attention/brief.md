# Round 3 brief: daemon guardrails and attention detection

Supervisor: Claude Code. Design adviser: Fable 5.2. Implementers: A and B (agy), each in its
own git worktree. Reviewer: Codex `gpt-6.1-sol` xhigh.

## Goal

Ship the daemon/CLI half of four owner requests, so later GUI rounds can consume it:

- **G1 Input guard** (implementer B): pane hold/release (Human Takeover), pause-all
  (Kill Switch), sensitive-command refusal on API input.
- **G2 Handoff cap** (implementer B): the collab scheduler stops endless offer/requeue loops.
- **A1 Prompt heuristic** (implementer A): tier-3 attention detection that feeds the existing
  `blocked` status.
- **A2 OSC 133 parse** (implementer A): tier-2 shell-integration marks and exit codes.

Deferred (do not build): worktree-on-spawn, diff/merge, all GUI widgets, blackboard result
fields, hook-level command interception.

## Read first

`AGENTS.md`, `agents/implementer/AGENTS.md`, `docs/agent-detection.md`, `docs/automation.md`,
`docs/crewdesk-cli.md`, `src/api/mod.rs` (`Request`, `handle`, `pane_json`, `DryRun`),
`src/api/dry_run.rs` (tests `older_daemons_reject_the_variant_instead_of_executing`),
`src/agent_detection.rs` (`refresh` lock pattern), `src/server.rs` (`State`, housekeeping loop),
`src/server/model.rs` (`Pane`, `PaneCallbacks::unhandled_osc`), `src/config.rs`.

## Workspaces and ownership

Each implementer works only in its own worktree, on its own branch, and never commits.

| Implementer | Worktree | Branch |
|---|---|---|
| A | `F:\CrewDesk-r3a` | `r3/attention` |
| B | `F:\CrewDesk-r3b` | `r3/guard` |

Owned files. A file not listed is not yours; ask the supervisor (write it under
`Unresolved Issues` in your report) instead of editing it.

- **A:** `src/attention.rs`, `src/attention/**` (new), `src/server/model.rs`, `src/server/tests.rs`,
  `src/api/agent.rs`, and in shared files only these hunks: `mod attention;` in `src/lib.rs`;
  the `attention::refresh` call in the `src/server.rs` housekeeping loop; `prompt_hint` on
  `Pane` and its initialisers (`src/server/spawn.rs`, `src/server/arrangements/tests.rs`, any
  other `Pane {` literal); `attention_hint` and `shell` keys in `pane_json` (`src/api/mod.rs`);
  config keys `attention-heuristic`, `attention-quiet-ms` in `src/config.rs`;
  `docs/agent-detection.md`, `docs/automation.md`.
- **B:** `src/guard.rs`, `src/guard/**` (new), `tests/guard_cli.rs` (new),
  `src/collab/scheduler.rs`, `src/collab/human.rs`, `src/collab/tests.rs`,
  `src/collab/schema/task.rs`, `src/api/pane/submit.rs` and `src/claude_compact.rs` (hold check
  only), and in shared files only these hunks: `mod guard;` in `src/lib.rs`; `guard` field on
  `State` (`src/server.rs`) and its initialisers (`test_state` etc.); `Request::Guard`, its
  dispatch and the `guard::admit` call in `src/api/mod.rs`; `held` key in `pane_json`;
  `"guard"` in `API_COMMANDS` plus parse routing (`src/api/cli/**`); `guard.*` methods in
  `src/bridge.rs`; config key `guard-commands`; `docs/crewdesk-cli.md` guard section and its
  `error.code` rows.

The supervisor owns `CHANGELOG.md`, `AGENTS.md`, and merges the two branches.

## Specs

### G1 — Input guard (B)

- CLI: `guard hold <pN> [--reason T]`, `guard release <pN>`, `guard pause-all [--reason T]`,
  `guard resume-all`, `guard status`, `guard check <text>`. Human-readable output by default,
  `--json` like other groups; usage errors exit 2.
- Request `Request::Guard(crate::guard::Request)` with variants `Hold{pane,reason,caller}`,
  `Release{pane,caller}`, `PauseAll{reason,caller}`, `ResumeAll{caller}`, `Status`, `Check{text}`.
  Insert it **before** `DryRun`, which must stay the last variant.
- Authorization: hold and pause-all are allowed from anyone (fail-safe). Release and
  resume-all return `forbidden` when `caller` (from `CREWDESK_PANE_ID`) is set: only a human
  outside an agent pane hands control back. This is a responsibility check, not
  authentication; document that.
- Model: `GuardState { paused_all: Option<Hold>, held: BTreeMap<usize, Hold> }`,
  `Hold { reason: Option<String>, since_ms: u64 }`. A `State` field, never a `static` (tests run
  in parallel). In memory only; a pane's hold is dropped when the pane closes.
- `guard::admit(shared/state, &Request) -> Result<(), ApiError>` is called once at the top of
  `api::handle`. It covers `PaneSendText`, `PaneSendKeys`, `PaneRun`, `PaneSubmit`,
  `AgentSendKeys`, `AgentPrompt` (resolve agent targets to panes). Error codes `guard_paused`,
  `pane_held`, `command_blocked`; nothing is written to the pane in any of them. `DryRun` of
  these is not admitted-checked (it never writes). Human typing (`src/input/keys.rs`, desktop
  input) calls `write_pane` directly and is unaffected — keep it that way.
- `submit_claude_compact` (`src/api/pane/submit.rs`) and `src/claude_compact.rs` write through
  `write_pane_checked`; add the hold/pause check there too.
- Command rules apply only to `PaneRun`, and to `PaneSendText`/`PaneSubmit` when the pane has
  no reported agent (`Pane::agent`) and no `detected_agent`. Agent prompts are prose and must
  not be rule-checked.
  - Rule ids: `git-push-force` (`--force`, `-f`, `+refspec`; **not** `--force-with-lease`),
    `rm-rf` (`-rf`, `-fr`, `-r -f`, `--recursive --force`), `remove-item-recurse-force`
    (PowerShell, any casing, `-Recurse -Force` in any order, `ri`/`rm`/`del` aliases optional),
    `rd-s` (`rd /s`, `rmdir /s`), `git-reset-hard`, `git-clean-force` (`-f`, `-fd`, `-xfd`).
  - Tokenise; handle quoting and `;`/`&&`/`|` separated commands.
  - Config `guard-commands = block|off`, default `block`, runtime `set`. No per-call override.
- Events (via the existing journal): `guard.hold`, `guard.release`, `guard.pause_all`,
  `guard.resume_all`, `guard.blocked {pane, rule}` — never the command text.
- `pane_json` gains `"held": {"reason", "since_ms"} | null`; `guard status --json` returns
  `{"paused_all": ..., "held": [{pane, reason, since_ms}], "commands": "block"|"off"}`.
- Tests: `held_pane_refuses_every_api_input_variant`,
  `pause_all_refuses_input_and_resume_restores`, `release_from_agent_pane_is_forbidden`,
  `hold_is_dropped_when_pane_closes`, `rules_match_force_push_and_rm_rf_variants`,
  `rules_ignore_force_with_lease_and_prose`, `agent_prompt_text_is_not_rule_checked`,
  `older_daemons_reject_guard_variant`, plus `tests/guard_cli.rs` covering usage errors
  (exit 2) and `guard check` output.

### G2 — Handoff cap (B)

- `Task.handoff_base: u32` with `#[serde(default, skip_serializing_if = "is_zero")]`, so
  untouched stores serialise byte-identically and older hubs still read them.
- `MAX_HANDOFFS: u32 = 6`. `offer_ready` skips a task when `offers - handoff_base >=
  MAX_HANDOFFS`, sets it paused, and emits `collab.task.guard {task_id, reason:
  "max_handoffs", offers}` once.
- `HumanOp::Resume` sets `handoff_base = offers`.
- Tests: `offer_loop_pauses_at_max_handoffs`, `human_resume_grants_a_fresh_budget`,
  `store_without_handoff_base_still_loads`; the `tests/fixtures/collab/b-v1.fixtures.json`
  round-trip stays unchanged.

### A1 — Prompt heuristic (A)

- Pure `attention::classify(lines: &[&str]) -> Option<&'static str>` over the last 6 non-empty
  visible rows, case-insensitive. Rule ids: `yes-no` (`[y/n]`, `(y/n)`, `[yes/no]`), `allow`
  (`Allow?`, `Do you want to proceed`), `press-enter` (`Press Enter to continue`),
  `numbered-yes` (`❯ 1. Yes`, `> 1. Yes`).
- `attention::refresh(shared)` from the housekeeping loop next to `agent_detection::refresh`.
  Copy the visible rows under the lock, classify outside it, write back under the lock
  (follow `agent_detection::refresh`). Contain `Pane::vt` panics like existing readers.
- Only panes with `agent == None` and `detected_agent.is_some()`, quiet for at least
  `attention-quiet-ms` (default 3000, clamped to at least the busy window), get
  `Pane.prompt_hint = Some(PromptHint { rule, output_mark })` where `output_mark` is the pane's
  `last_output` at detection. The hint is valid only while `last_output == output_mark`; new
  output invalidates it with no reader-thread change.
- `derive_status` gains a prompt input: with no explicit report, a valid hint ⇒ `Blocked`. An
  explicit report always wins. `status` string values are unchanged.
- Config `attention-heuristic = on|off` (default on, runtime `set`); off clears hints.
- Event `pane.attention {pane, rule, active}`, edge-triggered only (journal holds 512 entries).
- `pane_json`: `"attention_hint": {"source": "prompt-heuristic", "rule"} | null`.
- Keep `occupant.check` in `src/api/agent.rs` behaviour for reported agents unchanged;
  `agent prompt` still refuses unreported panes.
- Update `docs/automation.md` ("no new status heuristics") and `docs/agent-detection.md`:
  the heuristic only applies to detected-agent panes, so plain shell output never creates a
  focus target.
- Tests: `classify_matches_confirm_prompts_only_in_tail`, `scrolled_away_prompt_is_ignored`,
  `hint_requires_quiet_and_detected_agent`, `new_output_invalidates_hint`,
  `explicit_report_outranks_hint`, `heuristic_off_clears_hints`,
  `attention_event_fires_once_per_edge`.

### A2 — OSC 133 (A)

- `PaneCallbacks::unhandled_osc` handles `133;A|B|C` and `133;D[;code]`, stored as
  `PaneCallbacks.shell: Option<ShellMark { phase, exit_code: Option<i32> }>`.
- `pane_json`: `"shell": {"phase", "exit_code"} | null`. Event `pane.command_finished
  {pane, exit_code}` drained where the OSC 52 clipboard request is drained.
- Do not claim end-to-end support: ConPTY may swallow it and shells need integration.
- Tests: `osc133_marks_survive_chunked_input`, `osc133_d_parses_exit_code_and_rejects_garbage`.

## Hard rules

- No `git add/commit/stash/checkout/switch/reset/rebase/clean/restore`. No push. No restarts.
  Do not touch the installed CrewDesk or the live hub.
- Never run cargo with the live environment. Use only the isolated wrapper:
  `R3_ROOT=<your worktree> R3_TARGET=<your worktree>/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh <args>`.
- Additive JSON/events/config only. Do not weaken or delete existing tests.
- Keep modules under ~600 lines; split tests into `tests.rs`.

## Checks (run all, via the wrapper, in your worktree)

1. `fmt --all --check`
2. `clippy --locked --workspace --all-targets -- -D warnings`
3. `build --locked --workspace --bins`
4. `test --locked --workspace --no-fail-fast` — baseline failures are only the 3 tests in
   `tests/plugin_pane_path.rs`; anything else is yours.

## Report

Write `docs/team/r3-guardrails-attention/report-A.md` (or `report-B.md`) **in your worktree**:
what changed per spec item, test names, exact command lines and summarised results,
deviations, then the shared report block from `AGENTS.md`.

## Round 3b — review fixes (from `review-codex-1.md`, REQUEST_CHANGES)

Both implementers now work in the **integration worktree `F:\CrewDesk-r3`** (branch
`feat/round3-guardrails`, already contains A + B). Never commit. The other implementer edits
other files at the same time: if a build fails in a file you do not own, wait and retry; do
not edit it. Use your own target dir:
`R3_ROOT=/f/CrewDesk-r3 R3_TARGET=/f/CrewDesk-r3/target/<A|B> bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh <args>`.
Read `docs/team/r3-guardrails-attention/review-codex-1.md` (its appendix harnesses reproduce
each finding; turn them into real tests).

### B owns: `src/guard.rs`, `src/guard/**`, `tests/guard_cli.rs`, `src/api/pane/resume.rs`,
`src/api/pane/keys.rs`, `src/api/pane/layout.rs`, `src/api/pane/submit.rs`, `src/workspace.rs`,
`src/server/conn.rs`, `src/server/exec.rs`, and in `src/api/agent.rs` only the AgentPrompt /
AgentSendKeys write path.

1. **P1 PaneResume bypass.** Admit `PaneResume` (hold + pause-all) and re-check inside the lock
   that performs the write. Test: hold / pause-all ⇒ resume writes zero bytes, returns
   `pane_held` / `guard_paused`.
2. **P1 Check at write time, not only at entry.** Every API write (paste, keys, and every
   delayed Enter after the lock is released in `AgentPrompt`, `PaneRun`, `PaneSendKeys`,
   `PaneSubmit`) must check guard state under the same `State` lock that performs that write.
   Use a `&State` check helper (`GuardState::refuse(pane) -> Option<ApiError>` or similar);
   never call the locking `guard::admit` while holding the lock. A hold that returns between
   paste and Enter must stop the Enter. Tests: the review's
   `hold_between_paste_and_enter_must_stop_enter` interleaving for `AgentPrompt` and `PaneRun`
   (recording writer), asserting no `\r` after the hold.
3. **P1 Git short options with attached values.** Parse per subcommand: `git clean -e<pat>` /
   `-e <pat>` consumes a value (so `git clean -enode_modules -fd` ⇒ `git-clean-force`),
   `git push -o<opt>` / `--push-option` consumes a value (so `git push -ofoo` ⇒ allowed,
   `git push -ofoo --force-with-lease` ⇒ allowed), and grouped flags (`-fd`, `-xfd`, `-nf`)
   still work. Regression tests for every example in the review plus the existing ones.
4. **Programmatic paths found in the bypass inventory.**
   - `PaneSplit`, `WorkspaceCreate`, `TabCreate` with a `command` that is typed into the new
     pane via `pane::submit` (non native-startup path): refuse with `guard_paused` during
     pause-all and apply command rules (`command_blocked`) before creating anything. The
     native-startup argv path also gets the command rules and pause-all check, since it runs
     the command. Tests for both.
   - Legacy CLI `send-keys` / `run`-style commands through `conn_run` → `exec.rs`: refuse on
     a held pane or during pause-all (no command rules there). Keep the human `:` prompt and
     `ClientMsg::Event` key paths exempt. Test.

### A owns: `src/attention.rs`, `src/attention/tests.rs`

5. **P2 Same-rule re-activation loses edges.** Track the output generation (`output_mark`):
   when a stored hint's mark is stale, emit `active:false` before adopting a new hint, then
   `active:true` for the new generation, even with the same rule. Repeated refreshes on the
   same mark still emit nothing. Test: the review's `attention_same_rule_output_must_emit_edges`
   (true/false/true = 3 events).

### Both

- Run fmt, clippy (-D warnings) and the relevant tests in your target dir; B also runs the full
  `test --workspace --no-fail-fast` at the end (A must have finished; check
  `docs/team/r3-guardrails-attention/report-A-3b.md` exists first).
- Report: `docs/team/r3-guardrails-attention/report-A-3b.md` / `report-B-3b.md`, each finding →
  fix → test names → command results, then the shared report block.

## Round 3c — second review fixes (from `review-codex-2.md`, BLOCK)

Implementer B only, in `F:\CrewDesk-r3`. Never commit. Target dir `target/B`. Run guard tests with
`--test-threads=1` under `timeout 900`. Never hold the `State` lock while calling anything that
locks `shared`.

B additionally owns for this round: `src/api/pane/mod.rs` (`send_text`),
`src/server/exec/session_cmds.rs`, `src/server/create.rs`, `src/server/split.rs`.

1. **P1 `PaneSendText` write-time check.** In `send_text`, call `st.guard.refuse(pid)?` (or the
   equivalent lock-free check) inside the same lock, right before `write_pane`. Test the real
   two-phase interleaving: `guard::admit` passes → hold / pause-all lands → real handler ⇒ zero
   bytes, `pane_held` / `guard_paused` (the review's `send_text_rechecks_after_admission`).
   Audit every other API write once more for the same admission-to-write gap.
2. **P1 Empty attached value.** In `src/guard/rules.rs`, keep whether `split_once('=')`
   succeeded: only an option with **no `=`** consumes the next token; `--opt=` and `--opt=""`
   never do. Regression tests: `git clean --exclude= -fd`, `git clean --exclude="" -fd` ⇒
   `git-clean-force`; `git push --push-option= --force origin main`,
   `git push --push-option="" -f origin main` ⇒ `git-push-force`; keep all existing cases.
3. **P2 Human `:` startup command exemption.** Carry the input source (human vs programmatic)
   along the startup-command path (`State::exec` `NewWindow`/`SplitWindow` →
   `create.rs`/`split.rs` → typed startup submit) so a human `:` new/split command is typed even
   during pause-all or on panes affected by holds, while API and socket-CLI creates stay
   guarded (their existing refusal tests must still pass). Test: the review's
   `human_new_window_command_must_remain_exempt` (pause-all, human `:` new-window with a
   command ⇒ the command is written, no `startup command failed` log) plus the split variant.

Docs (finding 4) are the supervisor's. Checks: fmt, clippy -D warnings, build --bins,
guard tests single-threaded, then the full workspace test. Report:
`docs/team/r3-guardrails-attention/report-B-3c.md`.
