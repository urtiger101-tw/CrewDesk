# Round 3 Report — Implementer A (A1 Prompt Heuristic, A2 OSC 133)

**Outcome:** Completed A1 (tier-3 prompt heuristic) and A2 (tier-2 OSC 133 parser + event drain) in worktree `F:\CrewDesk-r3a` (branch `r3/attention`), staying strictly within Implementer A's owned files and hunks. `fmt`, `clippy`, and `build` pass with zero warnings; `test --locked --workspace --no-fail-fast` passes 1,829 tests across the workspace with only the 3 expected baseline failures in `tests/plugin_pane_path.rs` (0 new failures). No git state-changing commands were run.

## Plan

1. **A1 — Prompt heuristic**
   - Add `attention_heuristic: bool` (default `true`) and `attention_quiet_ms: u64` (default `3000`) to `Config` with serde kebab-case aliases and runtime `Config::set` support.
   - Create `src/attention.rs` (239 lines) and `src/attention/tests.rs` (333 lines):
     - `PromptHint { rule: &'static str, output_mark: Instant }`.
     - `quiet_window(cfg)` clamping `attention-quiet-ms` to at least `busy-secs`.
     - Pure `classify(lines: &[&str]) -> Option<&'static str>` over the last 6 non-empty visible rows, case-insensitive, matching `yes-no`, `allow`, `press-enter`, and `numbered-yes`.
     - `refresh(shared)` following `agent_detection::refresh`: sample visible rows via `Pane::vt` under lock (preserving scrollback offset and containing vt100 panics), classify outside the lock, apply hints back under lock only when eligible and `mark == p.last_output`, emit edge-triggered `pane.attention {pane, rule, active}`, relayout changed panes, and call `autofocus_update`.
   - Add `Pane.prompt_hint` and `Pane::active_prompt_hint(&self, cfg)` so new output (`last_output != output_mark`), explicit agent reports, missing `detected_agent`, or `attention-heuristic = off` immediately invalidate the hint with no reader-thread change.
   - Extend `api::agent::derive_status` with a `prompt: bool` input (`None` + quiet + valid hint ⇒ `Blocked`; explicit report always wins) without changing `Occupant::check` or `agent prompt` refusal on unreported panes.
   - Wire `mod attention;` in `src/lib.rs`, `crate::attention::refresh(&sh);` in `src/server.rs` housekeeping next to `agent_detection::refresh`, and `"attention_hint"` in `pane_json` (`src/api/mod.rs`).
   - Update `docs/agent-detection.md` and `docs/automation.md`.

2. **A2 — OSC 133**
   - Add `ShellPhase` (`prompt | input | running | finished`), `ShellMark { phase, exit_code: Option<i32> }`, `PaneCallbacks.shell: Option<ShellMark>`, and bounded `PaneCallbacks.command_finished: Vec<Option<i32>>` in `src/server/model.rs`.
   - Extend `PaneCallbacks::unhandled_osc` to parse `133;A|B|C` and `133;D[;code]`, rejecting non-integer / overflowing / malformed exit codes and unknown phases without mutating state.
   - Drain `command_finished` in `src/server/spawn.rs` next to `clipboard.take()` and record `pane.command_finished {pane, exit_code}` events.
   - Expose `"shell": {"phase", "exit_code"} | null` in `pane_json` (`src/api/mod.rs`).
   - Add chunked and garbage-rejection tests in `src/server/tests.rs` and document parser-only scope (ConPTY may swallow OSC 133; shells need integration).

## Files and Functions Changed

- `src/attention.rs` (new, 239 lines): `PromptHint`, `quiet_window`, `classify`, `classify_line`, `contains_word_start`, `matches_numbered_yes`, `visible_rows`, `refresh`.
- `src/attention/tests.rs` (new, 333 lines): 7 unit/integration tests for A1.
- `src/lib.rs`: added `mod attention;`.
- `src/config.rs`: added `Config::attention_heuristic`, `Config::attention_quiet_ms`, `Default` values, `Config::set` arms (`"attention-heuristic"`, `"attention-quiet-ms"`), and `tests::attention_config_defaults_toml_and_set`.
- `src/server/model.rs` (420 lines): added `ShellPhase`, `ShellMark`, `OSC133_MAX_PENDING`, `PaneCallbacks::{shell, command_finished, handle_osc133}`, `parse_osc133_exit_code`, updated `PaneCallbacks::unhandled_osc`, added `Pane::prompt_hint` and `Pane::active_prompt_hint`.
- `src/server.rs`: added `crate::attention::refresh(&sh);` next to `crate::agent_detection::refresh(&sh);` in the housekeeping loop.
- `src/server/spawn.rs`: initialized `prompt_hint: None` on `Pane`, added `record_command_finished`, and drained `command_finished` right next to `app_clipboard` in `spawn_pane_reader`.
- `src/server/arrangements/tests.rs`: initialized `prompt_hint: None` in `mock_pane_state`.
- `src/api/agent.rs`: updated `status` and `derive_status` to take `prompt: bool`; updated `status_without_report_uses_heuristic` and `reported_state_wins_except_idle_with_unseen_output` to verify `prompt = false` and `prompt = true`.
- `src/api/mod.rs`: added `"attention_hint"` and `"shell"` keys to `pane_json`.
- `src/server/tests.rs`: added `osc133_marks_survive_chunked_input` and `osc133_d_parses_exit_code_and_rejects_garbage` (including `pane_json["shell"]` and `pane.command_finished` event drain assertions).
- `docs/agent-detection.md`: documented tier-3 prompt heuristic, config keys, `attention_hint` / `pane.attention`, detected-agent-only restriction, and tier-2 OSC 133 parser-only support & ConPTY/shell-integration caveats.
- `docs/automation.md`: updated the auto-focus section ("no new status heuristics") to describe the detected-agent-only prompt heuristic and confirm plain shell output never creates a focus target.

## Spec Coverage & Tests

### A1 — Prompt heuristic
- Pure tail classifier (`yes-no`, `allow`, `press-enter`, `numbered-yes`, case-insensitive, last 6 non-empty rows):
  - `attention::tests::classify_matches_confirm_prompts_only_in_tail`
  - `attention::tests::scrolled_away_prompt_is_ignored`
- Quiet-window + `detected_agent`-only gating, `attention-quiet-ms` clamped to `>= busy_secs`, `pane_json["attention_hint"]`, and unchanged `agent prompt` refusal on unreported panes:
  - `attention::tests::hint_requires_quiet_and_detected_agent`
- Immediate invalidation on new output (`last_output != output_mark`) with no reader-thread change:
  - `attention::tests::new_output_invalidates_hint`
- Explicit report precedence (`derive_status` + `status` + `pane_json`):
  - `attention::tests::explicit_report_outranks_hint`
  - `api::agent::tests::status_without_report_uses_heuristic`
  - `api::agent::tests::reported_state_wins_except_idle_with_unseen_output`
- Runtime config `attention-heuristic = on|off` clearing hints and `attention-quiet-ms` parsing:
  - `attention::tests::heuristic_off_clears_hints`
  - `config::tests::attention_config_defaults_toml_and_set`
- Edge-triggered `pane.attention {pane, rule, active}` event recording:
  - `attention::tests::attention_event_fires_once_per_edge`

### A2 — OSC 133
- `PaneCallbacks::unhandled_osc` parsing of `133;A|B|C` and `133;D[;code]`, chunked input across BEL and ST terminators, `ShellMark` storage, `pane_json["shell"]`, `pane.command_finished {pane, exit_code}` drain, and rejection of malformed exit codes / unknown phases:
  - `server::tests::osc133_marks_survive_chunked_input`
  - `server::tests::osc133_d_parses_exit_code_and_rejects_garbage`

## Exact Commands & Verification Results

All cargo commands were executed in `F:\CrewDesk-r3a` exclusively via the isolated wrapper (`R3_ROOT=/f/CrewDesk-r3a`, `R3_TARGET=/f/CrewDesk-r3a/target/r3`, Git Bash `C:\Program Files\Git\usr\bin\bash.exe`):

1. **Check 1 — `fmt --all --check`**
   - Command:
     `R3_ROOT=/f/CrewDesk-r3a R3_TARGET=/f/CrewDesk-r3a/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh fmt --all --check`
   - Result: **PASS** (exit 0, no diffs).

2. **Check 2 — `clippy --locked --workspace --all-targets -- -D warnings`**
   - Command:
     `R3_ROOT=/f/CrewDesk-r3a R3_TARGET=/f/CrewDesk-r3a/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings`
   - Result: **PASS** (`Finished dev profile [unoptimized + debuginfo] target(s) in 11.46s`, 0 warnings).

3. **Check 3 — `build --locked --workspace --bins`**
   - Command:
     `R3_ROOT=/f/CrewDesk-r3a R3_TARGET=/f/CrewDesk-r3a/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh build --locked --workspace --bins`
   - Result: **PASS** (`Finished dev profile [unoptimized + debuginfo] target(s) in 0.46s`).

4. **Check 4 — `test --locked --workspace --no-fail-fast`**
   - Command:
     `R3_ROOT=/f/CrewDesk-r3a R3_TARGET=/f/CrewDesk-r3a/target/r3 bash F:/CrewDesk/target/r3-tools/crewdesk-cargo.sh test --locked --workspace --no-fail-fast`
   - Result: **1,829 passed, 3 failed (baseline only), 6 ignored** across the workspace:
     - `crew --lib`: `1627 passed; 0 failed; 5 ignored` (all 7 `attention::tests::*`, both `server::tests::osc133_*`, `config::tests::attention_config_defaults_toml_and_set`, and updated `api::agent::tests::*` passed).
     - `crewdesk-proto`: `30 passed; 0 failed`.
     - `crewdesk-sessions` (lib + integration): `39 passed; 0 failed`.
     - `crew` integration suites: all passed except the 3 documented baseline failures in `tests/plugin_pane_path.rs` (`4 passed; 3 failed`: `fresh_panes_get_enabled_paths_and_record_their_own_snapshots`, `confirm_before_bindings_prepare_paths_when_confirmation_is_disabled`, `restored_panes_resolve_the_current_plugins_and_keep_saved_path_overrides`).

## Deviations & Assumptions

- **`ShellPhase` JSON strings:** Serialized lowercase as `"prompt"` (`133;A`), `"input"` (`133;B`), `"running"` (`133;C`), `"finished"` (`133;D`), consistent with CrewDesk's existing lowercase JSON enums (`Status`, `Direction`, etc.).
- **OSC 133 trailing params & pending queue cap:** Accepted optional trailing shell metadata parameters (e.g. `133;C;aid=42`, `133;D;0;aid=9`) while strictly rejecting non-decimal / `+`-prefixed / overflowing `i32` exit codes and unknown phases. Buffered `command_finished` events are capped at 32 per reader drain (`OSC133_MAX_PENDING`) to prevent a single PTY read from flooding the 512-entry event journal.
- **Word boundaries in `attention::classify`:** `allow?` checks for a non-alphabetic preceding char (rejecting `swallow?`), `numbered-yes` checks a non-alphanumeric trailing char after `yes` (rejecting `❯ 1. Yesterday`), and `yes-no` also accepts `(yes/no)` alongside `[y/n]`, `(y/n)`, and `[yes/no]`.
- **Event payload `"pane"` field:** Both `pane.attention` and `pane.command_finished` pass `Some(id)` to `Journal::record` (setting top-level `pane_id: "pN"` for `--pane` filtering) and include `"pane": "pN"` in `data` to match the `{pane, rule, active}` / `{pane, exit_code}` spec shapes.
- **End-to-end ConPTY OSC 133:** Not claimed or live-tested on ConPTY; parser-level unit tests and event-drain tests verify daemon handling only.

## Anything Not Done

None within Implementer A's scope. Merging with Implementer B's branch (`r3/guard`), `CHANGELOG.md`, and commits remain with the supervisor.

---

```text
Agent Role: Implementer A
Instruction File: F:\CrewDesk\AGENTS.md, F:\CrewDesk\agents\implementer\AGENTS.md, F:\CrewDesk\docs\team\r3-guardrails-attention\brief.md
Assigned Task: Round 3 — A1 Prompt heuristic and A2 OSC 133 in F:\CrewDesk-r3a (branch r3/attention)
Files Modified: src/attention.rs (new), src/attention/tests.rs (new), src/lib.rs, src/config.rs, src/server/model.rs, src/server.rs, src/server/spawn.rs, src/server/arrangements/tests.rs, src/api/agent.rs, src/api/mod.rs, src/server/tests.rs, docs/agent-detection.md, docs/automation.md, docs/team/r3-guardrails-attention/report-A.md (new)
Tests Executed: Isolated wrapper checks 1–4: fmt --all --check; clippy --locked --workspace --all-targets -- -D warnings; build --locked --workspace --bins; test --locked --workspace --no-fail-fast
Verification Results: VERIFIED — fmt PASS (0 diffs); clippy PASS (0 warnings); build PASS; workspace test 1,829 passed / 3 failed (only the 3 expected baseline failures in tests/plugin_pane_path.rs) / 6 ignored; crew --lib 1,627 passed / 0 failed / 5 ignored including all 9 required A1/A2 tests plus config & derive_status tests. Live ConPTY OSC 133 end-to-end delivery: NOT_RUN (parser-only per spec; ConPTY may swallow OSC 133).
Unresolved Issues: None (3 baseline failures in tests/plugin_pane_path.rs are pre-existing per brief).
Handoff Notes: Assumptions documented above: ShellPhase serializes as "prompt"|"input"|"running"|"finished"; OSC 133 accepts optional trailing metadata params after A/B/C and after a valid i32 exit code on D, and caps pending command_finished events at 32 per drain; yes-no also matches (yes/no); pane.attention and pane.command_finished set both event.pane_id and data.pane to "pN". No git state-changing commands were executed; ready for independent review and supervisor integration.
```
