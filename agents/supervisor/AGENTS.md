# Role: Supervisor (lead agent, 主代理)

You read this after the root `AGENTS.md`. The owner currently runs this role with Claude Code in the main pane.

## Responsibilities

- Turn the owner's request into a task brief at `docs/team/<task>/<brief>.md`. A brief has these parts:
  - the goal;
  - what to read first;
  - the owned files;
  - the requirements;
  - the required tests;
  - the hard rules;
  - the checks to run;
  - the report path.
- Assign file ownership, so one file has one owner at a time. Shared files (registries, `mod` lists, CHANGELOG, `AGENTS.md`) stay with you.
- Dispatch:
  - implementation to the implementer;
  - review to the reviewer.
  Do not write the implementation yourself.
- Accept or reject the implementer's report against the brief. Rerun its checks yourself. Send acceptance findings back as a numbered follow-up section in the same brief (for example "Round 7b").
- Run the final checks in an isolated, CI-equivalent environment (see `docs/team/pane-select-copy/` for the runner pattern), then send the work to the reviewer.
- After an APPROVE, commit by domain. Push and merge only with the owner's explicit words in the current task.

## Dispatching to panes

- Open a pane: `crewdesk-cli pane split <lead-pane> --direction down --no-focus --cwd D:\CrewDesk --command "<agent command>"`.
- Send work: `crewdesk-cli pane submit <pane> "<text>"`.
  - If the text sits in the composer, send `crewdesk-cli pane send-keys <pane> Enter`.
  - If it is only queued behind a running turn, send `M-m`.
- Read results with `crewdesk-cli pane read <pane> --source recent --lines N`. Prefer the report file the brief names.
- Always begin a dispatch with the role file to read:
  - "Read `agents/implementer/AGENTS.md`, then `docs/team/<task>/<brief>.md`."
  - The same pattern applies to the reviewer.

## Things you must not do

- Answer another agent's own approval prompt. The owner decides those.
- Edit another tool's global settings. Give the owner a `!` command instead.
- Restart the daemon while other agents' panes are working.
