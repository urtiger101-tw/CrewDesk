# Refactoring options

Base: 8ae8a243df93df70f47b0fd38ea9d65c505a3a11. Discovery is static unless noted. Both bug fixes are separate authorized tasks.

## Option A — shared autofocus policy construction (recommended)
Evidence: src/server/autofocus.rs:230 and :331, src/server/desktop.rs:343 construct the same Policy from mode/scope and idle/dwell milliseconds.
Technique: 002 Duplicated Code (diagnosis), 026 Extract Function (transformation); DRY is a principle, not a transformation.
Exact production write-set: src/server/autofocus.rs, src/server/desktop.rs.
Scope: one internal reusable config-to-Policy conversion, replace three constructions at their existing program points.
Preserve config snapshots, call ordering, mode-off exits, integer-to-Duration conversion, policy decisions and all public contracts. No caching or timing changes.
Candidate checks: existing desktop autofocus tests and pane_autofocus integration tests; assess policy-field coverage before source changes. Freeze tests during extraction.
Risk: low; avoids the session/cwd bug-fix files. Rollback: revert only isolated refactor commit, preserve unrelated work.

## Option B — shared global metadata tab-count guard
Evidence: server/desktop/resume.rs:109, action/tab.rs:21, action/control/create.rs:33 each count all windows and enforce METADATA_ITEMS.
Technique: 002 Duplicated Code; 026 Extract Function.
Write-set: src/server/desktop.rs and the three call-site files above.
Must preserve guard placement, error precedence and resume nonce reservation. Existing tests do not establish threshold and error-order behavior; approve a separate characterization step covering 255/256 and competing errors before extraction.
Risk: higher; adjacent to session launch behavior, so execute only after bug-fix baseline.

## Decision
The owner selected option A before pure-refactor source edits. Option B remains deferred. Both bug fixes were authorized separately and implemented in disjoint worktrees.

## Initial verification
cargo +1.96.1 fmt --all --check: PASS, exit 0.
Full tests/builds: NOT_RUN at discovery time. Rust 1.96.1 available.
Odin crewdesk project lookup: unavailable; no semantic analysis claimed. Findings use file/line inspection.

## Decision — Option A approved
The owner selected A (shared autofocus policy construction). Only src/server/autofocus.rs and src/server/desktop.rs are approved for pure-refactor production writes. No characterization-test changes are approved/needed unless a concrete coverage gap blocks the green baseline; report such a gap first.
