# P1 follow-up: configurable controller, task assignment and agent communication

Owner added: configure central controller model; enter a task for controller to assign to agents; controller mediates communication between agents. This is IMPLEMENTATION in this R14, not a future proposal. After sidebar slice, implement this next in the same target/r14-p1 worktree.

Read existing src/automation/{decision_cli.rs,orchestrator.rs,orchestrator/planner.rs,decision/types.rs} and docs/team/automation/luna-high-control.md. Current source already supports controller_model/controller_effort and orchestrator propose/plan/run/status. Extend/reuse these, do not create another independent scheduler.

Ownership added: src/automation/**, scripts/luna-responses-adapter*.mjs, new focused offline fixtures/tests under tests/automation* if needed, docs/team/r14-usability-subagents/controller-contract.md and p1-controller-report.md. No src/lib.rs, src/api/** or src/desktop_acme/** except your original sidebar files. P3 owns GUI and domain exports integration; communicate required exports through controller-contract.md immediately. No Git mutations; do not revert other edits.

Acceptance:
- Persist/select controller model and effort using existing validated Config. Configuration/status read must not call external model. Retain local mode default and explicit external invocation. Never store keys in config or output.
- Human enters natural-language task plus explicitly selected agents/workspace/write scopes; controller proposes a reviewable assignment plan based on these allowed agents and capabilities. Reuse propose -> inspect -> explicit execute. No shell commands/model/provider/file scope invented by model.
- Execution coordinates selected agents with dependencies and bounded parallelism; their structured reports are available to subsequent dependent tasks. Provide inspectable messages with task ID/source agent/target agent, no implicit cross-task messages. Reuse existing inbox or dependency result machinery if available.
- Model can recommend follow-up work/message routing only inside user-approved scope. Pause/stop and failure states observable; do not auto-approve another agent's prompts or infer success from silence. Bound rounds/time/message size to avoid accidental unbounded dispatch.
- Provide clean reusable Rust entry points for GUI (P3), no GUI shell interpolation. Publish exact typed interface in controller-contract.md early so P3 can wire model selection/task composer/preview/start/status/stop after floating feature.
- Tests use local deterministic adapter fixtures, cover invalid config/unknown agent or out-of-scope assignment/reply propagation/failed worker/stop. No paid/live model requests, credential reads, global config edits, actual dispatch into owner's panes for tests.

Write progress/contract promptly; report realistic limits. If a requested behavior needs changes outside ownership, notify lead before editing. Full suite remains lead's job.
