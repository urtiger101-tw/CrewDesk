Reviewed `review-codex-6.md`, `round7-agy-brief.md` including Round 7b, `round7-agy-report.md`, and the current `app.rs`, `geometry.rs`, and `view.rs`, with relevant layout, host, and painting callers. Both specific round 6 counterexamples are fixed, and closing a pane / switching tabs permits growth. One remaining geometry defect is confirmed: the unchecked plain fallback can itself overlap terminal grids. The accepted same-pane-set preset limitation is not a blocking finding. Unrelated working-tree changes were not independently reviewed. This report is the only source/documentation file created or edited; stdin harnesses generated executables only under ignored `target/`.

1. **MEDIUM — [src/desktop_acme/geometry.rs:316](/D:/CrewDesk/src/desktop_acme/geometry.rs:316) — The plain fallback is not checked for overlap and can return intersecting terminal grids.**  
   **Confirmed with a Rust harness using current source bodies, including `Node::layout`, geometry, `view::viewport`, and `App::refit`. Live GUI/PTY execution NOT_RUN.** The new pairwise test at lines 300-309 checks only `candidate`. When either fit check fails, line 316 returns `plain` without checking its separation. Plain placement is not inherently overlap-free: `lanes()` counts preceding panes with direct span overlap, rather than preserving the pixel offsets of the preceding frames. A tall predecessor can acquire a larger offset than its right-hand neighbour.

   **Concrete failure scenario:** fixed pane area `(1472,759)` pixels, cell `(10,18)`, snap enabled, and this valid seven-pane tree:

   ```text
   H(0.33,
     H(0.33,
       V(0.80,p1,H(0.33,p2,p3)),
       p4),
     V(0.80,H(0.20,p5,p6),p7))
   ```

   This is a stationary sizing result: `(138,35) -> deepest=(4,3) -> fit=(138,35)`. The actual refit methods also reach it in one request from `(160,50)` after a fresh area/layout fit, then stop. All panes have positive dimensions; the smallest has 5 columns and 7 rows, so this is not an undersized-area or zero-sized-pane case. No preset switching is involved.

   The real daemon layout and returned boxes include:

   | Pane | `(row,col,rows,cols)` | Final `[x,y,width,height]` |
   | --- | --- | --- |
   | p1 | (0,0,27,15) | [3,3,166,522] |
   | p2 | (28,0,7,5) | [3,549,66,162] |
   | p3 | (28,6,7,9) | [85,549,106,162] |
   | p4 | (0,16,35,29) | [229,3,306,666] |
   | p5 | (0,46,27,18) | [507,3,196,522] |
   | p6 | (0,65,27,73) | [719,3,746,522] |
   | p7 | (28,46,7,92) | [529,591,936,162] |

   The snapped candidate puts p6 at `[741,3,746,546]`, ending at x=1487, beyond area width 1472, so the both-axis fallback is taken. The harness verifies every final box equals `pane_box` on both axes and every grid fits its own frame and the outer area. Nevertheless:

   - p4 spans x `[229,535)`, y `[3,669)`; p5 spans x `[507,703)`, y `[3,525)`. Their frames overlap by **28 x 522 pixels**.
   - With the real grid insets (`terminal.rs:54`, x+8 and y+30), p4's grid is `[237,527) x [33,663)` and p5's is `[515,695) x [33,519)`. The grids overlap by **12 x 486 pixels**; point **(520,100)** belongs to both.
   - The root cause is observable in `lanes`: p4 counts p1/p2/p3 and receives three left frame offsets, while p5 overlaps only p1 and p4 and receives two. The fallback can therefore move p5 into p4 despite their disjoint daemon cell rectangles.

   `view::panes` applies the returned frames directly at `view.rs:147-150`. The terminal painter registers each grid as a `PaneBody` hit region and draws its runs there (`terminal.rs:93-105`), so the overlapping region has competing pane content and input targets. Geometry and shared hit-region coordinates are confirmed; actual pixels and live click routing were not exercised. This is a remaining separation defect in the selected fallback, not a recurrence of resize cycling or the accepted preset-growth limitation. The plain-placement weakness predates this round, but returning it from the new candidate-only guard does not satisfy the intended no-overlap result.

   **Suggested fix:** make the fallback placement itself preserve pane separation and reserve enough chrome for its actual offsets, or choose another placement/refit rule with that invariant. Check the boxes that will actually be returned, including the fallback branch; returning `plain` again after detecting a collision does not resolve it. Add this tree as a regression requiring pairwise frame separation, disjoint grid hit regions, unchanged daemon grid sizes, and outer-area containment at the settled viewport.

Disposition of round 6 findings and round 7 / 7b requirements:

| Requirement | Current disposition | Independent verification |
| --- | --- | --- |
| Round 6 HIGH, seven-pane four-state resize cycle | FIXED by stateful refitting for both snap settings. | Actual refit bodies, real layout and viewport: all required starts stop and remain unchanged for eight additional iterations. Results below. |
| Round 6 MEDIUM, original mixed-axis overlap tree | FIXED for the reported case. | At area `(810,788)`, cell `(10,18)`, viewport `(74,36)`, every returned box equals plain on both axes, all grids/frames fit, and every pair is disjoint. p3 is now `[395,261,386,126]`, p4 `[3,369,386,198]`; their previous overlap is gone. General fallback separation still fails in finding 1. |
| Growth after closing a pane | PASS for snap on and off. | Real `refit` / `viewport` methods grow `(95,31)` to `(97,31)` in unchanged area `(1000,600)` when a two-pane horizontal tree becomes one pane, and emit the matching `GuiAction::Resize` into the harness sink. Existing full-App regression also passes. |
| Growth after switching to a tab with fewer panes | PASS for snap on and off. | Switching from tab 1's two panes to tab 2's single pane grows `(95,31)` to `(97,31)` and emits the matching resize, including with inactive-tab rectangles present. Existing full-App regression also passes. |
| Stable layout key | PASS for inspected protocol path and tested cases. | Sorted IDs ignore rectangle order; inactive-tab rectangles do not change the active key or send a resize. `capture` supplies `window.panes()` (or the zoomed pane), so rounding alone does not add/remove IDs. A changed active tab or pane set permits a fresh fit. |
| Four-pane and six-pane regressions / offset and staggered tiling | PASS. | All remain in the independently executed desktop suite, with the new pairwise assertions in the tiling helper. |
| Same-pane-set preset growth restriction | ACCEPTED LIMITATION, not blocking. | Reproduced and evaluated below; no additional harm found in that targeted case. |

Independent seven-pane feedback results, identical for `snap=false` and `snap=true`:

| Starting viewport | Area/key already remembered | Fresh area/key fit |
| --- | --- | --- |
| (87,34) | (87,34) -> (87,32) -> (83,32), then no resize | Same result |
| (80,30) | Remains (80,30); larger candidate is suppressed | (80,30) -> (87,34) -> (87,32) -> (83,32), then no resize |
| (120,40) | (120,40) -> (83,32), then no resize | Same result |

Every case was followed by eight additional real `refit` calls with regenerated daemon rectangles; no new resize was emitted. A policy fixed point need not equal the unconstrained `view::viewport` candidate: at `(83,32)` that candidate can be `(83,34)`, and suppressing that growth is the intended mechanism. Holding `(80,30)` is likewise permitted for an already remembered area/key; initial/fresh fitting still permits growth.

The convergence argument is sound **between changes of area, cell size, active tab, or pane set**. After an initial fresh fit, `next_viewport` only accepts a component-wise minimum with at least one strictly smaller integer dimension. The nonnegative rank `(cols-20)+(rows-5)` strictly decreases on each actual stationary resize, so there can be at most that many further requests from a given current size. `App::viewport` clamps actual requests to 20..1000 columns and 5..500 rows. `refit` records the new area/key even when a fresh target equals the current size, preventing repeated unlocks. Area/key changes deliberately restart the argument. Font changes clear both remembered values; the real host calls `cell_changed` only when measured cells differ (`host.rs:293`), so ordinary repainting does not repeatedly unlock growth. No new convergence defect was established in these paths. This termination argument does not prove that plain placement is separated; finding 1 remains at a fixed point.

The accepted preset limitation was tested using the same two pane IDs: horizontal -> vertical changes `(95,31)` to `(95,28)` in area `(1000,600)`; switching back to horizontal holds `(95,28)` rather than growing rows. Another identical `area_changed(1000,600)` call still holds it, while resizing to `(1000,601)` permits `(95,31)`. Grid/frame/area bounds and pairwise separation pass for this held layout. The test found unused capacity, consistent with the accepted tradeoff. Changing cells to `(8,16)` then permits `(119,34)`, confirming the font reset. These checks ran with both snap settings and are independent of the blocking tree above.

Nonblocking documentation correction: `geometry.rs:243-246` still incorrectly attributes reserve stability to split structure even though `snap_stack` returns rounded-overlap-based `deepest`; lines 258-259 still describe per-axis fallback. Update these comments to the implemented App monotonic rule and both-axis fallback. The revised `view::viewport` comment correctly locates cycle prevention in `App`.

Odin calls actually used, all with `project: "crewdesk"`, rooted at `D:\CrewDesk`:

| Odin call | Arguments relevant to this review | Observed result |
| --- | --- | --- |
| `project_analysis` | `max_evidence: 3`, `sample_files: 5` | SUCCESS, correct root, configured Rust backend for `.rs`; live structure/configuration only. |
| `find_symbol` | `app.rs`, regex `next_viewport\|tab_pane_key\|refit\|cell_changed\|area_changed`, `limit: 14`, no bodies | SUCCESS from real LSP, 8 matching symbols including both pure helpers, refit/reset methods and related tests; no backend errors or truncation. |
| `find_symbol` | `geometry.rs`, regex `snap_boxes\|snap_stack\|place\|lanes`, `limit: 8`, no bodies | SUCCESS, 5 symbols including the four production functions and the new overlap regression; no backend errors or truncation. |
| `find_symbol` | `view.rs`, regex `viewport\|tab_rects\|panes`, `limit: 8`, no bodies | SUCCESS, 5 symbols including all three production functions; no backend errors or truncation. |
| `find_referencing_symbols` | `app.rs`, `name_path: "next_viewport"` | SUCCESS, 13 locations: `App::refit`, ten helper assertions, and two feedback-test calls. |
| `find_referencing_symbols` | `app.rs`, `name_path: "tab_pane_key"` | SUCCESS, one production reference in `App::refit`. |
| `find_referencing_symbols` | `app.rs`, `name_path: "impl App/cell_changed"` | SUCCESS, `Host::sync_cell` at `host.rs:294`. The surrounding source guard verifies change-only invocation. |
| `find_referencing_symbols` | `geometry.rs`, `name_path: "snap_boxes"` | SUCCESS, 6 references: tiling helper, side-by-side test, offset test, six-pane feedback test, new fallback regression, and `view::panes`. |
| `call_hierarchy` | outgoing, `app.rs`, zero-based `(609,8)` (`refit`) | FAILED: `BACKEND_ERROR`, `External path is not authorized`. No complete outgoing hierarchy claimed and no path policy changed/bypassed. Bounded source reading supplied the missing inspection. |
| `call_hierarchy` | incoming, `app.rs`, zero-based `(609,8)` | SUCCESS: `cell_changed`, `area_changed`, `refit_if_needed`, and the two growth regressions. |
| `call_hierarchy` | outgoing, `view.rs`, zero-based `(158,8)` | SUCCESS: `viewport -> tab_rects`, `snap_stack`, `deepest`, `fit`. |
| `read_file` | `app.rs`, lines 610-628 | SUCCESS, actual refit body and source SHA-256, matching filesystem candidate. |
| `get_diagnostics_for_file` | `app.rs` | SUCCESS, version 5, current verified Rust pull diagnostics, 0 findings, clean, not pending/stale. |
| `get_diagnostics_for_file` | `geometry.rs` | SUCCESS, version 4, same current/verified/clean result, 0 findings. |
| `get_diagnostics_for_file` | `view.rs` | SUCCESS, version 6, same current/verified/clean result, 0 findings. |

Diagnostic results explicitly have `clean_build_proven: false`; successful hierarchy results have `index_complete_proven: false`. They are semantic inspection evidence, not full builds or complete-index guarantees. No Odin mutation tool was used and no backend/global configuration was changed.

Independent validation performed on this candidate:

- `cargo +1.96.1 test --locked --lib desktop_acme`: **PASS, 157 passed, 0 failed**, including the new monotonicity, seven-pane feedback, close/switch growth and original overlap regressions. The sessions crate selected zero tests and is not additional coverage.
- `cargo +1.96.1 fmt --all --check`: **PASS**, exit 0, no output.
- `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`: **PASS**, exit 0, `Finished dev profile` in 0.48s.
- Source-based harness: `rustc +1.96.1 --edition=2024 -O -Awarnings -o target/round7-review.exe -`, then `target/round7-review.exe`: compile/execute **exit 0**. Positive assertions cover all 12 seven-pane combinations (two snap settings, remembered/fresh boundaries, three starts), eight quiet steps per case, original overlap repair, close/switch growth, stable keys, accepted preset behaviour, and font reset. Counterexample assertions confirm finding 1 at its fixed point and the same result reached from `(160,50)`. Successful harness execution confirms that counterexample; the required general no-overlap property is FAIL.

The harness embeds current `geometry.rs` verbatim and current `layout.rs` with only serde derives and unused preset imports removed. It extracts actual `tab_rects` / `viewport` bodies from `view.rs`, and actual `tab_pane_key`, `next_viewport`, `App::viewport`, `cell_changed`, `area_changed`, and `refit` bodies from `app.rs`. Minimal DTO/state scaffolding replaces unrelated dependencies, and `send` records `GuiAction::Resize` into a local sink. A harness-only observer exposes unchanged private candidate placement. This exercises the shipping decision methods, not a manually transcribed policy, but is not a full backend or live daemon test. Seeded searches located the new tree; no universal claim is based on their sampled coverage. No source/regression test was added or changed.

Candidate SHA-256 values matched initial semantic/filesystem inspection and the final filesystem check:

- `app.rs`: `590bc1b41a2e2ad8b8d6018be6e59608c7af7dd8dff8acd476ffbcc45172ba68`.
- `geometry.rs`: `0d214516bc81c7fa37a138e80c3eefd546c5d1f60da80675300cb48186a28551`.
- `view.rs`: `27ee145d0e913406b4bd2653c0fcfd55e0b1b52fac8dd55150343464f7f03bfd`.

Human / Agent / Control acceptance: stationary resizing and requested growth behaviour pass the headless checks; layout separation still fails with intersecting grid/input regions. Independent semantic inspection and source-based reproduction completed; the read-only source boundary was preserved. Actual GUI/PTY resizing, painted overlap/click delivery, clipboard/IME acceptance, full isolated test suite and remote CI were NOT_RUN. No daemon/service/browser restart, commit, push, or other source/documentation edit was performed. Antigravity's results were not substituted for independent evidence.

BLOCK
