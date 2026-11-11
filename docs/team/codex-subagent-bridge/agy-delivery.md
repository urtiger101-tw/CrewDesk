# AgY native subagent floating views

Added `scripts/adapters/agy_subagent_bridge.py` for the existing p6 agy session.
It reads native conversation SQLite databases in read-only mode, follows recorded
parent/root IDs, and publishes child activity through the same CrewDesk integration
contract as the Codex bridge. The shared bridge now takes its provider from the
subclass; Codex remains the default.

## Run

Requires Python with `google.protobuf`. Use the same CrewDesk socket environment
as the target pane, and verify the root conversation belongs to its agy process:

```powershell
python -X utf8 -B scripts/adapters/agy_subagent_bridge.py --crew D:/CrewDesk/target/release/crewdesk-hub.exe --parent-session <absolute-root-conversation.db> --pane p6 --pid <verified-agy-pid>
```

The bridge verifies the provider/PID binding and pins the hub epoch. Only one
watcher should own a binding. A different process, root conversation, or restarted
hub requires a fresh explicit attachment. This is a local adapter for the installed
agy SQLite/protobuf schema, not an upstream stable protocol or startup service.
Unknown step formats fail visibly. The script does not modify agy settings or its
conversation databases.

Cards show role, tool names, selected path/description fields, `send_message`
progress text, and assistant response text. Raw commands, tool results and private
reasoning fields are excluded. An explicit final response/finish folds the card
with `stop-reported`; inactivity does not imply completion. A resumed child can
appear again. Completed historical children do not flash when attaching.

## Evidence, 2026-11-11

| Check | Result |
| --- | --- |
| Native p6 child | PASS: one `team_test_engineer`, inherited Gemini 3.8 Flash, read three requested documents, returned `AGY_FLOAT_LIVE_PASS` |
| Running GUI | PASS: real agy card, running state, tool activity and vertical scrollbar visible in `target/agy-subagent-bridge/live-agy-running.png` |
| Completion GUI | PASS: same child reported stopped and p6 card disappeared in `target/agy-subagent-bridge/live-agy-finished.png` |
| Native path/progress parsing | PASS: actual child database decoded `Path` and `Message`, with final active=false; this field enhancement was verified after the captured GUI run |
| AgY regression tests | PASS: 6; native field regression reproduced RED before the small fix, then GREEN |
| Codex regression tests | PASS: 8 after shared provider generalization |
| Scoped Ruff | PASS |
| Independent review | Report: `target/agy-subagent-bridge/review.md` |
| Rust build/full tests | NOT_RUN: no Rust source changed in this extension |
| Drag/scroll gestures in this agy run | NOT_RUN: existing shared floating UI behavior reused; scrollbar appearance observed |

The first native probe's parent attempted a report-file write outside the requested
read-only scope. That permission request was cancelled and no report file was
created. The second probe completed without that write. No GUI, hub, Codex or agy
process was restarted. The background agy watcher is intentionally left running;
only that watcher was restarted to load the native path/progress display fix.
The Codex watcher also remains running. No commit or push was made for this extension.

Human: p6 child activity is visible and folds after explicit completion.
Agent: typed integration events preserve ancestry and provider/PID selection.
Control: display text cannot dispatch terminal input; source reads are read-only.

Agent Role: Implementer, explicitly authorized by the owner
Instruction File: AGENTS.md; agents/implementer/AGENTS.md
Assigned Task: Add agy native subagent floating views and test the current p6
Files Modified: AgY adapter/tests, shared Codex provider parameter, this document
Tests Executed: Six AgY tests, eight Codex tests, Ruff, native p6 run, live GUI capture
Verification Results: Executed checks PASS; independent review recorded separately
Unresolved Issues: New root sessions need explicit attachment; schema is version-specific
Handoff Notes: Both watchers remain running; no commit/push or service restart
