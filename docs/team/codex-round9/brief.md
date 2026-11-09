# Round 9 brief: Codex is the lead implementer and uses the Agent Team Workflow

The owner decided this on 2026-11-09: Codex implements the unfinished CrewDesk work, using the Agent Team Workflow (`$team-orchestrate`, `team_*` subagents). For this round, this overrides the roster in `D:\CrewDesk\AGENTS.md`, which lists Codex as the reviewer. Claude (the supervisor, pane p1) accepts the work, integrates it, runs the final checks, and commits.

## Communication rule (the owner's words: 廢話少說，專心修改)

- Do not write progress narration, plans in chat, or questions you can resolve yourself. Work, then report.
- Put pane output in Traditional Chinese, only at the end of each task: what changed, the test result, and blockers. Five lines at most.
- Detailed evidence goes into the report files, not the pane.
- Stop and ask only for an item marked **OWNER DECISION** below, or when a hard rule blocks you.

## Repo and environment

- Repo: `D:\CrewDesk`. Branch `main` is at `286d4fc`, with about 21 uncommitted modified files. These are the pane-select-copy work (rounds 1–8). Keep them, and build on them.
- Read these first:
  - `D:\CrewDesk\AGENTS.md`
  - `D:\CrewDesk\agents\implementer\AGENTS.md`
  - `D:\CrewDesk\docs\principles.md`
  - `C:/Users/eda/.codex/agent-integrations/agent-team-workflow/AGENTS.md`
- The running CrewDesk (GUI and daemon) uses `D:\CrewDesk\target\release\*.exe`. **Never build into `target\release` and never stop those processes**, because the owner's panes and yours live there.
  - For a release or GUI test build, use `--target-dir D:\CrewDesk-verify-target`.
  - Run a test GUI only with an isolated `CREWDESK_SOCKET` and `CREWDESK_HOME`. Stop it with `crewdesk-cli server stop` under the same environment, or by its own PID.
- Run the full test suite only through `D:\CrewDesk\docs\team\codex-round9\ci_env_test.ps1 -Out <file>`. It reproduces CI isolation. A plain `cargo test` fails about 35 tests on missing environment.
- Use the Odin MCP server for code navigation and diagnostics, if it is available. If it is not, say so in the report.

## Team rules (Agent Team Workflow)

- Keep the team lean: one implementer subagent per independent file set, and at most 4 subagents in parallel.
- Each file has one owner. List the owners in `docs/team/codex-round9/ownership.md` before any edits start.
- **Independent review:** every task is reviewed by a `team_independent_reviewer` subagent that did not write it. The review is read-only and must include a reproduction. Fix the findings, then review again until there is no CRITICAL or HIGH finding.
- Do not run `git add`, commit, stash, checkout, switch, reset, rebase, clean, restore, push, or merge. Claude does those.
- Add no new dependencies, and make no protocol or daemon wire changes, except where a task below explicitly allows one.
- Gates for every task:
  - `cargo +1.96.1 fmt --all --check`;
  - `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`;
  - the focused tests;
  - at the end, the full isolated suite through `ci_env_test.ps1`.

## Tasks, in this order

### T1. Close round 8 (pane geometry)
- agy changed `src/desktop_acme/geometry.rs` in round 8 to fix the BLOCK in `docs/team/pane-select-copy/review-codex-7.md` (overlapping grid and input regions).
- Re-run the round-7 counterexample and the no-overlap property against the current code. If the property still fails, fix it, and add the counterexample as a regression test.
- Report: `docs/team/codex-round9/t1-report.md`.

### T2. Image paste does not work (bug reported by the owner)
- The hypotheses, repro plan, and fix scope are in `docs/team/ui-refresh/plan.md`, under "Bug to fix next round".
- Implement the following:
  - `CF_HDROP`: paste the copied file paths, quoted.
  - `CF_DIBV5`.
  - A status-bar notice when no image or file could be read, instead of failing silently.
- **OWNER DECISION:** whether to forward a raw Ctrl+V (`0x16`) to known agent CLIs when the clipboard holds an image. Do not implement it. Put the trade-off in the report, in two lines.
- Verify with an isolated test GUI. Paste a browser image, a Snipping Tool capture, and an Explorer file copy into a PowerShell pane and a Claude Code pane. Record the PTY input with `crewdesk-cli pane read`.
- Report: `docs/team/codex-round9/t2-report.md`.

### T3. UI refresh phases 1–4
- Follow `docs/team/ui-refresh/plan.md`. Do one phase at a time, and review each phase before you start the next.
- Keep everything in the plan's Constraints and Acceptance sections. In particular, keep `p<N>` badges, snap mode, selection/copy, and IME working. Take before/after screenshots at 1280×800 and 1920×1080 from an isolated test GUI, and save them under `docs/team/codex-round9/shots/`.
- Report: `docs/team/codex-round9/t3-report.md`.

## Final report

Write `docs/team/codex-round9/final-report.md`. It contains:
- the team members and what each one owned;
- for each task: the files changed and the review rounds, with their verdicts;
- the gate results, with exit codes;
- what was NOT_RUN;
- the open OWNER DECISION items.

End with the report block from `D:\CrewDesk\AGENTS.md`. In the pane, print only that block.
