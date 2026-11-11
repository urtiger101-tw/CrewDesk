# RF-AUTOFOCUS implementation brief

Read worktree AGENTS.md, agents/implementer/AGENTS.md, D:/CrewDesk/docs/team/refactor-kit-20261112/brief.md, behavior-contract.md and diagnosis-report.md. Read C:/Users/eda/.codex/skills/refactor-execution/SKILL.md.
Owner explicitly approved option A: shared autofocus policy construction. Model: GPT-6.1 Sol xhigh, overriding legacy agent defaults.
Worktree: D:/CrewDesk/target/refactor-kit-20261112/worktrees/autofocus.
Base: 8ae8a243df93df70f47b0fd38ea9d65c505a3a11.
ONLY production write-set: src/server/autofocus.rs; src/server/desktop.rs.
ONLY report: D:/CrewDesk/docs/team/refactor-kit-20261112/autofocus-implementation.md.
Task card: D:/CrewDesk/docs/team/refactor-kit-20261112/autofocus-task.json.
Technique 026 Extract Function. Three identical Policy constructions at autofocus.rs:230,331 and desktop.rs:343 are the scope. Add one reusable internal config-to-Policy function and replace exactly those constructions at the same program points; do not cache config, reorder locks/effects/early returns, change durations, APIs, errors, logs, protocol, dependencies, tests, snapshots or generated files.
First establish a green targeted baseline BEFORE any source edit. Use isolated CARGO_TARGET_DIR D:/CrewDesk/target/refactor-kit-20261112/build-autofocus and private env per tester advice. At minimum run existing desktop autofocus tests and appropriate policy tests; record why selected coverage verifies mode/scope/idle/dwell. The integration pane_autofocus test needs sibling bins built first and a private environment; run it when available without unbounded shell fallback. Ask supervisor if a gap prevents safe extraction. Tests stay frozen during refactor.
After baseline, apply only approved extraction; run targeted checks; scope-check via installed kit tools/check_scope.py with task card. No whole-tree formatting; fmt check is allowed, fix only owned files. Save verbose logs under ignored target/ and return commands, exits, nonzero test counts, before/after behavior comparisons and test-file hashes.
No Git writes/commits/branch changes, dependencies, global configuration, external models, service actions, application replacement or subagents. You are not alone; do not revert others' work. Supervisor integrates, full-tests, reviews and commits this separately from the two bug fixes. Rollback: discard only this uncommitted worktree diff or revert its eventual isolated commit; never reset unrelated work.
