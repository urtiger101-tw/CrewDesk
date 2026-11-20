# Report A — Round 3b (attention fix, finding 5)

Implementer: A (implementer role, `agents/implementer/AGENTS.md`).
Worktree: `F:\CrewDesk-r3` (integration worktree, branch `feat/round3-guardrails`).
Owned files this round: `src/attention.rs`, `src/attention/tests.rs`. Nothing else was edited.
No git state change of any kind was run.

## Outcome

**Finding 5 (P2, same-rule re-activation loses edges) is fixed and covered by a regression test.**
`fmt --all --check`, `clippy --locked --workspace --all-targets -- -D warnings`, the scoped
`test --locked -p crew --lib attention`, the whole `-p crew --lib` suite and
`build --locked --workspace --bins` all pass in this worktree.

## Plan

1. Re-read the review (`review-codex-1.md` finding 4 / brief Round 3b item 5) and the current
   edge logic in `attention::refresh`.
2. Change the edge decision from "compare the rule only" to "compare the stored hint **including
   its output generation** (`output_mark`)". A stale mark means the previous generation was already
   ended by newer output, so the next refresh must emit `active:false` for it before emitting
   `active:true` for the newly detected generation — even when the rule id is identical.
3. Keep the unchanged guarantees: the same mark refreshed repeatedly emits nothing, `changed_panes`
   / relayout / autofocus are still driven only by real transitions, and the hint validity rule
   (`last_output == output_mark`) is untouched, so `active_prompt_hint`, `derive_status` and
   `pane_json` behave exactly as before.
4. Turn the review's appendix harness (`attention_same_rule_output_must_emit_edges`) into a real
   unit test in `src/attention/tests.rs`, asserting 3 events (true / false / true) and, additionally,
   that repeated refreshes on the same generation stay silent and that a *different* rule on a new
   generation also produces the pair (false for the old rule, true for the new one).

## Files and functions changed

### `src/attention.rs`

- `refresh(shared)` (the write-back loop):
  - Removed the rule-only comparison (`prev_rule` / `next_rule`).
  - Now `stored = p.prompt_hint` is compared against `desired: Option<PromptHint>` as a whole
    (rule **and** `output_mark`). On any change the stored hint is updated and the transition is
    recorded as an ordered edge pair: `active:false` for the previous hint's rule, then
    `active:true` for the new hint's rule. Previously the `(_, Some(rule))` arm swallowed the
    reactivation when the rule was unchanged.
  - `changed_panes` (→ `relayout_pane` + `autofocus_update`) is still pushed only when the stored
    hint actually changes, so repeated ticks on the same generation still do nothing.
- `PromptHint` doc comment: states explicitly that a hint is bound to one output *generation* and
  that two hints with the same rule but different marks are different generations. No API/JSON
  change (`attention_hint` is still `{"source": "prompt-heuristic", "rule"}`, event payload is
  still `{pane, rule, active}`).

### `src/attention/tests.rs`

- New test `attention_same_rule_output_must_emit_edges` (the review's harness, made a real test):
  - Uses the permitted runtime values `busy_secs = 0.0`, `attention_quiet_ms = 0` so the test drives
    output generations directly instead of sleeping.
  - First `refresh` on `Allow?` ⇒ exactly 1 event, `allow`/`active:true`.
  - Bump `last_output` (simulating the reader thread recording new output) ⇒
    `active_prompt_hint()` is immediately `None` (unchanged guarantee).
  - Second `refresh` re-detects `allow` on the new generation ⇒ **3 events total**:
    `allow`/`true`, `allow`/`false`, `allow`/`true`.
  - Two more refreshes on the same generation ⇒ still 3 events (no repeats).
  - A new generation with a different prompt ⇒ 5 events, with `allow`/`false` then `yes-no`/`true`.

## How the finding is fixed (finding → fix → test)

| Finding | Fix | Test |
|---|---|---|
| 5 — after new output invalidates a hint, re-hitting the same rule emits no active edge (only 1 event instead of true/false/true) | `attention::refresh` now compares the stored hint including `output_mark`, ends the previous generation with `active:false`, then activates the new generation with `active:true`, even when the rule id is the same | `attention::tests::attention_same_rule_output_must_emit_edges` |

Why this ordering and not "just re-emit true": the review asks for the *invalidation* of the old
generation to be visible to event subscribers (`active:false`) followed by the new activation, which
is also what a consumer that tracks `active` needs in order to tell generations apart. Repeated
refreshes on the same mark remain silent, so the journal stays edge-triggered.

Pre-existing behaviour kept: an explicit report still outranks the hint
(`explicit_report_outranks_hint`), `attention-heuristic=off` still clears hints
(`heuristic_off_clears_hints`), the first-edge/inactive-edge behaviour is unchanged
(`attention_event_fires_once_per_edge`), and status mapping is unchanged
(`new_output_invalidates_hint`, `hint_requires_quiet_and_detected_agent`).

## Checks actually run (Git Bash, isolated wrapper)

Wrapper prefix used for every cargo invocation (no direct `cargo`, no live environment):

```bash
R3_ROOT=/f/CrewDesk-r3 R3_TARGET=/f/CrewDesk-r3/target/A bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh
```

| Command (args after the prefix) | Result |
|---|---|
| `fmt --all --check` | first run FAILED with one rustfmt diff in `src/attention/tests.rs` (my `assert_eq!` on one line); fixed by hand into rustfmt's shape. Rerun: **exit 0, no output** |
| `clippy --locked --workspace --all-targets -- -D warnings` | **PASS**, exit 0, `Finished dev profile ... in 48.84s` |
| `test --locked -p crew --lib attention` | `test result: ok. 29 passed; 0 failed; 0 ignored; 0 measured; 1617 filtered out; finished in 0.26s` (includes `attention_same_rule_output_must_emit_edges`) |
| `build --locked --workspace --bins` | **PASS**, exit 0, `Finished dev profile ... in 36.11s` |
| `test --locked -p crew --lib -- --test-threads=1` | first attempt: `1598 passed; 43 failed; 5 ignored` in files I do not own (see below). After implementer B's concurrent build, rerun: **`test result: ok. 1641 passed; 0 failed; 5 ignored` in 126.29s** |
| `test --locked -p crew --lib` (default parallel) | **`test result: ok. 1641 passed; 0 failed; 5 ignored; 0 measured; 0 filtered out; finished in 40.22s`** |

Scoped attention tests, all passing in the last run:

```text
attention::tests::classify_matches_confirm_prompts_only_in_tail ... ok
attention::tests::scrolled_away_prompt_is_ignored ... ok
attention::tests::hint_requires_quiet_and_detected_agent ... ok
attention::tests::attention_same_rule_output_must_emit_edges ... ok   (new)
attention::tests::new_output_invalidates_hint ... ok
attention::tests::explicit_report_outranks_hint ... ok
attention::tests::heuristic_off_clears_hints ... ok
attention::tests::attention_event_fires_once_per_edge ... ok
```

### Note on the one intermediate failing run

The first `test --locked -p crew --lib -- --test-threads=1` reported 43 failures, all in files owned
by implementer B or in environment-sensitive suites:
`api::pane::layout::tests::creation_commands_reach_new_panes_on_server_paths`,
seven `api::pane::submit::tests::*`, ~25 `automation::{decision,orchestrator,process,router,workflow}::*`,
`brand::tests::child_boundary_*`, `clipboard::tests::*`, `metadata::display::tests::*`,
`plugins::process::guard_boundary_tests::*`, `render::aurora::tests::*`,
`worktree::tests::dry_run_remove_*`, `desktop_acme::controller::tests::*`. No `attention::*` test
failed. These are the guard-shim/PATH- and adapter-environment-sensitive suites that implementer B was
editing/building at the same time (the reviewer saw the same class of baseline failures for
`tests/plugin_pane_path.rs`). Per the brief I did not touch those files: I waited for B's build and
reran, and the same command then passed 1641/0. The intermediate result is recorded here rather than
silently dropped.

## Not done / not claimed

- Only finding 5 was in scope. Findings 1–4 (guard/resume/Enter interleaving/rules) belong to
  implementer B and were not touched.
- I did not run the workspace-wide `test --workspace --no-fail-fast` (the brief gives that to B after
  A finishes) or the integration targets; only `-p crew --lib` plus `build --workspace --bins`.
- I did not reproduce the reviewer's raw rustc harness; the harness scenario is now a normal unit
  test instead.
- `docs/agent-detection.md:84-88` still describes the events as generic "edge-triggered"; the new
  generation-pair semantics (false before true when the same rule re-fires) is not spelled out there.
  That file is not in this round's owned set for A, so I left it unchanged — see handoff.
- No live-hub, GUI, real-ConPTY or real-agent verification was performed; all evidence is unit-test
  level. The `136`-event queue cap and other pre-existing limitations are unchanged.

## Assumptions

- "Subscribers have seen" is taken to be the stored `pane.prompt_hint`, because hints are only ever
  cleared or replaced by `refresh` (nothing else in the tree writes `prompt_hint`, verified with
  `grep -rn prompt_hint src/`). So a stale stored mark does mean the `active:false` edge was never
  emitted.
- Emitting the pair on the refresh that adopts the new generation (rather than synthesising an edge
  from the reader thread) keeps the "no reader-thread change" property required by the A1 spec.

```text
Agent Role: Implementer A
Instruction File: F:\CrewDesk\AGENTS.md; F:\CrewDesk\agents\implementer\AGENTS.md; docs/team/r3-guardrails-attention/brief.md (Round 3b)
Assigned Task: Fix review finding 5 (P2 same-rule re-activation loses attention edges) in F:\CrewDesk-r3, editing only src/attention.rs and src/attention/tests.rs
Files Modified: src/attention.rs, src/attention/tests.rs, docs/team/r3-guardrails-attention/report-A-3b.md (this report)
Tests Executed: fmt --all --check; clippy --locked --workspace --all-targets -- -D warnings; test --locked -p crew --lib attention (29 passed); build --locked --workspace --bins; test --locked -p crew --lib -- --test-threads=1 (1641 passed, 5 ignored); test --locked -p crew --lib (1641 passed, 5 ignored)
Verification Results: finding 5 fixed and covered by attention::tests::attention_same_rule_output_must_emit_edges (true/false/true = 3 events, repeats silent); fmt/clippy/build/lib tests PASS in the isolated target; one intermediate lib run failed only in files owned by implementer B and passed after B's build
Unresolved Issues: none in my scope; findings 1-4 remain with implementer B; docs/agent-detection.md does not describe the new generation-pair edge semantics (not owned by A this round)
Handoff Notes: Supervisor — please have the reviewer re-check `attention::refresh` edge ordering; if the docs wording should mention that a same-rule re-hit emits active:false then active:true, assign docs/agent-detection.md to its owner. No git operations were run by me; the working tree also contains B's in-flight edits.
```