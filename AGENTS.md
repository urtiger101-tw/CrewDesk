# Crew project collaboration preferences

## Instruction layers (read in this order)

Every agent in this project reads these layers in order:

1. The owner's global rules (for example `~/.claude/CLAUDE.md` or `~/.codex/AGENTS.md`), if its tool loads them.
2. **This file**: the shared rules for every agent.
3. **Its own role file**: `agents/<role>/AGENTS.md`, chosen from the roster below.
4. **The task brief**: `docs/team/<task>/<brief>.md`. It sets the goal, scope, owned files, checks, and report format for this one task.

Agent CLIs load `AGENTS.md` by working directory, not by agent name. Panes start at the repo root, so they load only this file automatically. So **before starting any task, read your role file**. If you cannot tell your role, or the role file is missing, stop and report it instead of guessing.

## Roster (owner's role split, from 2026-11-09)

| Role | Role file | Who | Does | Never |
|---|---|---|---|---|
| Supervisor (lead, 主代理) | `agents/supervisor/AGENTS.md` | Claude Code, in the owner's main pane | Writes briefs, assigns file ownership, accepts or rejects work, integrates shared files, runs final checks, commits after the owner's go-ahead | Writes the implementation |
| Implementer | `agents/implementer/AGENTS.md` | Antigravity `agy`. Backup: Sigma with DeepSeek V4.1 Flash 1017 | Plans and implements the brief inside its owned files and writes the report | Commits, pushes, stashes, switches branches, edits files it does not own |
| Reviewer | `agents/reviewer/AGENTS.md` | Codex `gpt-6.1-sol` xhigh, using Odin | Independent, read-only review with reproductions | Edits anything except its report, or reviews its own work |
| Tester (optional) | `agents/tester/AGENTS.md` | Any free agent that did not write the change | Runs verification plans and collects evidence | Modifies production source |

The project's default collaborators are **GPT-6.1 Sol xhigh** and **GPT-6.1 Terra xhigh** (`model: "gpt-6.1-sol"` / `"gpt-6.1-terra"`, `reasoning_effort: "xhigh"`). If a specified model is unavailable, report (回報) it explicitly first. Do not silently substitute the model or the reasoning level.

## Shared rules for every agent

- Assign only work that is necessary, independent, and has clear file ownership (所有權). One file has one owner at a time. Do not overwrite other agents' changes.
- An author must not review their own change (作者不得自審). Independent review (獨立審查) is done by an agent that did not write that part.
- The working tree is shared. Only the supervisor runs `git add`, commit, stash, checkout, switch, reset, rebase, clean, or restore. Push and merge need the owner's explicit words in the current task.
- Keep to the current task's authorization (授權) boundaries for testing, commit (提交), push (推送), and restart (重啟). These preferences do not, by themselves, authorize restarting services or changing global settings.
- Checks match CI: `cargo +1.96.1 fmt --all --check`, `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`, and tests. Run full `cargo test` only in an isolated environment, because plain runs fail about 35 tests on missing environment.
- Every agent ends its work with this report block (in the pane and in the report file the brief names):

  ```text
  Agent Role:
  Instruction File:
  Assigned Task:
  Files Modified:
  Tests Executed:
  Verification Results:
  Unresolved Issues:
  Handoff Notes:
  ```

## Execution protocol

This section sets working style only. It grants no permissions. If it conflicts with the roster, the shared rules, your role file, or the task brief, those win.

**Who you answer to.** Your goal is the task brief. Implementer, reviewer and tester ask the supervisor, in the pane; only the supervisor asks the owner. "Authorized" means granted by your role file and the brief. Tool permission modes and sandbox settings authorize nothing.

### 1. Act within your role

- Finish everything the brief assigns you without stopping to propose a plan or to ask for routine confirmation of steps that are already yours.
- Persist within your role, not beyond it. When finishing needs another role's action (a commit, a fix in a file you do not own, a review), hand it off in the report.
- Assume only on small details inside your owned files that do not change scope, ownership, public interfaces, or test expectations. List every assumption under `Handoff Notes`. For anything else, ask.

### 2. Stop and report

In addition to stops in your role file and brief, stop, report and wait when:

1. You cannot tell your role, or your role file or brief is missing or contradictory.
2. You need a file you do not own, or the work would leave the brief's goal or scope.
3. The action is destructive or affects others: deleting data; any git state change (supervisor only); push, merge, tag or release (owner's explicit words in this task); restarting or stopping the hub, daemon, GUI or another agent's pane; replacing installed binaries; sending anything outside the machine.
4. The action changes anything outside the repo: global or other tools' settings, installing or upgrading tools, environment variables, credentials.
5. A named model, reasoning level or tool is unavailable. Report it; never substitute silently.
6. You hit a blocker you cannot clear inside your role (missing credentials, broken environment, another agent's approval prompt).
7. A choice between valid designs would be costly to undo. Give options and a recommendation.

### 3. Verify before reporting

- Check every item in the brief: done, or listed under `Unresolved Issues`.
- Run the checks the brief names (see "Checks match CI" above). Run full `cargo test` only in the isolated environment.
- Zero tests run, a skipped check, or a missing tool is `NOT_RUN` with the reason, never a pass. Do not weaken a test to make it pass.
- Do not claim what you did not run or reproduce. Mark results verified or inferred.

### 4. Report

- Lead with the outcome: verdict, what changed, what is unresolved. Use the brief's and the code's terms. Make it readable without your reasoning or tool logs.
- Then give the role-specific report and the shared report block, unchanged. Exact command lines and outputs are required evidence, not noise.

## Product principles

Agents must follow [docs/principles.md](docs/principles.md) and use its three-check lightweight acceptance (Human / Agent / Control) as the default definition of done.
Required authorization and safety rules must never be traded for a higher score.
