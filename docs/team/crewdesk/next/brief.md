# CD-NEXT: land pending work, then make agent status obvious to humans

Owner request 2026-11-05: continue CrewDesk development. GPT-6.1 Sol leads
implementation with the Agent Team Workflow (`$team-orchestrate`). Claude Opus 5.5
is the outer lead: it runs the final guarded gates, performs the commits and reports
to the owner.

Read first: `AGENTS.md`, `docs/principles.md`, `docs/plans/2026-11-04-crewdesk-ux.md`,
`docs/design/concepts/brief.md` and the two concept PNGs, `docs/team/crewdesk/w1/guardian.md`.
Done means the three checks in `docs/principles.md` (Human / Agent / Control).

## Baseline of this worktree (`D:\CrewDesk-next`, branch `feat/crewdesk-next`)

- HEAD `2da4edb` = `main` (84d8b18) merged with `fix/prefix-nits` (7 commits: prefix nits,
  session title cleanup, `desktop_ui` split into `sidebar/toolbar/panes`, UX waves). Not on main yet.
- Uncommitted on purpose: the `src/api/pane/submit.rs` composer heuristic rewrite, principles
  docs, README/AGENTS notes, CHANGELOG and `native-validation.md` updates.
- The `submit.rs` authors did not review it, and its daemon tests have not passed here: run in a
  plain environment, 5 tests fail with `missing packaged CrewDesk CLI` because they need
  `CREWDESK_TEST_PACKAGE_BIN` and the guardian. Treat that as NOT_RUN, not as a product failure.

## Tasks

T1. Review and settle `src/api/pane/submit.rs`. Check that the looser composer detection cannot
report `submitted` falsely (status honesty, principle 4) and cannot press Enter on the wrong
target. Fix what you can demonstrate.

T2. Finish Wave 3 of the UX plan. Independently review the 7 merged commits; fix real findings.
Check H1-H6 and A1-A3 against the code and state which are actually met. Write A4 in
`skills/crewdesk/SKILL.md`. Add the UX work to `CHANGELOG.md` (the prefix entry already exists).

T3. Human-first status, the gap between the concept images and the product. First check what
already exists; do not rebuild it.
- Each pane header shows agent name, state glyph and pane ID at a glance.
- A bottom status bar shows connection state, workspace, pane count and attention count.
  Show CPU only if truly measured; never a placeholder value.
- A blocked pane is unmistakable, with a "go to pane" action and a statement that nothing
  has been run on the human's behalf.
- Localized zh-TW and en, using the existing i18n approach and theme tokens.
- Agent check: the same attention information must be readable from `crewdesk-cli` JSON. Reuse
  the existing path if there is one; add the smallest one if there is not.

Control limit for T3: do NOT build the concept image's Approve/Deny buttons as key injection. The
daemon cannot know what an agent's prompt is asking, so such buttons would approve blindly. If you
believe a safe design exists, write it in the report as a proposal for the owner and do not build it.

## Team rules

- Lean team: use only the `team_*` roles needed, at most 4 running at once. Assign workers
  `gpt-6.1-terra` xhigh by default. If a named model is unavailable, say so in the report; do not
  silently substitute a model or effort level.
- One file, one owner. Sol integrates shared files (`CHANGELOG.md`, i18n tables, protocol,
  `mod`/`lib.rs` declarations) and freezes any protocol change before dispatching workers.
- A non-author must review each change. Keep reviews read-only and reproduce findings.
- Keep logic in small functions and add tests for new behaviour. Do not delete or weaken existing
  assertions. Add no new dependencies.

## Hard limits

- Work only inside `D:\CrewDesk-next`. Never edit `D:\CrewDesk` or any other worktree.
- Do not run `git add`, `commit`, `push`, `stash`, `reset`, `checkout`, `rebase` or `merge`.
  Leave changes in the working tree. Read-only git commands are fine.
- Never connect to, start against, stop or restart the live Crew daemon (`crew-eda.sock`,
  `crew.exe`) or the running test daemon from `D:\CrewDesk-compat`. Do not kill any process you
  did not start. Do not run `crew`, the GUI, installers or `scripts/*.ps1`.
- No real agent, account or paid provider calls.
- Do not widen ACLs or change global settings. If the sandbox blocks something, record it and
  move on; do not work around it.

## Running in live Crew pane p4 (read this)

The owner opened this Sol session in pane p4 of the live Crew daemon, with Full Access and cwd
`D:\CrewDesk`. Two consequences:
- The sandbox no longer enforces the limits above. They hold anyway; treat them as binding.
- Your shell inherits `CREW_SOCKET=crew-eda.sock` and related variables. Use absolute paths into
  `D:\CrewDesk-next` or set the working directory on every command, and pass that directory to every
  worker. Before any `cargo` or test command, clear the inherited variables in that shell:
  `Get-ChildItem Env: | Where-Object Name -like 'CREW*' | ForEach-Object { Remove-Item "Env:$($_.Name)" }`.
- `D:\CrewDesk` holds the same files as uncommitted work. Do not edit them there.

## Allowed commands

Use toolchain `+1.96.1` with `--locked`: `cargo fmt --all`, `cargo check --all-targets`,
`cargo clippy --all-targets -- -D warnings`, and focused `cargo test --lib -q -- <filter>`.
Tests needing a daemon, named pipes or the packaged CLI may fail in the sandbox: list them as
NOT_RUN for Claude's guardian run. Do not run the full suite.

## Reporting

- Append one line to `docs/team/crewdesk/next/progress.md` at each stage change, so that the
  owner and Claude can follow along.
- When finished, write `docs/team/crewdesk/next/report.md`: what each role did; T1-T3 results;
  review findings and how each was resolved; files changed and a proposed commit split by domain;
  each command with its final result line; NOT_RUN items and limitations; anything for the owner
  to decide. Be factual: implemented is not verified.
- Make the last line of `report.md` exactly `STATUS: READY_FOR_LEAD` or `STATUS: BLOCKED <reason>`.
