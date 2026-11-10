# Independent review — session sidebar

Scope: current task delta in `crates/crewdesk-sessions/src/{lib.rs,tests.rs}`, `src/desktop_acme/tree.rs`, `src/desktop_acme/host/tests.rs`, and only the `UiAction::Resume` arm of `src/desktop_acme/host/actions.rs`. Existing unrelated dirty changes were excluded using `baseline.diff`. I did not author the change. No earlier report was supplied.

## Finding disposition

| Finding | Disposition |
|---|---|
| A later Claude summary replaced an explicit user-chosen session title. | **Fixed and independently verified.** The implementation now stores explicit titles separately and prefers them over summaries. The original synthetic reproduction returned `Later summary`; after the fix the same reproduction returned `Chosen name`. A regression test also covers the later summary. |
| A conflicting ID/cwd inside an oversized record is skipped without validation. | **Documented partial-data limitation, not a blocking finding.** Reproduced with mixed/corrupt synthetic input. The parser explicitly returns `Partial`/`Oversized`; it does not use the skipped record for the displayed title, ID, cwd, or launch arguments. The existing budget-limited contract similarly does not validate all later records, and the source/native-executable rechecks remain. No failure on supported normal sessions or incorrect launch arguments from the skipped record was demonstrated. Later conflicting records within the read limit are still rejected. |

No outstanding concrete blocking findings within the assigned scope. This review does not establish that every record of a partially parsed file has been validated.

## Verification and Odin

- Before the title fix, from `crates/crewdesk-sessions`: `cargo check`, `cargo clippy -- -D warnings`, `cargo fmt --check`, and `cargo test`: PASS, 36 non-doc tests. These are package-scoped checks, not workspace-wide CI. Post-fix I inspected the focused delta and reran the scratch reproduction: PASS for title precedence. The implementer is responsible for final checks on the changed revision.
- Reproduction: `cargo run --offline --manifest-path target/session-sidebar-20261110/review-repro/Cargo.toml --target-dir target` returned `title=Some("Chosen name")`; the mixed/corrupt oversized case returned `title=Some("First") diagnostics=[Oversized]`.
- `git diff HEAD~1 -- '*.rs'` was inspected only to establish recent history; the task scope is the working-tree delta and baseline comparison. No unmerged paths from `git diff --name-only --diff-filter=U`. Hosted CI is NOT_RUN; review assumes required CI succeeds.
- Odin `project_analysis`: configured Rust backend. `find_symbol(parse_jsonl)`: found function. `find_referencing_symbols(parse_jsonl)`: empty result, not proof of no callers. `get_diagnostics_for_file(lib.rs)`: current at initial review, zero diagnostics; not proof of build. `call_hierarchy` first used an incorrect position and returned column outside document; second used the function position and returned incoming callers including `index_jsonl` and `prepare_resume`.
- Native GUI and actual session resume: NOT_RUN by reviewer. The pointer unit test verifies the action and selected key; it does not establish a live successful spawn.

## Follow-up review — native session resume

Reviewed only the new `src/desktop_sessions.rs` delta: 40 refresh ticks / cooperative 10-second cutoff with a budget error; PATH and native candidate limit increased to 256; PE zero revision handling; Codex version 0.167.0 added beside 0.166.0; associated synthetic regression. No concrete blocking defect found. Direct candidates still pass PE architecture, native identity, and version checks. npm candidates still use the fixed active package roots and verify package/dependency versions, platform metadata, PE architecture, and path containment. The existing scan limits remain cooperative: arbitrary filesystem calls are not guaranteed to finish within the nominal deadline. Version normalization also applies to package metadata through the shared compatibility function, not only to PE resources; four-component zero-revision inputs are accepted intentionally by the new test.

Follow-up source review only; follow-up test suite, live native resolution, and actual resumed pane NOT_RUN by this reviewer. The implementer owns current-revision test and runtime evidence. No unrelated code was re-reviewed.
## Follow-up review — Codex session names

Reviewed the name-index overlay in `src/desktop_sessions.rs` only. No concrete blocking defect found. Default discovery binds the index to Codex home, while explicit-root configuration leaves it disabled. Names are screened before use, joined only to existing Codex entries through validated rollout filename IDs, and hidden by privacy mode; the overlay does not alter resume identity, executable, or cwd. The new regression covers name updates, no phantom rows, privacy, sensitive-name fallback, missing index, and explicit-root isolation.

The optional index is ignored if its entire file exceeds the 1 MiB bound; entries after the 4,096-record cap or cooperative time cutoff are not included. The current real index metadata observed in this review was 74,908 bytes, but no inference is made about its future size. This review did not run the follow-up tests or inspect private session contents; live display of an indexed name remains for the implementer's acceptance evidence.
Agent Role: Independent reviewer
Instruction File: `D:/CrewDesk/agents/reviewer/AGENTS.md`
Assigned Task: Review scoped sidebar/session parser changes, the native-resume follow-up, and the Codex name-index overlay for concrete correctness and acceptance blockers.
Files Modified: `target/session-sidebar-20261110/review.md`; scratch reproduction under `target/session-sidebar-20261110/review-repro/`.
Tests Executed: Package check, clippy, fmt, test before fix; focused synthetic scratch reproduction before and after fix.
Verification Results: Initial package checks pass; title finding fixed in focused recheck.
Unresolved Issues: Partial records may contain unvalidated skipped identity information, as documented above; live GUI acceptance is not established here.
Handoff Notes: Follow-up checks and actual native GUI/resume acceptance are separate and not established by this reviewer.

APPROVE
