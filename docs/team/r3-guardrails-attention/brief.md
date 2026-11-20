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
