# Independent review of Claude five-hour quota compaction

Reviewed the working Rust changes against `494ee3a`, including the two new Claude compact modules. The reviewer did not author the changes. Merge readiness assumes passing required CI and resolved merge conflicts. The workflow dispatch requires explicit authorization for hosted runner usage.

## Findings on the initial candidate

| Priority | Finding and acceptance check | Evidence |
| --- | --- | --- |
| P1 | A 95% sample can be erased before the composer becomes safe. Start with a draft, deliver 95%, then deliver a delayed 94.9% sample for the same session and reset. Clearing the draft should allow exactly one attempt for the latched threshold. | Verified by tracing `src/claude_compact.rs:87-91,238-256` and `src/api/pane/submit.rs:297-307`. The lower sample replaces the trigger and stops the worker. The detached status subprocesses can report out of order. |
| P1 | Human input already ahead of either automation write can change the draft after the displayed snapshot used for the guard. Queue a human key while the parser still shows an empty composer, or queue a key between the command repaint and the auto-Enter. A delayed writer and a stale parser should both prevent an unsafe write. | Inferred from `src/api/pane/submit.rs:309-337,367-387`, `src/server/pane_io.rs:6-19,40-57`, and the per-pane FIFO in `src/server/input_writer.rs:95-107,151-175`. The hub lock orders enqueue operations. It provides no confirmation that previous input has reached Claude and been rendered. |
| P1 | A multiline draft with an empty first line can pass both single-row guards. Enter a second line, then move the cursor to the first line's input column. The automation should wait while any composer continuation contains draft text. | Inferred from `src/api/pane/submit.rs:312-318,367-377`. Both checks read only the row containing the cursor. The regression fixture should model the actual Claude composer boundaries. |
| P2 | Repeated 95% reports replace the known delivery outcome with `already_attempted`. Deliver Enter, return the composer to blank, then report the same qualifying sample again. Status should retain the previous delivery outcome. | Verified by tracing worker startup in `src/claude_compact.rs:238-256` and the durable claim rejection in `src/api/pane/submit.rs:323-327`. Claude updates its status line when `/compact` finishes. [Claude status-line update contract](https://code.claude.com/docs/en/statusline#when-the-status-line-updates) |
| P2 | An installed Git Bash outside `PATH` can be missed when the original HUD uses Bash syntax. With Git Bash installed in a normal Windows location, omit Git from `PATH` and leave the override unset. The relay should run the same HUD command with the shell Claude uses. | Inferred from `src/integrations/claude_compact.rs:20-35,214-228` and the documented Windows shell choice. [Claude status-line Windows configuration](https://code.claude.com/docs/en/statusline#windows-configuration) |

On Windows, Claude reads the local project settings from the launch directory. Repository-root local settings precedence is a non-Windows case. The manual PostCompact hook can establish that a manual compact completed in the same session. PTY delivery and hook observation remain separate evidence. [Claude settings file location](https://code.claude.com/docs/en/settings#where-claude-code-keeps-the-local-file-in-a-git-repository), [Claude PostCompact contract](https://code.claude.com/docs/en/hooks#postcompact)

## Disposition on the revised candidate

| Finding | Disposition |
| --- | --- |
| Threshold report overwritten | Resolved by source inspection. Eligibility latches for the same session and reset. The revised fixture applies 95% and then 94.9% while blocked and expects a single paste and Enter when the draft clears. |
| Queued human input | Resolved by source inspection. Pre-paste requires an idle writer and a quiet period measured from write completion. Pre-Enter requires the input sequence to advance by exactly the automation paste. The revised fixture verifies that intervening human input suppresses Enter. |
| Multiline draft | Resolved by source inspection for the supported Claude renderer. Both checks now require adjacent horizontal dividers around the one input row. The revised fixture places the cursor on an empty first line above a draft continuation and expects zero writes. |
| Delivery status overwritten | Resolved by source inspection. Later samples for the same attempted session and reset preserve the current outcome. A durable marker without an in-memory outcome can still report `already_attempted`. |
| Git Bash outside `PATH` | Resolved for standard Windows installations by source inspection. The resolver considers the explicit override, PATH and common installation roots. |
| Claude switches sessions inside a running process | Resolved by source inspection. The relay now reports a valid session ID even when quota is absent, and a changed session disables automation for that registration. An Enter queued after a sample also makes the sample stale. The report carries its observation time so a delayed IPC submission cannot refresh a pre-Enter observation. |

The remaining runtime gate is the supervisor's isolated Windows run. The layout guard depends on the recognizable Claude composer with adjacent dividers. Delivery status reflects the writer receipt. The PostCompact event remains separate and cannot establish which action caused the compaction. No real Claude model was used.

## Follow-up review of the Windows hook fast path

The Windows shell probe measured 22.8–23.5 seconds for a minimal no-profile PowerShell invocation, as observed by the supervisor. I inspected the probe and the saved baseline and candidate logs. The same existing controller test timed out after waiting 10 seconds for PowerShell on both builds. The isolated default `cargo +1.96.1 test` independently completed with exit 101, 1,430 passed, 24 failed and five ignored. The failures are in the existing automation and plugin suites. The shared controller timeout was reproduced on the baseline. The other failures were not individually compared against the baseline in this review. [Independent isolated test log](../../../target/refactor-kit-20261112/runs/review-claude-compact-d215afc1/command.log)

The new Windows command emits an unquoted, forward-slash local drive path when Git Bash is available and the path uses a restricted set of characters. Ordinary and canonicalized drive paths use this branch. UNC paths, dot components, trailing dots, spaces, apostrophes and shell metacharacters retain the encoded fallback, as does a PowerShell-only installation. The fallback still escapes apostrophes inside the PowerShell script. Claude documents Git Bash as the Windows status-line shell when available, and `shell: "bash"` explicitly selects Bash for a command hook. The status-line shell remains Claude's choice. The test covers command generation and runs the direct byte round trip when Git Bash and a compatible scratch path are available. Real installed-binary execution belongs to the supervisor's final isolated fixture. [Claude status-line Windows configuration](https://code.claude.com/docs/en/statusline#windows-configuration), [Claude command-hook fields](https://code.claude.com/docs/en/hooks#command-hook-fields)

## Odin calls

| Call | Result |
| --- | --- |
| `project_analysis(crewdesk)` | Read-only project root resolved to `D:\CrewDesk` and a Rust backend was configured. Structural discovery did not probe the backend. |
| `find_symbol(ready, src/claude_compact.rs)` | Rust LSP returned the exact `ready` symbol. |
| `find_referencing_symbols(ready, src/claude_compact.rs)` | Found two references inside `submit_claude_compact`, before paste and before Enter. |
| `call_hierarchy(incoming, ready)` | Confirmed the same two call ranges in `submit_claude_compact`. |
| `get_diagnostics_for_file(src/claude_compact.rs)` | Zero errors, zero warnings, one inactive `cfg` hint. |
| `get_diagnostics_for_file(src/integrations/claude_compact.rs)` | Zero errors, zero warnings, two inactive non-Windows `cfg` hints. |
| `find_symbol(hook_command, src/integrations/claude_compact.rs)` | Returned the Windows and non-Windows definitions through Rust LSP. |

```text
Agent Role: Reviewer
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: Independently review the Claude five-hour quota compact working diff
Files Modified: docs/team/claude-quota-compact/review.md
Tests Executed: cargo +1.96.1 check, cargo +1.96.1 clippy -- -D warnings, cargo +1.96.1 fmt --all --check, isolated cargo +1.96.1 test launched via run_checks.py
Verification Results: Check, Clippy, and format passed on the initial Windows candidate. The isolated default test completed with 1,430 passes, 24 failures and five ignored. The baseline comparison reproduced one PowerShell timeout. Rechecked the corrected paths, regression fixtures and Windows hook fast path by source inspection. Git listed no unmerged entries.
Unresolved Issues: The final package's direct hook execution and isolated ConPTY results are supervisor-owned gates. Hosted Windows/Linux and a live Claude runtime are NOT_RUN by this reviewer.
Handoff Notes: Findings and dispositions were sent to the supervisor. Approval covers the corrected source within the documented Windows scope and assumes the required verification gates pass.
```

APPROVE
