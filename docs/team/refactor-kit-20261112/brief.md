# CrewDesk refactoring discovery brief

Task: refactor-kit-20261112, revision 1.
Request: use Refactor Agent Team Kit and Agent Team Workflow, GPT-6.1 Sol/Terra xhigh; implement, commit and push.
Repository: D:/CrewDesk. Base: 8ae8a243df93df70f47b0fd38ea9d65c505a3a11 on main.
Remote: urtiger101-tw/CrewDesk. Current CLI identity has WRITE permission.
Preserve unrelated untracked scripts/cleanup-d-drive-20261108.ps1.

## Current phase and authorization
Discovery is complete. The owner selected option A; the two separately authorized bug fixes and bounded autofocus refactor have passed integrated validation and independent review. Commit and push are authorized for the eventual accepted work. No merge, installation, service restart, dependency change or feature/bug-fix work is authorized by this task.

## Read first
- AGENTS.md and agents/reviewer/AGENTS.md (analysis) or agents/tester/AGENTS.md (test safety).
- docs/principles.md.
- C:/Users/eda/.codex/skills/refactor-orchestrator/SKILL.md.
- README and relevant manifests/callers/tests, targeted reads only.

## Ownership
- Root supervisor: this brief, consolidated diagnosis/contract/plan, integration and Git operations.
- mapper: repository-map.md only; structure, entry points, and likely bounded seams.
- smell scout: smell-report.md only; evidence-backed candidates and trade-offs.
- behavior analyst: behavior-contract.md only; protected observable behavior and callers.
- test analyst: test-safety.md only; baseline commands and regression sufficiency. Scratch output only in target/refactor-kit-20261112/.
Analysis agents do not edit production code, tests, dependencies, global configuration, or each other's reports. You are not alone in the codebase: preserve others' work. Do not spawn more agents.

## Acceptance and outputs
Return compact path:line evidence, commands/results if executed, uncertainty, and 2-3 bounded candidate scopes. Prefer a small useful behavior-preserving slice backed by existing tests. Do not infer a defect merely from length or style. Preserve API signatures/returns/errors, logs, serialization, persistence/schema, auth/security, terminal keyboard/rendering/scroll behavior, process lifecycle and dependencies.
Use the 100-item catalog only to identify suitable technique IDs. No blanket cleanup.
Human: same user workflows. Agent: same CLI/protocol behavior. Control: retain authorization and running-session boundaries.

## Test boundaries
Do not run a full cargo suite during parallel discovery. The test analyst may run metadata/toolchain checks and inspect the existing isolated runner. Identify the smallest meaningful baseline and final CI checks: cargo +1.96.1 fmt --all --check; cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings; isolated tests. Never use the live daemon/home/socket or overwrite running binaries. No environment variable dumps.

## Reporting
Every report must include Agent Role, Instruction File, Assigned Task, Files Modified, Tests Executed, Verification Results, Unresolved Issues, Handoff Notes. Label source findings versus runtime evidence and NOT_RUN. Reports are discovery, not final approval of implementation. Acknowledge model/task receipt promptly and report results to the supervisor.

## Revision 2 — explicitly requested bug fixes
The owner additionally requests: clicking a left-sidebar session opens a pane running that session's corresponding agent; the default startup directory equals the directory from which CrewDesk was launched.
These are authorized behavior changes and MUST use separate commits from pure refactoring. Preserve existing live workspace state, session validation, native executable identity/architecture/version checks, nonce deduplication and error ordering except the verified installed-version support correction.
Static findings: initial WorkspaceCreate drops cwd (desktop_backend.rs:318-324); native Codex compatibility accepts 0.166.0/0.167.0 while the installed npm package is 0.167.1 (desktop_sessions.rs:1507). These require regression reproduction; static evidence alone is not live acceptance.
Implementer models are explicitly overridden by the owner to GPT-6.1 Sol/Terra xhigh; do not use legacy agy/Sigma defaults.
