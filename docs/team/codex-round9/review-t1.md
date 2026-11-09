# T1 independent review

**Disposition:** No remaining confirmed finding in the reviewed scope. The round-7 overlap and the new diagonal overlap both pass on the candidate. The sampled checks are not a proof for every possible layout. This reviewer did not author the production change.

Task `codex-round9/T1`; reviewer instance `/root/reviewer`; base and HEAD `286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`. Candidate is uncommitted: `src/desktop_acme/geometry.rs` SHA-256 `f656a88438828853b0a2919a52667e481e7c7fa8e358b874ee7ef1f1dd440710` (checked before and after review). Other inspected files: `app.rs` SHA-256 `590bc1b41a2e2ad8b8d6018be6e59608c7af7dd8dff8acd476ffbcc45172ba68`, `view.rs` SHA-256 `27ee145d0e913406b4bd2653c0fcfd55e0b1b52fac8dd55150343464f7f03bfd`. No separate committed head SHA exists for this candidate. Scope: independent geometry/refit review and this report only; dependency: T1 candidate frozen by author. Budget: no paid/external model or service mutation.

| Finding / requirement | Disposition | Independent evidence |
|---|---|---|
| Round 7 finding 1: plain fallback may overlap grids in the seven-pane tree at 1472×759 | **FIXED for reported case** | Both plain and snap, three initial sizes, exact source geometry/layout/next-viewport harness; frames, grids, area and grid extents checked. |
| Round 9 baseline: seed 88, nine panes, 810×788, cell 10×18 | **FIXED for reported case** | Before fix independently reproduced p5 `[569,297,56,90]` and p9 `[609,369,176,324]`, 16×18 intersection, settled 70×34, positive dimensions; baseline harness exit 1. Candidate covers same seed/case and passed. |
| No-overlap, fit and bounds for sampled trees | **PASS, sampled only** | 64,000 candidate outputs, seeds 0..1999, 2–10 leaves, four areas, two cell sizes, two starts, both modes; zero zero-dimension skips. Positive-area frame and grid intersections, frame/grid extents and outer bounds checked. |
| Other round 7 dispositions (round 6 cycle, close/switch growth, layout key and accepted preset limitation) | **NOT_RUN in this bounded T1 review** | Prior report `docs/team/pane-select-copy/review-codex-7.md` records them; no new claim of independent revalidation. |

The cause in baseline `lanes()` was that independent horizontal/vertical offsets relied only on overlapping cell spans; chrome could shift diagonally separated panes into each other. Candidate computes vertical offsets first and introduces horizontal dependencies where vertical separation is not already guaranteed. `view::panes` consumes `snap_boxes`; Odin incoming calls show `snap_boxes` consumes `plain_boxes`, and `view::viewport` feeds `deepest` or `snap_stack` into `fit`, while `next_viewport` enforces monotonic refits. The source harness covers those geometry, tree layout and pure refit policy bodies, not a live GUI or full App/daemon.

## Commands and evidence

- Baseline snapshot `32e3ad433988375b1d15a52c32bc3862681ffc6327866424b02257409af57beb`; copied existing `target/round9-t1-search.rs` to `target/round9-review-baseline.rs`. Compared the harness geometry module with the actual baseline `geometry.rs` before `#[cfg(test)]` using Python `difflib.unified_diff`: no differences, exit 0. Harness uses actual `Node::layout` / `minimum_size` and `next_viewport` source bodies with minimal DTO scaffolding. Harness SHA-256 `c09b5b2a59917ed230f5afb9fef73150f78beF47a29037643fd5736a9bc93a06`.
- `rustc +1.96.1 --edition=2024 -O -Awarnings target/round9-review-baseline.rs -o target/round9-review-baseline.exe`, then run: compile exit 0; executable exit **1**, expected overlap reproduction after round-7 tree passes. The program returned first counterexample; no universal baseline count claimed.
- Generated `target/round9-review-candidate.rs` by replacing the harness geometry body with the candidate file up to `#[cfg(test)]` (source SHA-256 `eb1a75a818628e66ef83905ee1f2ef12fd01e3d3313ca33924f1a0f3ea07532b`). `rustc +1.96.1 --edition=2024 -O -Awarnings target/round9-review-candidate.rs -o target/round9-review-candidate.exe`, then run: compile **exit 0**; executable **exit 0**, `PASS checked=64000 skipped_zero_dimensions=0`, including round-7 tree at three starting sizes.
- After clearing inherited `CREW*`, `cargo +1.96.1 test --locked --lib desktop_acme::geometry::tests --target-dir target/round9-review-cargo`: **NOT_RUN to completion**; cancelled by reviewer while dependencies were compiling after lead requested handoff without waiting. Process exit 1 due to Ctrl+C; no test result is inferred. The lead separately reports author-run 19 geometry tests and 160 desktop tests, fmt and clippy passing; their logs are not substituted for independent results here.
- Full isolated suite / hosted CI / actual GUI, PTY and input routing: **NOT_RUN** by reviewer. Root owns the final CI-isolated suite. No daemon, release process, git state, or source was changed. A failed optional PowerShell file-hash command (brace syntax, exit 1) was followed by explicit paths, exit 0; no candidate change occurred.

## Odin call record

All calls used project `crewdesk`. `project_analysis(max_evidence=4,sample_files=4)` returned correct workspace and configured Rust backend; structural only. `find_symbol(geometry.rs,plain_boxes,include_body)` returned baseline source. `find_referencing_symbols(geometry.rs,plain_boxes)` returned zero locations; this was not treated as proof of no references. `call_hierarchy(geometry.rs,incoming,line 273,char 7)` returned `snap_boxes` plus two tests, with index completeness not proven. `find_symbol(view.rs,viewport,include_body)` returned viewport source; `find_symbol(app.rs,next_viewport,include_body,limit=3)` returned method and test. `find_referencing_symbols(geometry.rs,snap_boxes)` returned eight references, including `view::panes`. `get_diagnostics_for_file(geometry.rs)` returned current baseline clean/zero and, after candidate, current version 4 clean/zero matching candidate hash; `clean_build_proven=false`. `find_symbol(geometry.rs,lanes,include_body)` returned current candidate implementation with matching hash. No Odin edits or global configuration changes.

Human: sampled frame and grid separation pass; actual visual/click acceptance NOT_RUN. Agent: code-level geometry/refit path exercised; live agent operation NOT_RUN. Control: read-only production boundary preserved; no high-risk action or external write.

Agent Role: Independent reviewer (`/root/reviewer`)
Instruction File: `AGENTS.md`; `agents/reviewer/AGENTS.md`; package `agents/roles/independent_reviewer.agent.md`; `docs/team/codex-round9/brief.md`
Assigned Task: Round 9 T1 independent geometry review and reproduction
Files Modified: `docs/team/codex-round9/review-t1.md` only; scratch under ignored `target/round9-review-*`
Tests Executed: baseline and candidate source-body harnesses; 64,000 candidate cases; candidate Odin diagnostics; focused Cargo attempt cancelled during compilation
Verification Results: reported counterexamples fixed on candidate; no confirmed remaining defect; sampled harness PASS; full CI and GUI NOT_RUN
Unresolved Issues: general proof and live GUI/input validation not established; full isolated CI pending lead
Handoff Notes: Next owner `/root`; use frozen SHA above for T1 acceptance, then proceed to T2; no author self-approval

APPROVE
