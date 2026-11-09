# P3 report: floating subagent views, controller GUI, generic launch

## Final status, 2026-11-10 01:21 (supersedes all text below where they differ)

READY FOR INTEGRATION AND INDEPENDENT REVIEW. Complete candidate: `target/r14-p3` with the frozen P1 files lead synced (hashes re-compared to `target/r14-p1`: no differences). The controller GUI and Launch are new since `review.md` and have not been reviewed. Native GUI, a real socket, real provider hooks and the full suite are NOT_RUN.

### Checks on the complete candidate

Rust 1.96.1. `CREW*`/`TMUXLIKE*` cleared, `USERPROFILE` kept. Tests used private `HOME`, `APPDATA`, `LOCALAPPDATA`, a private `CREWDESK_SOCKET`, and `CREWDESK_TEST_PACKAGE_BIN=target\r14-p3\target\debug`. Synthetic local children only; no model or paid call.

| Command | Exit | Result |
|---|---|---|
| `cargo +1.96.1 fmt --all --check` | 0 | clean |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | 0 | Finished |
| `cargo +1.96.1 build --locked --workspace --bins` | 0 | Finished |
| `test --locked --lib subagent` | 0 | 73 passed |
| `test --locked --lib controller` | 0 | 39 passed |
| `test --locked --lib launch` | 0 | 27 passed |
| `test --locked --lib automation` | 0 | 84 passed |
| `test --locked --lib desktop_acme::` | 0 | 374 passed |
| `test --locked --lib desktop_protocol` | 0 | 25 passed |
| `test --locked --lib desktop_backend` | 0 | 13 passed |
| `test --locked --lib server::desktop` | 0 | 42 passed |
| `test --locked --lib integrations` | 0 | 24 passed |
| `test --locked --lib events` | 0 | 16 passed |
| `test --locked --lib api::` | 0 | 104 passed, 3 ignored |
| `test --locked --test automation_controller_tests` | 0 | 5 passed |

Filters overlap, so the counts are not additive. The 7 `api::` failures reported earlier passed once the package path was set, which confirms they were environmental.

### Controller GUI (overflow menu → Controller…)

Flow: Compose (model and effort, task, working folder, write scopes, agent selection) → Review plan → explicit Start dispatch → progress, messages, Pause, Stop. Built on `propose_plan`, `execute_plan`, `inspect_plan_state`, `controller_status`. Lives in `src/desktop_acme/controller.rs`, `controller/store.rs`, `controller/view.rs`.

Files, under `<CrewDesk home>/controller/`:
- `config.json`: the P1 `Config`. The GUI writes only model and effort; mode and adapter command stay as set.
- `agents.json`: operator-maintained approved agents. There is no GUI editor and the GUI never invents commands:
  `[{"id":"dev","capabilities":["code"],"command":["agy","-p","{prompt}"]}]`
- `plan-<ms>.json`, its state file, and `current-plan.txt`.

| Fallback situation | Behaviour | Test |
|---|---|---|
| No config | "local rules, offline"; proposal works with no model | `no_configuration_means_offline_local_rules` |
| Invalid config | Reason shown, proposing disabled, draft kept, no substitution | `an_invalid_configuration_is_shown_and_never_replaced` |
| Adapter unavailable, timeout, malformed (luna) | Reason shown, draft kept, retry offered | `proposal_failures_keep_the_draft_and_offer_a_retry` |
| Same in auto mode | Red "using local rules" with the reason; the plan never credits the model | `a_local_fallback_never_looks_like_the_controller_ran` |
| Mid-run failure, tasks of unknown outcome | "Interrupted", Check status only, no Resume | `a_mid_run_error_with_unknown_tasks_offers_inspection_not_retry` |
| Mid-run failure, settled tasks | Explicit Resume | `a_mid_run_error_with_settled_tasks_can_resume_explicitly` |
| Reopen with unfinished plan | Shown and waits for the operator | `opening_finds_unfinished_work_and_waits_for_the_operator`, `opening_never_offers_to_rerun_tasks_of_unknown_outcome` |
| Terminal use without the panel | Unaffected; closing keeps the draft and any run | `the_controller_is_optional_and_closing_it_keeps_the_draft` |
| End to end, no replay | Local rules plus a synthetic agent; Resume after finish runs nothing | `compose_review_start_and_finish_with_local_rules_and_a_synthetic_agent` |

Limits:
- Pause and Stop send the same P1 signal: no new tasks start and in-flight workers finish. Neither kills a running agent. Stop only withholds Resume in this session.
- Interrupted plans cannot be reconciled from the GUI. The operator inspects them, or uses New task to set them aside.
- Mode and adapter command are not editable in the GUI.
- Plan files are not cleaned up.

### Generic Launch (overflow menu → Launch subagent…, or CLI)

```text
crewdesk-hub integration subagent launch [--pane pN] [--source ID] [--child ID]
    [--agent KIND] [--label TEXT] [--cwd DIR] -- PROGRAM [ARG...]
```

Works with no controller or model. Runs the exact argv with no shell and stdin closed. Output streams to the float. The card closes on the owned process's real exit as completed, failed or cancelled. The GUI parser treats `&&`, `|`, `$HOME` and `%PATH%` as ordinary text and keeps Windows backslashes. A GUI-launched card has ■ to cancel it. The CLI also prints the output, exits with the child's status (130 cancelled, 127 not started), and Ctrl-C ends the child and reports it.

**Supported:** noninteractive programs, for example `agy -p "..."`. **Not supported:** programs that need a terminal or typed input; there is no PTY, and approval prompts cannot be answered.

Tests: `output_is_streamed_before_the_child_exits_and_completion_comes_last`, `a_nonzero_exit_is_reported_as_failure_with_its_code`, `a_missing_program_is_reported_and_closes_its_view`, `cancel_ends_the_owned_child_and_reports_cancelled`, `a_refused_view_never_starts_the_program`, `parallel_launches_stay_isolated_and_each_closes_only_itself`, `a_closed_parent_pane_ends_a_quiet_child`, `a_program_argument_is_passed_literally_without_a_shell`.

Limits:
- Local hub only; the dialog says so on a remote hub.
- After a normal exit, descendants that outlive the child are not killed. On cancel, the Windows tree is found by a process snapshot at that moment.
- Output is decoded as UTF-8, so legacy code-page text can garble.
- If the runner itself is killed abruptly, its card stays until the parent pane closes.
- Ending owned children when the window closes (up to 1.5 s) is implemented in `Drop` and not exercised by a real window close.

### Support matrix

| CLI | Lifecycle | Close | Progress |
|---|---|---|---|
| Claude Code | Hooks, once the owner configures them | Foreground children: parent `Agent`/`Task` result `completed`. Background: stop unconfirmed | `PreToolUse` summaries, if tool hooks carry `agent_id` (unverified) |
| Codex 0.167.0 | Hooks, once configured and trusted | No verified terminal signal: stop unconfirmed | `PreToolUse` summaries |
| agy 1.5.3 and other CLIs | CrewDesk Launch, noninteractive | Real process exit | Live stdout and stderr |
| Any producer | Explicit `integration subagent` events | Explicit `complete` | Explicit `output` |

Hook-based automation is off until the owner configures it. Claude also needs `PostToolUse` with matcher `Agent|Task`, using the same command as the other hooks. Real hook firing is NOT_RUN.

### Files

New: `src/subagent.rs`, `src/subagent_tests.rs`, `src/subagent_launch.rs`, `src/subagent_launch_tests.rs`, `src/integrations/subagent.rs`, `src/integrations/subagent_tests.rs`, `src/desktop_acme/subagent_float.rs`, `src/desktop_acme/subagent_float_tests.rs`, `src/desktop_acme/controller.rs`, `src/desktop_acme/controller/store.rs`, `src/desktop_acme/controller/view.rs`, `src/desktop_acme/controller_tests.rs`, `src/desktop_acme/launch.rs`.

Modified: `src/lib.rs`, `src/api/mod.rs`, `src/server.rs`, `src/server/desktop.rs`, `src/desktop_protocol.rs`, `src/desktop_model.rs`, `src/desktop_backend.rs`, `src/integrations.rs`, `src/desktop_acme/{mod,canvas,chrome,dialogs,host,menu,menu_tests,model}.rs`.

Not touched by P3: `src/automation/**`, `sidebar.rs`, `sidebar_tests.rs`, `Cargo.toml`, `Cargo.lock`, README, root `AGENTS.md`, global settings.

### Shared report block

```text
Agent Role: Implementer (P3, assigned by the owner this round)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: R14 floating subagent views, R14b review fixes, controller GUI, generic Launch
Files Modified: see Files above
Tests Executed: fmt --check; clippy -D warnings; build --bins; scoped --lib filters and automation_controller_tests, listed above
Verification Results: all listed checks exit 0 on the complete candidate; native GUI, real socket, real hooks, full suite NOT_RUN
Unresolved Issues: controller GUI and Launch unreviewed; hooks need owner configuration; Codex and background Claude children have no verified automatic close; limits listed above
Handoff Notes: No Git mutations. Ready for lead integration, independent review of the new code, full isolated suite and native acceptance.
```

---

## Round 14b review fixes (2026-11-10; supersedes conflicting text below)

All four findings in `review.md` are fixed in `target/r14-p3`.

| Finding | Fix | Regression tests |
|---|---|---|
| R14-F1 stop attempt closed a child that could continue | `SubagentStop` now maps to new event `StopReported`: card stays, state Unknown, "stop unconfirmed", no tombstone. New output returns it to Running. `Outcome::Ended` is removed. Foreground Claude children close on the parent's `PostToolUse` for `Agent`/`Task` with `tool_response.status == "completed"` and `agentId`. | `a_stop_attempt_keeps_the_card_and_later_activity_resumes_it`, `a_replayed_output_does_not_undo_a_stop_report`, `a_stop_attempt_is_never_a_completion`, `only_a_finished_claude_agent_tool_result_confirms_completion` |
| R14-F2 overflow children unreachable | ▲▼ paging per group, wheel scrolls a card's text, tiny-pane pill expands the group to the pane area and back. Controls are mouse only. | `every_one_of_five_children_is_reachable_by_paging_in_a_split_pane`, `paging_to_the_last_subagent_never_touches_the_terminal`, `a_tiny_pane_expands_to_the_pane_area_and_back`, `completing_a_paged_child_closes_only_it_and_keeps_the_page_valid`, `the_wheel_reaches_the_oldest_retained_line_and_returns_to_the_newest` |
| R14-F3 same label/agent/child from two sources looked identical | Each card has an identity row: `pN · source · child`, long ids keep both ends. | `identical_children_from_two_sources_read_differently`, `long_ids_sharing_a_prefix_or_suffix_stay_apart` |
| R14-F4 small negotiated frame disconnected | `subagents` is withheld in the welcome below `MIN_FRAME_BYTES` (128 KiB); the terminal connection continues without views. An update that still does not fit is skipped, not written. | `the_smallest_valid_frame_keeps_its_connection_without_the_capability`, `longest_child_metadata_fits_the_smallest_frame_that_gets_the_capability`, `subagent_update_always_fits_and_keeps_every_child_visible` |

Consequences of F1 to weigh:

- **Automatic closing now covers foreground Claude children only.** Background Claude children (`async_launched`) and all Codex children have no terminal signal this adapter can verify. They stay "stop unconfirmed" until an explicit `complete`, the parent pane closes, or the operator presses × (which only hides the card until it changes).
- At the child limit, the oldest unconfirmed stop gives way to a new child, without being marked closed. Later output restores it.
- The Claude terminal mapping comes from strings in the installed binary (`status:"completed"`, the report's `agentId`, `PostToolUse` with `tool_response`). A real run is NOT_RUN. If `agentId` is absent or differs, the card stays "stop unconfirmed", which is the safe side.
- A completed Claude child that is later continued with the same id stays closed (`canContinueAgent` exists), because completed keys are remembered.
- Claude hook configuration must add `PostToolUse` with matcher `Agent|Task`, using the same command as the other hooks.
- Below 128 KiB frames a client gets no subagent views. The built-in desktop uses 1 MiB.

Checks run 2026-11-10 in a scratch copy of `target/r14-p3`, with `src/automation` restored to base 16466fa, because the P1 `orchestrator.rs` synced at 00:54 does not parse (mismatched delimiter at line 343). All other files were identical to the worktree.

| Command | Exit | Result |
|---|---|---|
| `rustfmt --edition 2024 --check` on the 10 changed P3 Rust files (in the worktree) | 0 | clean |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | 0 | Finished |
| `cargo +1.96.1 test --locked --lib subagent` | 0 | 60 passed |
| `... integrations` | 0 | 22 passed |
| `... desktop_acme::` | 0 | 342 passed (includes the synced P1 sidebar files) |
| `... desktop_protocol` | 0 | 25 passed |
| `... desktop_backend` | 0 | 13 passed |
| `... server::desktop` | 0 | 42 passed |
| `... events` | 0 | 15 passed |

`cargo fmt --all --check` and a build of the real worktree cannot pass until `orchestrator.rs` parses. Native GUI, a real socket and real hook firing remain NOT_RUN.

---

Status 2026-11-09: floating views are implemented in `target/r14-p3` and pass scoped checks. Native GUI and real hook firing are NOT_RUN. The central controller GUI is NOT STARTED because `controller-contract.md` does not exist yet.

## Approach

Path: provider hook or explicit CLI -> existing `Request` socket -> `State.subagents` -> grid message under the optional `subagents` capability -> `GuiState.subagents` -> AcmeUI card over the parent pane.

- Identity: `(parent pane, source, child)`. The pane comes from `--pane` or `CREWDESK_PANE_ID`; it is never guessed.
- Closing: only `complete` or removal of the parent pane removes a child. Silence, idle, PTY text and disconnect do not.
- Idempotence: a repeated start or output id changes nothing. Completed keys are remembered (512), so late events cannot reopen a view.
- Bounds: 16 children per pane, 64 total, 8 KiB content per child, 4 KiB per event, 64 remembered output ids per child.
- Text handling: ANSI, control and bidi characters are stripped. Child text is painted only and is not journalled. Nothing writes it to a PTY.
- Delivery: each client worker compares the store revision and sends a full snapshot, so a full wake queue can delay an update but cannot lose it. If a snapshot would not fit the frame, content is dropped and every child stays visible.
- GUI: cards sit below the parent pane header and swallow clicks and wheel. They register no focus action. Connection loss shows "connection lost" and keeps the card. A new daemon epoch turns a card into "outcome unknown", and only those cards have a × dismiss.

## Event contract

```text
crewdesk-hub integration subagent start    --source ID --child ID [--pane pN] [--agent KIND] [--label TEXT]
crewdesk-hub integration subagent output   --source ID --child ID --event-id ID --text TEXT
crewdesk-hub integration subagent state    --source ID --child ID --state running|unknown|error [--message TEXT]
crewdesk-hub integration subagent complete --source ID --child ID --outcome completed|failed|cancelled|ended
crewdesk-hub integration subagent list     [--pane pN]
crewdesk-hub integration subagent-hook claude|codex    (hook JSON on stdin)
```

`subagent-hook` always exits 0 and writes nothing to stdout, because exit 2 would block the agent's tool call.

## Support matrix

"Schema" means read from the installed binary. No hook was fired for real, because that needs a paid agent run.

| CLI | Automatic lifecycle | Progress content | Explicit events | Evidence |
|---|---|---|---|---|
| Claude Code | Adapter ready, needs the owner to configure hooks. `SubagentStart`/`SubagentStop` schema confirmed. | `PreToolUse` mapped when `agent_id` is present. Whether this version sends `agent_id` on tool hooks is UNVERIFIED. | Yes | Binary strings, fixtures |
| Codex 0.167.0 | Adapter ready, needs hook configuration and hook trust. Embedded schemas confirmed. | `PreToolUse`: `agent_id` is optional in the schema. | Yes | Embedded JSON schema, fixtures |
| agy 1.5.3 | **Unavailable**: no subagent lifecycle hook event. | Unavailable | Yes | Hook event table in the binary |
| Sigma and other CLIs | Not inspected | Not inspected | Yes | None |

No hook is installed: that is a global settings change, so automatic events stay off until the owner configures them. Claude settings shape, with an absolute path to the new binary:

```json
{"hooks":{
  "SubagentStart":[{"hooks":[{"type":"command","command":"<abs>/crewdesk-hub integration subagent-hook claude","timeout":5}]}],
  "SubagentStop":[{"hooks":[{"type":"command","command":"<abs>/crewdesk-hub integration subagent-hook claude","timeout":5}]}],
  "PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"<abs>/crewdesk-hub integration subagent-hook claude","timeout":5}]}]
}}
```

The exact Codex hook configuration syntax was not verified.

## Files

New: `src/subagent.rs`, `src/subagent_tests.rs`, `src/integrations/subagent.rs`, `src/integrations/subagent_tests.rs`, `src/desktop_acme/subagent_float.rs`, `src/desktop_acme/subagent_float_tests.rs`.

Modified: `src/lib.rs`, `src/api/mod.rs`, `src/server.rs`, `src/server/desktop.rs`, `src/desktop_protocol.rs`, `src/desktop_model.rs`, `src/desktop_backend.rs`, `src/integrations.rs`, `src/desktop_acme/mod.rs`, `src/desktop_acme/canvas.rs`, `src/desktop_acme/host.rs`.

Not touched: `sidebar.rs`, `sidebar_tests.rs`, `src/automation/**`, `Cargo.toml`, `Cargo.lock`, README, root `AGENTS.md`, global settings.

## Checks

Rust 1.96.1 with inherited `CREW*`/`TMUXLIKE*` cleared, `USERPROFILE` kept, `CARGO_TARGET_DIR=D:\CrewDesk\target\r14-p3\target`.

| Command | Exit | Result |
|---|---|---|
| `cargo +1.96.1 fmt --all --check` | 0 | clean |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | 0 | Finished |
| `cargo +1.96.1 test --locked --lib subagent` | 0 | 44 passed, 0 failed |
| `cargo +1.96.1 test --locked --lib integrations` | 0 | 19 passed |
| `cargo +1.96.1 test --locked --lib desktop_acme::` | 0 | 328 passed (run before the final hook-exit edit, which is outside this module) |
| `cargo +1.96.1 test --locked --lib desktop_protocol` | 0 | 25 passed (same note) |
| `cargo +1.96.1 test --locked --lib desktop_backend` | 0 | 13 passed (same note) |
| `cargo +1.96.1 test --locked --lib server::desktop` | 0 | 40 passed (same note) |
| `cargo +1.96.1 test --locked --lib events` | 0 | 15 passed (same note) |
| `cargo +1.96.1 test --locked --lib api::` | 101 | 97 passed, **7 failed**, 3 ignored |

The 7 `api::` failures (6 in `api::pane::submit`, 1 in `api::pane::layout`) spawn real panes. The sampled failure is `missing packaged crewdesk-hub (or compatibility crewdesk-cli) in ...\target\debug\deps`, and all 7 panic at spawn or setup lines. They need the private runner's `CREWDESK_TEST_PACKAGE_BIN`. I did not run them on the unmodified base, so "environmental" is an inference from the message.

Key test names:
- Isolation: `concurrent_children_stay_distinct_and_complete_closes_only_its_own_view`.
- Idempotence: `duplicate_events_are_idempotent_and_do_not_bump_revision`, `events_after_complete_never_reopen_the_view`.
- Visibility: `unknown_and_error_stay_visible_until_an_explicit_complete`, `connection_loss_keeps_every_card`, `a_new_daemon_epoch_orphans_cards_instead_of_closing_them`.
- Bounds: `content_is_bounded_and_keeps_the_newest_text_on_a_char_boundary`, `subagent_update_always_fits_and_keeps_every_child_visible`.
- Focus and input: `a_subagent_card_keeps_focus_and_pointer_input_away_from_the_terminal`.
- Text as data: `hostile_child_text_paints_without_producing_any_action`, `lifecycle_is_reported_and_child_text_never_reaches_the_journal`.

## Not done / limitations

- **NOT_RUN:** native GUI acceptance, CLI to a private daemon through a real socket, real Claude/Codex hook firing, full suite (lead's). The snapshot path is tested at `subagents_update` plus a wire round trip, not through a live `attach` connection.
- **Controller GUI not started.** See Blockers. No controller code exists in this diff, so direct terminal use and manual dispatch are unchanged by it.
- A sibling Stop hook that blocks `SubagentStop` makes the child continue after its card has closed. Later events for it are ignored.
- `ended` means the provider reported a stop, not success. A `failed` child also closes its card; the outcome stays in the event journal.
- A child whose parent is on another tab shows no indicator until that tab is visible.
- Output ids older than the 64-entry window could be applied twice.
- State is daemon memory only. Cards survive a daemon restart only in a GUI that stayed open.
- A pane over its child limit gets `limit_exceeded` for new children, which the hook logs to stderr.
- Global `iterative-dev` rules asking for `knowledge_graph.md` and per-file change history were not applied, because the brief limits edits to owned files.

## Blockers

1. `docs/team/r14-usability-subagents/controller-contract.md` is absent, and P1 owns it (checked at 23:37 and again at 2026-11-10 00:27, after being told it was published). The second check covered the main tree, `target/r14-p1`, `target/r14-p3`, all branches and stashes. `target/r14-p1` has no change under `src/automation/`, `scripts/` or `docs/`. The controller GUI must reuse that typed API, so I did not guess one.
2. Fallback design for when it exists: the controller is an optional panel with no dependency from terminal, manual dispatch or agent paths. Unconfigured, unavailable, timeout, malformed reply and mid-run failure show the reason and the fallback mode. Drafts and task state are kept. An unknown dispatch outcome requires a status check before retry. Recovery is an explicit operator action that does not replay completed tasks. No provider is substituted silently, and local routing is labelled local.

## Shared report block

```text
Agent Role: Implementer (P3, assigned by the owner this round)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: R14 floating subagent views; controller GUI integration queued after them
Files Modified: see Files section
Tests Executed: fmt --check; clippy -D warnings; scoped --lib filters subagent, integrations, desktop_acme::, desktop_protocol, desktop_backend, server::desktop, events, api::
Verification Results: fmt 0; clippy 0; subagent 44 passed; integrations 19 passed; api:: 97 passed, 7 failed on missing packaged binary (not compared against base); native GUI, private-daemon socket path and real hooks NOT_RUN; full suite NOT_RUN
Unresolved Issues: controller GUI blocked on missing controller-contract.md; hooks need owner configuration; Claude PreToolUse agent_id unverified; agy has no lifecycle source
Handoff Notes: No Git mutations made. Run the 7 api:: tests in the private runner. Native acceptance per verification-plan.md. Tell me when controller-contract.md is published.
```
