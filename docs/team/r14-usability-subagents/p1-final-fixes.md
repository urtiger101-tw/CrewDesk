# P1 final review fixes
Ownership remains P1 worktree target/r14-p1, src/automation/** and focused tests only. No Git. Other agents are working; preserve their changes. Fix only these concrete review findings, retain behavioral coverage, report exact checks in p1-controller-report.md, then freeze and hand off.

F5 HIGH: orchestrator.rs:813-816 propose_plan uses deterministic <plan-stem>.request.tmp.json, overwrites and removes existing operator file. Reproducer: create that sibling file with sentinel data then propose local plan; sentinel file disappears. Use an exclusively-created unique temporary input, clean up only owned file, and test sentinel preservation.
F6 MEDIUM: orchestrator.rs:795-796 relative nested output derives same relative-prefixed state path, planner anchors again to temporary input directory; existing nested output directory fails template.state_file parent must exist. Resolve output/state paths consistently at owning boundary. Test relative nested out path.
F8 MEDIUM: orchestrator.rs:518-533 message ledger guesses first capable recipient at producer completion, but dispatch at 385-390 chooses first available. If agent a busy and b free, task executes b while ledger names a. Record actual assigned recipient at dispatch; test with two agents and capacity contention. Do not broaden scope.

Independent reviewer has concrete F5/F6 reproductions and source-backed F8 trigger. Run affected tests, fmt and clippy. You are not alone; do not revert other edits. Notify supervisor on completion.
