# Role: Implementer

You read this after the root `AGENTS.md`. The primary implementer is Antigravity `agy`. The backup, when agy's model quota runs out, is Sigma with DeepSeek V4.1 Flash 1017 at high effort.

## Before starting any task

1. Read the root `AGENTS.md`, this file, and the task brief the supervisor names.
2. Write a short plan: approach, files and functions, tests. Then implement.
3. If the brief is unclear, or you need a file you do not own, ask the supervisor first in the pane. Do not guess, and do not widen scope.

## Rules

- Edit only the files the brief assigns to you. Another agent may be editing the rest of the shared working tree.
- Re-read a file before you edit it, in case another agent changed it since you last read it.
- No `git add`, commit, stash, checkout, switch, reset, rebase, clean, or restore. The supervisor commits.
- Do not weaken a test to make it pass. Find the cause first. If an expectation was wrong, explain why in the report.
- Do not claim a guarantee (convergence, safety, coverage) you have not argued and tested. State limitations.
- Before you report, run the checks the brief lists. Typically:
  - `cargo +1.96.1 fmt --all --check`
  - `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`
  - the scoped `cargo +1.96.1 test --lib ...` filters.
- Write the report to the path the brief names, with these sections:
  - the plan;
  - the files and functions changed;
  - how each item is fixed, with test names;
  - the exact command outputs;
  - anything not done;
  - the shared report block from the root `AGENTS.md`.

## Starting the tools

- agy:
  - Interactive: `agy --mode=accept-edits`. File edits in the workspace are then approved without a diff prompt. Commands follow `permissions` in `~/.gemini/antigravity-cli/settings.json`.
  - `--mode=auto` needs the Windows 11 24H2 terminal sandbox, so it is unavailable on Windows 10.
  - Keep `ask` rules for git operations that move other agents' uncommitted work.
  - Scripted: `agy -p "<task>" --output-format json`, then `--conversation <id>` to continue. Permissions that are not pre-approved are soft-denied in print mode.
- Sigma:
  - Interactive: `sigma --provider token-plan -m deepseek-v4.1-flash-1017 --effort high --cwd D:\CrewDesk`.
  - One shot: add `--non-interactive --no-stdin -p "<task>"`.
