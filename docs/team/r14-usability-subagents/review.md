# R14 independent review — P3 floating subagents

Reviewed 2026-11-10 against root HEAD `16466fa9f692b5737c460eec6a94109468d34fb8` plus the current P3 working diff and its six new Rust files. I did not author the implementation. Sidebar and controller work are excluded until the lead requests an extension to this same review. No production source, Git state, global settings or live daemon was changed.

## Findings

### R14-F1 — P1 / HIGH: a stop attempt permanently closes an agent that can still continue

Location: `src/integrations/subagent.rs:217-219`; `src/subagent.rs:239-251`.

`map_hook` maps every `SubagentStop` to `Complete { Ended }`. This event is still a decision point: another matching hook can return a blocking decision and continue the child. The store immediately removes the child and remembers its key, so the continued child's tool events and repeated start become `Duplicate` and cannot reopen the card. This violates the brief's requirement to close only on confirmed completion. Renaming the outcome to `ended` does not change the early closure.

VERIFIED with the original adapter and store modules imported by the isolated harness below: start -> stop attempt -> continued `PreToolUse` prints `stop mapping: Complete { outcome: Ended }` and `continued tool applied=Duplicate, visible children=0`. The harness supplies the continuation as a fixture; a real paid provider/sibling-hook run is NOT_RUN. Provider semantics are independently confirmed by the official [Claude Stop decision control](https://code.claude.com/docs/en/hooks#stop-decision-control) and [Codex SubagentStop reference](https://learn.chatgpt.com/docs/hooks#subagentstop). Both permit a hook to continue the subagent.

Fix condition: distinguish a stop attempt from an observed terminal result. Keep an uncertain child visible until an authoritative completion is available, and preserve/recover progress when the same child actually continues. Do not use a silence timeout as completion. Regress the attempted stop plus sibling continuation case. The implementer's known limitation at `p3-report.md:92` is confirmed and remains blocking.

### R14-F2 — P1 / HIGH: overflow children have no content view or way to select one

Location: `src/desktop_acme/subagent_float.rs:143-151`, `:277-299`.

The renderer takes only the first cards that fit. It paints the remaining number as `+N`; the number and small-pane summary register only `Swallow`. There is no list, selection, scrolling or expansion action for those children. Five live children in a 500x280 parent therefore leave three children's identities and progress inaccessible while the first two remain running. This is an ordinary split-pane size and is within the supported 16 children per pane, not an out-of-bounds input. It fails the required multiple-child progress/content workflow.

VERIFIED by importing the original float module into a recording Canvas harness. It rendered `child-0`, `content-0`, `child-1`, `content-1` and `+3`, with exactly `[Swallow, Swallow]` hits. `content-2` was absent. This verifies painting/control choices, not native pixels. The existing `stack_reports_children_that_do_not_fit_and_compacts_tiny_panes` test also confirms the two-visible/three-hidden geometry but does not provide access to the hidden children.

Fix condition: make every active child's identity and progress reachable through a bounded selection, expansion or scrolling flow without stealing terminal input. Validate five siblings at this size and a tiny pane; completing any selected child must still close only that child.

### R14-F3 — P2 / MEDIUM: distinct source identities render as identical cards

Location: `src/desktop_acme/subagent_float.rs:231-239`.

The domain correctly includes `source` in its identity, but the card only shows label, agent and the final six child-ID characters. Two supported explicit producers `team-a` and `team-b` using `child=worker`, `agent=claude`, `label=Explore` produce identical `Explore · claude #worker` headers. No displayed field or interaction identifies their sources. This also affects different longer child IDs sharing the same suffix.

VERIFIED with the original float module: both headers were identical and neither source appeared in any emitted label. This is a namespace collision in allowed inputs, not a daemon identity mix-up. Fix condition: expose enough source/full-child identity in the card or a reachable detail view to disambiguate such children.

### R14-F4 — P2 / MEDIUM: a valid small-frame client disconnects when metadata alone exceeds its limit

Location: `src/server/desktop.rs:2663-2688`, `:2824-2828`; `src/desktop_protocol.rs:95`.

`GridLimits` accepts 2048-byte frames and negotiation preserves the client's receive limits. `subagents_update` detects an oversized snapshot but only clears content, then returns it without ensuring the metadata fits. With 64 allowed children, the content-free message remains oversized. `attach` treats the subsequent write error as a connection failure, so enabling subagents can disconnect an otherwise valid client.

VERIFIED serialization reproduction using the original store: 64 children with short identifiers and no content produce 8829 bytes in the actual `Grid` / `Subagents` JSON envelope at a valid 2048-byte limit. The write-error-to-disconnect consequence is source-verified, not a live socket reproduction. The built-in desktop uses a larger default, so this is not an observed failure of that default client. Fix condition: negotiate a sufficient capability limit, fragment/bound metadata, or explicitly reject the unsupported capability before accepting the connection; do not silently disconnect after welcome. Regress the minimum accepted limit with the maximum allowed child count.

## Acceptance and evidence boundaries

| Check | Status | Evidence / remaining gap |
|---|---|---|
| Human: preserve terminal input/focus | PASS, headless scope | Existing host regression passed; source paints inert text and does not forward approvals. Native input acceptance remains NOT_RUN. |
| Human: multiple child views/content reachable | FAIL | R14-F2; R14-F3 also makes allowed source collisions ambiguous. |
| Agent: explicit pane/source/child event contract, duplicate handling and bounds | PASS, tested scope | Focused suite passed, including multiple panes, sources, output bounds and duplicate events. |
| Agent: completion only on terminal evidence | FAIL | R14-F1. |
| Agent: automatic event production from a real CLI | NOT_RUN / delivery gap | No hook is installed by this diff; Claude/Codex adapters need operator configuration, trust where applicable, and actual firing evidence. agy automatic lifecycle is reported unavailable. Existing terminals therefore do not gain universal automatic views from this patch alone. |
| Control: no transcript execution, approval forwarding, live restart or global mutation | PASS, reviewed scope | Checked event -> store -> protocol -> float path. No unsafe execution action was introduced there. |

Progress content from the supplied provider adapter consists of `PreToolUse` tool names and selected input summaries (`description`, `file_path`, `path`, `pattern`). It is not streaming assistant/transcript text. The explicit `output` event supports supplied text. The support matrix must preserve this distinction; installed-binary schema claims in P3's report were not rerun as a real provider acceptance test here.

Full suite, private-daemon attach/socket acceptance, native GUI, real provider hooks, paid inference, other OSes and hosted CI are NOT_RUN by this reviewer. The lead owns isolated package/full-suite and native evidence. CI is manual and requires separate hosted-minutes authorization (`.github/workflows/ci.yml:4-11`); this review does not assert green hosted CI or merge permission. `git ls-files -u` returned no unresolved index entries. Approval would still assume all required final integration/CI gates and merge conflicts are resolved on the eventual candidate.

## Independent commands

Before reviewing source, used Rust 1.96.1 with inherited `CREW*` and `TMUXLIKE*` variables removed and `CARGO_TARGET_DIR=D:\CrewDesk\target\r14-review`. User profile was retained. Each gate stopped the command sequence if it failed.

| Command | Exit | Result |
|---|---:|---|
| `cargo +1.96.1 check --locked` | 0 | PASS |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | 0 | PASS |
| `cargo +1.96.1 fmt --all --check` | 0 | PASS |
| `cargo +1.96.1 test --locked --lib subagent` | 0 | 44 passed, 0 failed; sessions crate matched 0 tests, which is not separate test evidence |
| `git diff HEAD~1 -- '*.rs'` and focused current working diff | 0 | Read-only; current working diff and new files define this P3 review, not unrelated prior-commit changes |
| `cargo +1.96.1 run --offline --manifest-path target/r14-review-harness/Cargo.toml` | 0 | Four reproduction assertions passed; output records the defects above |
| `git diff --check` | 0 | PASS, tracked diff only |
| `git ls-files -u` | 0 | No unresolved index entries |

Harness: `target/r14-review-harness/src/main.rs`, ignored. It imports the three original production Rust modules by absolute path. API/server/socket boundaries are stubs, and Canvas records labels/hits; it does not replace the store/adapter/float algorithms and does not connect to a daemon. Therefore it is direct module evidence, not end-to-end/native acceptance. Scratch build artifacts and this report are the only reviewer writes.

## Odin call log

All calls used project `crewdesk`, except `get_schemas`, which discovers public tool contracts. Odin reported a configured Rust backend and read-only permissions; no missing-backend failure occurred. Diagnostics do not constitute build proof.

| Call | Result |
|---|---|
| `get_schemas(tool=project_analysis)` | Schema returned |
| `get_schemas(tool=find_symbol)` | Schema returned |
| `get_schemas(tool=find_referencing_symbols)` | Schema returned |
| `get_schemas(tool=call_hierarchy)` | Schema returned |
| `get_schemas(tool=get_diagnostics_for_file)` | Schema returned |
| `project_analysis(max_evidence=5,sample_files=0)` | Live structure, Rust configured, writes/shell/inspections disabled; analysis itself did not start backends |
| `find_symbol(query=Subagent,relative_path=src/subagent.rs)` | LSP returned zero matches, no backend errors |
| `find_symbol(query=Store,relative_path=src/subagent.rs)` | LSP returned zero matches, no backend errors; not used as evidence of absence |
| `get_diagnostics_for_file(src/integrations/subagent.rs)` | Current, clean, no findings; `clean_build_proven=false` |
| `find_referencing_symbols(src/integrations/subagent.rs,map_hook)` | Seven references: production `deliver` plus six test functions |
| `call_hierarchy(src/integrations/subagent.rs,line=184,character=14,incoming)` | `map_hook` incoming calls from `deliver` and the six tests; current LSP document |
| `find_symbol(query=map_hook,relative_path=src/integrations/subagent.rs)` | Found real LSP `map_hook`, source lines 183-229 |
| `get_diagnostics_for_file(src/subagent.rs)` | Current, clean, no findings; `clean_build_proven=false` |
| `get_diagnostics_for_file(src/desktop_acme/subagent_float.rs)` | Current, clean, no findings; `clean_build_proven=false` |

## Previous findings disposition

| Previous item | Disposition |
|---|---|
| Previous independent R14 review | N/A — no prior `review.md` existed. This is the first scoped independent round. |
| P3 known sibling blocking Stop limitation (`p3-report.md:92`) | Confirmed as R14-F1; unresolved. |

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: R14 P3 floating subagent event/domain/protocol/GUI/hooks review; controller/sidebar excluded
Files Modified: docs/team/r14-usability-subagents/review.md; ignored target/r14-review-harness scratch files and target/r14-review build artifacts only
Tests Executed: cargo +1.96.1 check --locked; clippy --locked --workspace --all-targets -- -D warnings; fmt --all --check; test --locked --lib subagent; isolated original-module reproduction harness; git diff --check
Verification Results: check/clippy/fmt PASS; 44 focused tests PASS; harness verified F1-F4; no unresolved Git index entries; native/provider/socket/full-suite/hosted CI NOT_RUN
Unresolved Issues: R14-F1 and R14-F2 block acceptance; R14-F3 and R14-F4 are concrete medium findings; automatic provider setup/firing lacks end-to-end evidence
Handoff Notes: Findings sent directly to lead. No reviewer chain, production edits, Git mutations, live daemon access, restart, credentials or global settings changes. Extend this same review only to materially changed fixes and new controller/sidebar work when requested.
```

## P1 extension — provisional sidebar/controller candidate, 2026-11-10 00:55 +08:00

The lead requested a bounded extension to materially new sidebar/controller code. Floating-view fixes were explicitly excluded from this extension. Read `p1-controller-brief.md`, `controller-contract.md`, `p1-fixes.md` and the relevant P1 report/test-boundary portions. No semantic verdict has been reached for this extension: the required first compiler gate failed, so review stopped immediately rather than treating a provisional snapshot as an accepted candidate.

`cargo +1.96.1 check --locked` exited **101**:

```text
error: mismatched closing delimiter: `)`
   --> src\automation\orchestrator.rs:343:48
343 |     std::thread::scope(|threads| -> Result<()> {
    |                       -                        ^ unclosed delimiter
...
554 |     })
    |      ^ mismatched closing delimiter
```

Used the same isolated `target/r14-review` build directory with `CREW*`/`TMUXLIKE*` cleared. Clippy, fmt and focused sidebar/controller tests for this extension are **NOT_RUN**, because the command sequence stops on the failed check. The lead's earlier sidebar results are not substituted for reviewer evidence. No cancellation defect is repeated here; `p1-fixes.md` already assigns that correction to P1. No new Odin semantic calls were made after the compile failure. Wait for a frozen compilable sync before reviewing functional task-assignment/fallback behavior.

SHA-256 snapshot, identical before and immediately after the failed check:

| File | SHA-256 |
|---|---|
| `src/desktop_acme/sidebar.rs` | `19527B8BCD36F45B121D51A04916BC8C7E93C7F528ABB8A78A9896BAEA4AFBF9` |
| `src/desktop_acme/sidebar_tests.rs` | `553F16BDACF0779D4887A7A880E3384DD60D3095F6F8ECEFB97A7F660C762552` |
| `src/automation/mod.rs` | `A50E90BFD89748524928352ECD150EC1D65AF96E92385BBC581CDDB6B6D736A5` |
| `src/automation/decision/mod.rs` | `A4964E6F7E03D37050BEDFDB53ABB30A23CC8E02057CD24191082DE9619208EA` |
| `src/automation/decision/types.rs` | `7064CF6C77628AB7DF5C41B6DD7D8B921313E6C5613FEF5BCA0C049D7E224DE8` |
| `src/automation/orchestrator.rs` | `3ED7C8E56B555963946221F53A0C7B3C8574B50E652F6DF18D6CC1D92F0864F7` |
| `src/automation/orchestrator/planner.rs` | `C94D5ABD3992D004D055CFA208B62F9C0AEAE8CA304E76B6301A233BADF6293A` |
| `src/automation/orchestrator/tests.rs` | `3EFAA3DCC1C16BCF1A578A7F9CFB6995A27D53889934DD027614E34096FA3FB5` |
| `tests/automation_controller_tests.rs` | `0F8244A7EDDCE1653F54BAE688A79ABEF5EA821D3C38F07EF73E767C3716F47F` |

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: Extend R14 review only to new P1 sidebar/controller candidate; exclude floating fixes
Files Modified: docs/team/r14-usability-subagents/review.md only in this extension
Tests Executed: cargo +1.96.1 check --locked
Verification Results: FAIL exit 101, mismatched delimiter in src/automation/orchestrator.rs:343/554; later gates/tests NOT_RUN
Unresolved Issues: Provisional controller source does not compile; functional review pending a frozen corrected candidate
Handoff Notes: Sent exact compiler evidence and version hash to lead; no source edits, Git mutations, live daemon access or new reviewers
```

## P1 frozen extension — 2026-11-10 01:34 +08:00

The corrected frozen P1 candidate supersedes the provisional syntax blocker above. This extension reviewed only the new sidebar/controller code; it did not re-review unchanged floating code. Sidebar has no new blocking finding in its reviewed source/headless scope. Controller has the following actionable findings.

### R14-F5 — P1 / HIGH: proposing a plan deletes an existing adjacent file

Location on reviewed P1 hash: `src/automation/orchestrator.rs:813-816`.

The typed `propose_plan` wrapper writes its serialized request to `out_plan.with_extension("request.tmp.json")` with ordinary `std::fs::write`, then removes that path. An existing operator file at that path is overwritten and deleted. This happens before the planner's exclusive-create / file-boundary checks, and does not require a race or a concurrent caller.

VERIFIED against the compiled root library through its public API: place `existing operator data` in `clobber.request.tmp.json`, call local `propose_plan(..., clobber.json)`, and the original file no longer exists (`F5 existing adjacent request file survived=false`). The test used only ignored `target/` data. Minimal fix: avoid writing the intermediate request, or create/own a unique request file exclusively and remove only that newly owned file. Preserve an existing adjacent file on both success and failure.

### R14-F6 — P2 / MEDIUM: nested relative output paths resolve the state directory twice

Location: `src/automation/orchestrator.rs:795-796`, `:813-815`; existing planner anchoring at `orchestrator/planner.rs:188-194`, `:300-309`.

With `out_plan = nested/plan.json`, the wrapper derives relative `nested/plan.state.json` and places the request under `nested/`. The planner then resolves the declared state relative to the request directory, yielding `nested/nested/plan.state.json`. A valid existing output directory is rejected; if that extra directory happens to exist, the state is stored in an unintended location.

VERIFIED through public `propose_plan` using an existing relative `target/.../nested` directory and absolute request cwd: `template.state_file parent must exist`. Minimal fix: resolve the output once, then derive consistent absolute plan/state paths or a filename relative to the correct base. Regress both filename-only and nested relative outputs.

### R14-F8 — P2 / MEDIUM: the message ledger can name a different receiving agent from actual dispatch

Location: `src/automation/orchestrator.rs:518-533`, compared with dispatch at `:385-390` and actual dependency envelope at `:447-455`.

On upstream completion, `TaskMessage.target_agent` is guessed as the first capable agent, without the scheduler's availability condition. A concrete valid plan has two agents `a` and `b` with capability `work`, an independent long task occupying `a`, and a fast seed task whose dependent needs `work`. The seed's completion records target `a`; the scheduler dispatches the dependent to available `b`, and the actual stdin envelope correctly names `b`. The inspectable ledger therefore falsely claims who received the report. Two downstream tasks with the same capability also get indistinguishable guessed targets.

INFERRED from the exact conflicting selection paths; the public harness was stopped by an unrelated fixture failure before this last scenario executed. Minimal fix: record delivery when the downstream task's actual agent is selected (and keep the declared dependency relationship), rather than predicting its target at producer completion. Regress a busy first-capable agent plus an available alternate. No unapproved cross-task delivery was observed.

### Checks and fixture boundaries

`cargo +1.96.1 check --locked`, workspace/all-target Clippy with `-D warnings`, and `fmt --all --check` passed. Sidebar: **22/22 passed**. Orchestrator filter initially had **16 passed, 23 failed** under sandbox identity: inherited `USERPROFILE=C:\Users\eda`, Windows OS profile `C:\Users\CodexSandboxOffline`. That failure is preserved as environment evidence, not a controller failure.

After the lead identified the supported real-user execution route, reran only those 23 failed exact test names from `target/r14-review/debug/deps/crew-345fdc5caf676350.exe` under `require_escalated`, without changing USERPROFILE/ACL: **23/23 passed**. Together the two runs cover all 39 orchestrator tests. Then `cargo +1.96.1 test --locked --test automation_controller_tests`: **5/5 passed**. All runs cleared inherited `CREW*`/`TMUXLIKE*`; cfg(test) runtime fixtures used `CREWDESK_TEST_PACKAGE_BIN=D:\CrewDesk\target\debug`. Successful check/Clippy/fmt/sidebar were not repeated for the environment correction.

The cancellation-drain regression now passes with real local worker processes and source shows it keeps draining `active` after cancellation; this resolves the known `p1-fixes.md` drain defect. It leaves undispatched tasks Pending and skips succeeded tasks on resume. A separate cancellation-during-routing experiment did not reach its worker; it is **inconclusive and not a finding**. No further reproduction loop was started.

The public-API harness `target/r14-controller-review/repro.rs` links the compiled production `crew` library, rather than stubbing its controller implementation. F5/F6 assertions passed. It also observed three distinct real fallback reasons: missing adapter (`program not found`), actual process timeout (`timed out after 200 ms`), and malformed output (`decision adapter returned malformed JSON`). Controller fallback mechanisms are thereby verified independently of tests that merely assert `fallback_reason.is_some()`. The harness ran with private `CREWDESK_HOME`/socket under ignored target data, no live daemon and no paid calls. It exited 1 at its later unrelated cancellation fixture assertion; the final ledger scenario was NOT_RUN. Initial standalone linking lacked native library search paths; compilation passed after supplying the already-built Windows/ring/sqlite library paths. No package/tool installation occurred.

The integration fallback tests themselves only assert `Some(reason)` and their test executable resides in `debug/deps`, while non-cfg(test) `brand::cli_executable` requires packaged CLI siblings there. Their 5-pass result alone therefore does not distinguish the requested three causes; the public harness's three exact errors above supply the missing functional evidence. This is a test-evidence limitation, not an additional production blocker.

### P1 source version

SHA-256 at start and after focused tests; source was unchanged across those checks:

| File | SHA-256 |
|---|---|
| `src/desktop_acme/sidebar.rs` | `19527B8BCD36F45B121D51A04916BC8C7E93C7F528ABB8A78A9896BAEA4AFBF9` |
| `src/desktop_acme/sidebar_tests.rs` | `553F16BDACF0779D4887A7A880E3384DD60D3095F6F8ECEFB97A7F660C762552` |
| `src/automation/mod.rs` | `A50E90BFD89748524928352ECD150EC1D65AF96E92385BBC581CDDB6B6D736A5` |
| `src/automation/decision/mod.rs` | `A4964E6F7E03D37050BEDFDB53ABB30A23CC8E02057CD24191082DE9619208EA` |
| `src/automation/decision/types.rs` | `7064CF6C77628AB7DF5C41B6DD7D8B921313E6C5613FEF5BCA0C049D7E224DE8` |
| `src/automation/orchestrator.rs` | `1B410F25B897F7384DB6786861B1EEB42F52B1FF1FD573AB6694E31BEBD30836` |
| `src/automation/orchestrator/planner.rs` | `C94D5ABD3992D004D055CFA208B62F9C0AEAE8CA304E76B6301A233BADF6293A` |
| `src/automation/orchestrator/planner/tests.rs` | `BC9A11D2BA7373C7C230BF82721226BDF976097DE0CB633A4C2C8434654F28A3` |
| `src/automation/orchestrator/tests.rs` | `D3832935D318290819EB502E94DE032B3F333DF66F9D9F43B7946010A78487F1` |
| `tests/automation_controller_tests.rs` | `BC8FA95C4A8212205708F64786939B8F2A3A8813975A5A49756DF297C69D18DD` |

### Additional Odin calls

| Call, project `crewdesk` | Result |
|---|---|
| `find_symbol(propose_plan,src/automation/orchestrator.rs)` | Real LSP symbol found at source lines 767-818 |
| `call_hierarchy(orchestrator.rs,line=770,character=7,outgoing)` | No hierarchy at that parameter position; not used as absence evidence |
| `get_diagnostics_for_file(src/automation/orchestrator.rs)` | Current; zero errors/warnings, one inactive non-Windows-code hint |
| `find_referencing_symbols(orchestrator.rs,propose_plan)` | Re-export plus integration test references on that pre-P3-GUI snapshot |
| `call_hierarchy(orchestrator.rs,line=768,character=7,outgoing)` | BACKEND_ERROR: External path is not authorized; no call graph claimed |
| `get_diagnostics_for_file(src/desktop_acme/sidebar.rs)` | Current, clean; zero findings |

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: Frozen P1 sidebar/controller extension; no unchanged floating review
Files Modified: review.md; ignored controller reproduction harness and its target/ fixtures/build artifact
Tests Executed: check; clippy; fmt; sidebar22; orchestrator39 across environment-corrected runs; integration5; public-library harness
Verification Results: mandatory focused gates PASS after environment correction; F5/F6 verified, F8 source-inferred; cancellation drain and three real fallback mechanisms verified
Unresolved Issues: F5 data loss blocks acceptance; F6/F8 actionable medium issues; P3 new delta review next; native/full suite/hosted CI NOT_RUN
Handoff Notes: Findings sent immediately to lead with minimal fixes; no source/Git/global edits or live daemon use
```

## P3 final delta extension — 2026-11-10 01:42 +08:00

Reviewed only the new controller GUI/generic-launch path and targeted R14-F1–F4 fixes from P3's final 01:21 handoff. No new HIGH/CRITICAL defect found in this P3 delta. The remaining overall block is P1 R14-F5, pending the lead's controlled fix sync; P1 R14-F6/F8 remain the reported medium findings. This is a code/headless approval of the P3 delta, not a native/full-suite/provider acceptance claim.

### Disposition of the four original P3 findings

| Finding | Disposition and independent evidence |
|---|---|
| R14-F1 premature terminal closure | FIXED in reviewed code. `SubagentStop` maps to `StopReported`; it stays Unknown without a terminal tombstone, fresh output resumes Running, and duplicate output does not undo a stop. Foreground Claude completion requires a parent `PostToolUse` result for Agent/Task with `status=completed` and a child agentId. Tests `a_stop_attempt_is_never_a_completion`, `a_stop_attempt_keeps_the_card_and_later_activity_resumes_it`, `a_replayed_output_does_not_undo_a_stop_report`, `only_a_finished_claude_agent_tool_result_confirms_completion` passed. Actual provider firing remains NOT_RUN; Codex/background-child stops correctly remain unconfirmed. |
| R14-F2 overflow children inaccessible | FIXED in reviewed headless scope. Paging, retained-text scrolling, and tiny-pane expansion are wired to explicit float actions rather than the terminal. Five-child paging, completing a paged child, tiny expansion, content wheel movement and host input-isolation tests passed. |
| R14-F3 source identity absent | FIXED in reviewed scope. Identity row now includes pane/source/child, with both ends retained for long IDs. Distinct-source and shared-prefix/suffix regressions passed. |
| R14-F4 oversized small-frame snapshot disconnect | FIXED. Capability is withheld below 128 KiB; a second exact-size check skips an update that still cannot fit instead of writing/disconnecting. Minimum-frame negotiation and worst-case metadata regressions passed independently, in addition to the snapshot tests. |

### New controller GUI and Launch checks

Traced Compose -> proposal -> preview -> explicit Start -> durable execution/status -> Pause/Stop/Resume. The panel preserves draft/run state when closed; configuration/status reads do not invoke a model. Invalid/unavailable configurations preserve the terminal path and display their reasons. Unknown Running state offers status inspection rather than replay. Recovery/resume requires an explicit operator action. Model/effort changes preserve mode and adapter argv. Selected agents originate from operator-maintained `agents.json`; commands do not come from the model.

Generic Launch passes parsed argv directly to `Command`, closes stdin, streams bounded events from stdout/stderr, and reports completion from the owned process's observed exit. View refusal prevents launch. GUI cancellation only selects a matching owned FloatKey. Parent disappearance cancels a quiet owned child. Shell operators/variables remain literal arguments in parser fixtures. There is no transcript execution or approval forwarding.

Material limits remain explicit: controller Pause/Stop drain active workers rather than kill them; Stop withholds Resume only in that session. Launch is local-hub/noninteractive only and has no PTY. The automatic Claude/Codex hook route is operator-configured; Codex and background Claude have no verified terminal completion signal. Real CLI worker commands must satisfy the orchestrator's existing `{usage,summary}` JSON contract; a selected raw CLI is not automatically adapted by this GUI. No paid/provider run was performed. Native closing of the window, IPC attach behaviour and external hook schemas were not promoted to PASS from source or synthetic fixtures.

### Independent P3 checks

Used the real Windows host execution route (`require_escalated`), retained USERPROFILE, cleared inherited `CREW*`/`TMUXLIKE*`, used `CARGO_TARGET_DIR=target/r14-review`, private `CREWDESK_HOME`/socket, and cfg(test) package override `D:\CrewDesk\target\debug`. No live daemon access.

| Command / selection | Result |
|---|---|
| `cargo +1.96.1 check --locked` | PASS, exit 0 |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS, exit 0 |
| `cargo +1.96.1 fmt --all --check` | PASS, exit 0 |
| `cargo +1.96.1 test --locked --lib subagent` | PASS, 73 passed; includes launch/store/hook/float regressions |
| `cargo +1.96.1 test --locked --lib desktop_acme::controller::tests` | PASS, 22 passed |
| `cargo +1.96.1 test --locked --lib desktop_acme::launch::tests` | PASS, 6 passed |
| Existing libtest binary, exact names: minimum-frame capability, worst metadata, controller optional/closed draft, controller Tab input | PASS, 4 passed |
| `git diff --check` | PASS, exit 0, tracked diff only |

Filters overlap; counts are not an aggregate coverage claim. Sessions crate matched zero tests in the filters and provides no separate test evidence. No further broad gates were run. Lead/tester separately own isolated full-suite and native acceptance.

### P3 version hashes

SHA-256 for the reviewed 29-file P3 snapshot; core implementations were rechecked unchanged after the focused tests:

| Path | SHA-256 |
|---|---|
| `src/subagent.rs` | `07B75C429A12C4CE3258BDA5C28F4CBDBF4F439319D905259EE6E4FA40BD5FAC` |
| `src/subagent_tests.rs` | `D618374B3857DB1143746889193DB4C5114835B34D90B93CA8F5DF31CC11645A` |
| `src/subagent_launch.rs` | `437006F081525F4D999A8EA32463DB613C18D6A601FD2DC9850B42D42CB8B3FB` |
| `src/subagent_launch_tests.rs` | `2B237591B2DF14FAC84587981741AFE1EB40C3656180B63E3FD515B883EE5C33` |
| `src/integrations/subagent.rs` | `63B61A3D7EFD65D098067DEEF26749F370EBC0FFC32651A5135A32EF98180FBC` |
| `src/integrations/subagent_tests.rs` | `53915AA8F20C7339C1A54537D4AD1F82E9E971233D70952885737695DCA031B6` |
| `src/desktop_acme/subagent_float.rs` | `454D701BE21A1395506A60C1DA07600089B735B1DE95B74F29C300FBCA66C76B` |
| `src/desktop_acme/subagent_float_tests.rs` | `4980D1DEC2D2228E6584EC9D4714787EE228B49439F44A236A0A22CAEE3A41EC` |
| `src/desktop_acme/controller.rs` | `3F0F923A00B25D54AF6375FED131262234B5AC30495D2C40EEE92F3EBBB9DBD7` |
| `src/desktop_acme/controller/store.rs` | `9CE00D3E5C9FAE30D806D21425006152329B2BD1C61726A8D9F25651F6A3C05B` |
| `src/desktop_acme/controller/view.rs` | `B2B9674AF3BF1EBC0A0A644634162DD4497FF58043773227639D0506D9EFC9ED` |
| `src/desktop_acme/controller_tests.rs` | `B14C2B83C2C2447737F7EFBB15EDAE9ED2A7A4A59FAE4334006CA5F2C8AA6828` |
| `src/desktop_acme/launch.rs` | `99FF5752FE73F893D4A598E7D5A8813153FBEDCA6853F2A5DEB2E0E9A54CA71A` |
| `src/lib.rs` | `DA2C8E833D8015060AE6DC9DB87D432E758E30FEED3D7AF78C1EC638830A8672` |
| `src/api/mod.rs` | `968CF27E9960EF26E2AFBF4A7C1ECDD335C35DD84887BD719DE686615220FAFD` |
| `src/server.rs` | `F468734ED6066ECFE27E5BBD874EE1378618F4B65ACE83C4110AE8C40FDDCB9A` |
| `src/server/desktop.rs` | `48E87FD2BA731CFDEDF4C548AE8BFE8DEAE278D8E5D632269504FF78E8B99CC5` |
| `src/desktop_protocol.rs` | `FC7CB149F2D1DF011928ACBE123E30289F9EE7B1A5F1F2B0D1113C6AF1AC3CBE` |
| `src/desktop_model.rs` | `1D793769DE025ED5C86BDFFD4A7B0797A72E583E01E758263B5D8B3A7FEF3C75` |
| `src/desktop_backend.rs` | `8FF96CDE746CF6AA9B98E64EC5AAE4F86AF73A7F94C080DFEE367B6028EC17D8` |
| `src/integrations.rs` | `17CAAF67C57A1DAFA82DA1E74F94CC9B7EABB9C913C15788613FBB78835FB392` |
| `src/desktop_acme/mod.rs` | `4003B47FF3FB315142D0156B4644FBCF2F35D29C2814A950E1225FDD3ED56477` |
| `src/desktop_acme/canvas.rs` | `059D1632862CB752D5E097F4EDA97E0200F3E83924375B78180E0D659E57FB90` |
| `src/desktop_acme/chrome.rs` | `03FB512E83947A5A0F6C4235598836619266FC1B5E58985BF1CEC938B139545E` |
| `src/desktop_acme/dialogs.rs` | `2B3FA3002782C6461098A0A553DBFF4ED0F51A5DDA60D2B2A683329F8EF395D5` |
| `src/desktop_acme/host.rs` | `D5CD2DCCA602F85C78B6B74C27957E778C51FC07A4C6CD04029EC23270FEE6F0` |
| `src/desktop_acme/menu.rs` | `AA88BC62AC8A49844C1B9C04FB9ECA80C448591B2EA0891F58F7A25D038DA616` |
| `src/desktop_acme/menu_tests.rs` | `A0626E8C1AA25583601255900992EC47AB096933DAC2BC2210813C8965F341A0` |
| `src/desktop_acme/model.rs` | `9A76A1F63ED3072F962D350B1A51B0551CE1DC9F2E18528A096D8EAAD846692E` |

Additional Odin calls, project `crewdesk`: `find_symbol(Jobs,src/desktop_acme/controller.rs)` found the real LSP struct; `get_diagnostics_for_file(src/subagent_launch.rs)` was current with zero errors/warnings and two inactive-Unix-code hints; `get_diagnostics_for_file(src/desktop_acme/controller.rs)` was current and clean. No unavailable backend was concealed and no LSP result is called a build proof.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: P3 new controller GUI/generic Launch and targeted F1-F4 fixes only
Files Modified: docs/team/r14-usability-subagents/review.md only in this extension
Tests Executed: check; clippy; fmt; subagent73; GUI controller22; GUI launch6; four exact remaining regressions; diff --check
Verification Results: all specified local checks PASS; original P3 F1-F4 resolved in source/headless scope; no new high/critical P3 finding
Unresolved Issues: overall P1 F5 block and F6/F8 fixes await controlled sync; native/provider/full-suite/hosted CI remain independently owned and NOT_RUN by reviewer
Handoff Notes: P3 reviewed delta accepted with documented support limits; no production/Git/global edits, live daemon or review chain
```

BLOCK

## Final disposition - APPROVE

This section supersedes the earlier historical BLOCK verdicts. The final focused source review found F5, F6 and F8 FIXED with no remaining code-review blocker:

- F5: output is validated first; request files use unique names and exclusive creation; cleanup removes only the newly owned file, including on write failure.
- F6: one resolved absolute output path consistently determines the state, request and planner paths.
- F8: dependency messages record the actual selected downstream agent at dispatch rather than guessing the recipient at producer completion.

Final reviewed SHA-256: orchestrator.rs `648BD734D579CB9631A7C67363E1850E667A30B27E2639C8B009E22023B242EA`; orchestrator/tests.rs `A4D78DE6853A063F98FE7A304F3A13A111DF72C8AB7B17FBE1A3BCE00592E1B0`; automation_controller_tests.rs `75D588732ECD95736690DA8C70CC888ED34986F0B3B5FC28140A2A793342AA68`.

Independent final delta check, Clippy, fmt and exact contention regression passed. Lead evidence is separate: final affected orchestrator 40 passed, integration 6 passed, GUI controller 22 passed; final root fmt/Clippy PASS. The lead's isolated full suite had 1508 passed, 0 failed and 6 ignored before the final repair delta. Uncompleted duplicate regression checks are NOT_RUN for this final closure and are not claimed PASS.

Native acceptance remains BLOCKED by agent-desktop lease_directory_untrusted; no private GUI launch was observed. Real provider hooks/live inference and hosted CI are NOT_RUN by this reviewer. Code approval does not claim native acceptance or grant additional publishing/permission authority.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: Final F5/F6/F8 fix disposition and report closure
Files Modified: docs/team/r14-usability-subagents/review.md only
Tests Executed: Previously recorded independent focused checks; no new tests for administrative closure
Verification Results: F1-F4 resolved in prior P3 review; F5/F6/F8 resolved; lead affected tests 40+6+22 and fmt/clippy PASS; earlier full suite 1508 PASS before delta
Unresolved Issues: Native BLOCKED; real provider hooks/live inference/hosted CI NOT_RUN; unfinished duplicate checks NOT_RUN
Handoff Notes: APPROVE reviewed code; no source edits, Git mutations, live daemon access or additional review chain
```

APPROVE
