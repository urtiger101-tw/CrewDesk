# Controller model selection and Sigma sub-agent verification

Task: CONTROLLER-MODELS-20261107. User authorized implementation by existing P1 Sigma, testing Sigma sub-agents, and necessary source repairs under D:/sigma. Agent Team Workflow applies. No commit, push, install, global configuration change, or live service restart is authorized.

## Ownership and dependencies

- Lead: integration and final Human / Agent / Control acceptance; owns this task directory and integration into D:/CrewDesk.
- Added user scope: fix CrewDesk GUI/CLI linkage. Lead owns D:/CrewDesk-binary-link (ab543dc), src/desktop_main.rs, src/doctor.rs, related integration tests and existing usage docs. Both executable entry points should dispatch commands through the same CLI implementation and expose client/daemon endpoint identity. New Crew pane p3 is authorized for bounded verification; do not restart existing daemons or replace the old Crew installation.
- P1 Sigma: implementation owner in D:/CrewDesk-controller-models (detached worktree based on ab543dc). Own controller configuration, CLI, adapter, corresponding tests and existing automation docs only. Coordinate any Sigma sub-agent repair before editing D:/sigma/sigma; use a separate worktree there if necessary.
- Sol xhigh: read-only discovery of Sigma sub-agent interfaces and existing tests. No product edits.
- Terra xhigh: one scoped independent final Rust / JavaScript review of Sigma's candidate; no implementation edits.

## Acceptance

1. Human: documented CLI/config selection of gpt-6.1-sol, gpt-6.1-terra, gpt-6-astra, each with low / medium / high / xhigh / max. Retain default gpt-6-luna / high and offline operation. Do not invent GUI model controls if none exist.
2. Agent: selected values must travel from the owning config boundary into the adapter request and truthful host-generated provenance; reject unsupported selections and unexpected returned controller identity. Controller effort stays separate from worker effort. Exercise all 15 combinations with offline mocked HTTP.
3. Sigma: P1 must really invoke its own sub-agent mechanism for a bounded useful read-only task, collect the result and expose tool calls / IDs / independent output. Parent-written imitation and host Codex agents are not Sigma sub-agent proof. Use the current approved provider/account; do not switch to OpenRouter, paid routes, or unapproved models. If no mechanism exists, inspect and implement the smallest usable offline-testable support, preserving authorization boundaries, and disclose actual live status.
4. Control: no real controller API charge, repository commit/push, service restart, user-pane closure, or unrelated work overwritten. Logs contain no credentials. Preserve the existing user files.

## Evidence and handoff

P1 writes D:/CrewDesk/docs/team/automation/controller-models/sigma-handoff.md with changed paths, exact test commands/counts/exit codes, base SHA, sub-agent evidence, limitations and next owner. Put sub-agent evidence in this directory. Product code remains in the worktree until lead integration. PASS / FAIL / BLOCKED / NOT_RUN / N/A must match observed evidence.

Risk: medium, controller selection and provenance boundary. Offline Rust / JavaScript regression tests and a CLI smoke are required. Live billable controller inference and hosted CI are NOT_RUN unless separately authorized. GUI acceptance is N/A if only existing CLI configuration is affected.
