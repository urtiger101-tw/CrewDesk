# R15 research brief: make CrewDesk more capable, human first and agent friendly

Date: 2026-11-10. Requested by the owner. Supervisor: Claude Code (pane p3). Researcher: GPT-6 Astra (pane p1).

## Goal

Find the changes that make CrewDesk much more useful. Humans come first. Agents must be able to work with it easily.
This is research only. Do not implement anything.

## Read first (read-only)

- `docs/principles.md` (mission, six principles, three-check acceptance, `V = wH*H + wA*A`).
- `docs/team/roadmap/roadmap.md`, `sequencing.md`, `ui-plan.md` (the roadmap of 2026-11-09). Do not repeat it. Check what is now done: PR #16 (controller, subagent views, Launch) and PR #17 (architecture P0–P2) merged; main is `a6b406f`.
- The code on `main`. Use Odin or `rg`. Read only the parts that you need.

## Questions

1. **Human.** Where does the owner still lose time or make mistakes when they manage many agents, accounts and machines? Examples: missed waits, wrong pane, unclear state, no undo, recovery after a crash or a black screen, settings that need the CLI.
2. **Agent.** What makes CrewDesk hard for an agent to use today? Look at the real surfaces: `crewdesk-cli pane|agent|api|session`, the API snapshot, MCP, skills, hooks. Known pain: `pane submit` returns before the text is confirmed and the caller must read the screen and then send Enter. Find other gaps: discovery, structured state, wait and notify primitives, identity, message delivery receipts, permissions, error codes.
3. **Shared.** Which domain rules can humans and agents share, so that one feature serves both entry points?
4. **New capability.** What is not in the 2026-11-09 roadmap but has high value? Give no more than 10 ideas.
5. **Do not do.** What attractive ideas must we reject, and why?

## Rules

- Finish your current owner task first. This research must not interrupt it.
- Read-only. The only file that you can create or edit is `docs/team/r15-power-research/astra-findings.md`.
- Do not run git write commands. Do not restart, replace or stop the running CrewDesk. Do not make paid calls to other models or services.
- Every claim about the code needs a source: `path:line` or a command and its result. Mark everything that you did not check as `UNVERIFIED`.
- Do not show an idea as done or tested.

## Output: `docs/team/r15-power-research/astra-findings.md` (zh-TW, short)

1. Top findings, human side (maximum 7). Each: problem, evidence, proposal, effort S/M/L.
2. Top findings, agent side (maximum 7). Same format.
3. Ranked proposal table. Columns: name, H (0–1), A (0–1), V with wH=0.65 and wA=0.35, effort, risk, Human/Agent/Control check in one line each.
4. The first end-to-end slice that you recommend for the next round, and why.
5. Reject list.
6. The report block from the root `AGENTS.md`.

When the file is complete, print one line in your pane: `R15-ASTRA-FINDINGS-READY`.
