# Codex subagent rollout bridge

The running Codex CLI had child rollouts but no CrewDesk subagent events. Its installed
hook configuration did not contain the CrewDesk subagent adapter. This bridge attaches
to one explicitly selected parent rollout and existing pane without restarting Codex,
the GUI or the hub, or modifying global hooks.

## Use

Run from the same CrewDesk environment/socket as the selected pane:

```powershell
python -X utf8 -B scripts/adapters/codex_subagent_bridge.py --crew D:/CrewDesk/target/release/crewdesk-hub.exe --parent-session <absolute-root-rollout.jsonl> --pane p1 --pid <verified-codex-pid>
```

The pane must currently detect that exact Codex process. The operator explicitly selects
its root rollout; matching a directory alone does not establish the binding. The hub epoch
is pinned. `--once` publishes one snapshot; otherwise the bridge follows updates each
second and exits when that Codex process no longer owns the pane. Run only one watcher
per binding. A new Codex process/session needs a new explicit attachment.

Child discovery uses `session_meta.source.subagent.thread_spawn.parent_thread_id`,
including nested descendants, in the selected rollout's directory. Metadata supplies the
agent path, nickname and role. The adapter reads complete JSONL records incrementally,
retains bounded display text and ignores oversized records. It never forwards private
reasoning, tool results, raw commands, or executable custom-tool input. Tool names,
optional descriptions/paths, and assistant commentary are displayed as data only.

`task_complete`, `turn_aborted`, and assistant `final`/`final_answer` markers fold the card
through `stop-reported`. A new turn or tool activity shows it again. No permanent child
completion is inferred from inactivity. Already finished historical children do not flash
on attachment. This is a local rollout-format adapter verified against the installed CLI
0.167.1, not an official Codex hook guarantee.

## Acceptance

| Check | Result |
| --- | --- |
| `python -X utf8 -B scripts/test_codex_subagent_bridge.py` | PASS, 8 offline regressions |
| Isolated real CrewDesk hub | PASS: child start/output, stop folding, resume, non-Codex producer rejection |
| Live running Codex attachment | PASS: three active child cards displayed; completed discovery child absent |
| Native screenshot | PASS: agent labels, tool activity/commentary and vertical scrollbars visible |
| Process preservation | PASS: original Codex, GUI and hub processes unchanged |
| Independent Python review | No confirmed blocking findings; reviewer independently passed all 8 tests and Ruff |
| Global configuration | Unchanged |
| Rust rebuild / full Rust tests | NOT_RUN: no Rust or packaged-binary changes |

Private logs, integration fixture/readback, PID and native screenshot are retained under
ignored `target/codex-subagent-bridge/`. Independent review is recorded there as `review.md`.
Odin had no configured Python language server; semantic queries/diagnostics were unavailable,
so the independent review relied on source inspection and executed checks.
The live background watcher is intentionally left running to provide the requested view.

Limits: this attachment follows the selected rollout directory and up to 64 discovered
child threads. CrewDesk's own per-pane concurrent child limit still applies. It does not
automatically attach future root Codex sessions or install a startup service. If a source
file is truncated, a hub changes, or a CLI request fails, the watcher reports an error
instead of guessing lifecycle completion; inspect its stderr log before reattaching.

Agent Role: Implementer, owner-authorized
Instruction File: AGENTS.md; agents/implementer/AGENTS.md
Assigned Task: Show the currently running Codex's real subagents as floating cards
Files Modified: scripts/adapters/codex_subagent_bridge.py; scripts/test_codex_subagent_bridge.py; this delivery record
Tests Executed: Eight offline regressions; isolated hub integration; live readback and native screenshot
Verification Results: PASS within the recorded scope; independent review recorded separately
Unresolved Issues: Future root sessions require explicit reattachment; rollout format is version-sensitive
Handoff Notes: Watcher remains active; existing services preserved; no commit/push in this follow-up
