# Review brief: agy's index-cache change (F1/F2)

Role: **Reviewer**. Read `D:\CrewDesk\agents\reviewer\AGENTS.md`. This review is independent and read-only: you did not write this change.

## Scope

Uncommitted changes in `D:\CrewDesk`, in these files only:

- `crates/crewdesk-sessions/src/lib.rs`
- `crates/crewdesk-sessions/src/discovery.rs`
- `src/desktop_sessions.rs`

The author's report is `docs/team/agy-r10-index-cache/report.md`. It claims the idle walk takes 5588 → 137 ms and parses 183 → 0 files.

## What to check (reproduce; do not trust the report)

1. **Correctness of directory-mtime invalidation on Windows.** NTFS updates a directory's mtime when an entry in it is created, deleted or renamed. It does **not** update the mtime of ancestor directories, and it does not update it when an existing file is only modified.
   - Does a new file in a *nested* subdirectory get discovered, for example `~/.claude/projects/<proj>/<new>.jsonl`, or a new date folder under `~/.codex/sessions/YYYY/MM/DD/`? Check whether every visited directory's mtime is checked, or only the root's.
   - Is an in-place append to an existing session file still picked up? The (len, mtime) check on cached files must still run.
2. **Stale entries and memory.** Are deleted roots or files evicted? Is the cache bounded?
3. **Budget change.** The author changed the per-file parse budget inside the tick deadline. Check for a regression: can one tick now overrun its deadline on a large store?
4. **The `cfg(test)` seams.** Do any test-only counters leak into release builds? Is the `set_mtime` directory helper confined to tests?
5. **The ignored `real_store_baseline_measurement` test.** It must stay read-only. Confirm it never writes to real stores.
6. **Gates**, run under isolation:
   - fmt;
   - clippy `-D warnings`;
   - `desktop_sessions` and `crewdesk-sessions` tests, with `--target-dir D:\CrewDesk-review-target`.

Write a failing test for each defect you confirm; you may keep it in your report as a snippet. Do not edit any source file.

## Rules

- No git commands.
- Never build into `target\release`, and never stop the running CrewDesk.
- No desktop synthetic input (`agent-desktop press` / `mouse-click`) in this review.
- Do not narrate in the pane. In the pane, reply in three lines at most.

## Output

Write your report to `docs/team/agy-r10-index-cache/review-codex-1.md`. Each finding needs a severity (CRITICAL/HIGH/MEDIUM/LOW) and a reproduction. End with **APPROVE** or **BLOCK**, then the AGENTS.md report block.
