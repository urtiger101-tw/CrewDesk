Reviewed `review-codex-5.md`, `round6-agy-brief.md`, `round6-agy-report.md`, and the current `src/desktop_acme/geometry.rs` / `view.rs`, including their tests and relevant layout/refit/painting callers. The previous six-pane 25/27-row example is fixed, but the general convergence requirement is not met, and the new per-axis fallback introduces overlapping panes. Unrelated working-tree changes were not independently reviewed. This report is the only source/documentation file created or edited; review harnesses were supplied through stdin and generated an executable only under ignored `target/`.

1. **HIGH — [src/desktop_acme/geometry.rs:247](/D:/CrewDesk/src/desktop_acme/geometry.rs:247) — Using plain `deepest()` still permits a stationary seven-pane resize cycle.**  
   **Confirmed with an independently compiled Rust harness using the current `Node::layout`, geometry implementation, and the actual `view::tab_rects` / `view::viewport` function bodies. Live GUI/PTY execution NOT_RUN.** Snap/plain viewport equality is now true for the same input frame, but it does not imply convergence across successive frames. `deepest()` calls `lanes()`, whose overlap predicates at lines 45 and 53 depend on rounded row/column spans. Changing rows can change the horizontal reserve; changing columns can change the vertical reserve. The implementation report's claim that this reserve is invariant/monotonic under feedback is false.

   **Concrete failure scenario:** keep pane area `(967,707)` pixels and cell size `(10,18)` fixed. Use this unchanged, valid seven-leaf daemon tree, with H meaning left/right and V meaning top/bottom:

   ```text
   H(0.49,
     H(0.40,
       p1,
       V(0.20, H(0.33,p2,p3), H(0.25,p4,p5))),
     V(0.25,p6,p7))
   ```

   The real Rust layout and viewport functions produce this four-state cycle:

   | Current viewport | `deepest` / `snap_stack` | Next viewport |
   | --- | --- | --- |
   | (87,34) | (4,3) | (87,32) |
   | (87,32) | (6,3) | (83,32) |
   | (83,32) | (6,2) | (83,34) |
   | (83,34) | (4,2) | (87,34) |

   These follow `floor((967 - sx*22)/10)` columns and `floor((707 - sy*42)/18)` rows. Every pane has positive dimensions throughout; daemon minimum sizing is not involved. Starting at `(80,30)` reaches `(87,34)` after one step, and eight additional transitions reproduced two complete cycles. Both `snap=true` and `snap=false` return the same next viewport at every step.

   Two rounding changes explain the feedback. At 34 rows, p2/p3 occupy rows `[0,7)`, p4/p5 `[8,34)`, and p6 `[0,8)`, so p6 does not overlap p4/p5. At 32 rows, p4/p5 begin at row 7 and overlap p6, increasing the maximum left count. At 87 columns, p2 occupies columns `[17,25)` and overlaps p5 starting at column 24; at 83 columns p2 ends at column 24, so that overlap disappears and the maximum above count drops. Thus `deepest` changes even though tree, area, and cell size do not.

   `view::viewport` at `view.rs:159` still feeds this reserve into `fit`. Odin confirmed its caller is `App::refit` at `app.rs:608`; source inspection also confirms `App::poll` refits incoming frames at line 123. Consequently the unchanged-frame deduplication cannot stop this sequence: every requested size differs from the preceding size. This exposes an existing weakness in plain sizing through the newly selected snap rule; it is not a claim that `deepest` itself was introduced in round 6.

   **Suggested fix:** use a reserve demonstrably independent of rounded overlap relationships, or a bounded sizing policy with an explicit convergence invariant. Add this seven-pane tree as a real `Node::layout -> view::viewport` feedback regression for both snap settings and multiple starting sizes. Correct the unconditional convergence claims in `snap_stack`'s comment, `view.rs:158`, and the implementation report after establishing the invariant. The new six-pane test covers its specified tree correctly but cannot establish the universal requirement.

2. **MEDIUM — [src/desktop_acme/geometry.rs:304](/D:/CrewDesk/src/desktop_acme/geometry.rs:304) — Mixing snapped X with plain Y introduces overlapping frames and covers another pane's grid.**  
   **Confirmed by the same Rust harness; actual painted pixels/hit delivery NOT_RUN.** `fit_x` and `fit_y` verify individual extents against the outer area, then lines 304-307 combine coordinates from different layouts. These checks do not preserve separation between panes. A valid stable layout can pass every grid-size and area assertion while the mixed result overlaps.

   **Concrete failure scenario:** area `(810,788)`, cell `(10,18)`, and tree:

   ```text
   V(0.49,
     H(0.49,p1,V(0.67,p2,p3)),
     H(0.51,V(0.51,p4,p5),p6))
   ```

   The viewport is already a fixed point: `(74,36) -> deepest=(3,3) -> (74,36)`. The daemon rectangles, as `(row,col,rows,cols)`, are p1 `(0,0,17,36)`, p2 `(0,37,11,37)`, p3 `(12,37,5,37)`, p4 `(18,0,9,37)`, p5 `(28,0,8,37)`, and p6 `(18,38,18,36)`. All are positive and inside the viewport.

   - The snapped X candidate fits; the snapped Y candidate overflows because p5 reaches y=813 in a 788px area. Therefore X remains snapped and every Y/height falls back to plain.
   - The resulting p3 frame is `[395,261,412,126]`, covering x `[395,807)`, y `[261,387)`.
   - The resulting p4 frame is `[3,369,402,198]`, covering x `[3,405)`, y `[369,567)`.
   - These frames overlap by **10 x 18 pixels**. With the real terminal grid insets (`terminal.rs:54`: x+8, y+30), p3's grid occupies `[403,773) x [291,381)`. Point **(404,375)** is simultaneously inside that grid and p4's header, which occupies y `[369,395)`.

   The current `view::panes` transfers these boxes directly at `view.rs:147-150`. Source inspection of terminal painting/hit registration establishes that the overlapping region can paint over p3 and route a click to p4; the harness proves the geometry, not a live rendering result. The issue occurs after convergence and is independent of finding 1. Both individual grid containment and individual area containment pass for all six returned boxes, so the new six-pane regression's assertions do not detect it.

   **Suggested fix:** choose a coherent fallback that also preserves two-dimensional pane separation. Check the final combined boxes, not just independent axis bounds; use this tree to require no pairwise frame overlap and no foreign header/grid intersection while retaining grid sizes and area bounds. Falling back on both axes resolves this particular example, but a general placement rule still needs its own separation invariant.

Disposition of the round 5 finding and round 6 requirements:

| Requirement | Current disposition | Verification |
| --- | --- | --- |
| Round 5 six-pane (99,27) <-> (99,25) cycle | FIXED for the reported tree/area/cell. | Existing Rust regression PASS. Independent harness starts `(99,27)`, `(99,25)`, `(80,24)`, `(120,40)`, `(50,15)` all reach `(96,27)` in one step and stay there for six steps. |
| Snap must use the plain viewport reserve | IMPLEMENTED. | `snap_stack(rects) == deepest(rects)`; actual `view::viewport` returns identical results for both snap settings in the targeted feedback cases. |
| Stationary viewport cannot cycle for any daemon tree | FAIL. | Finding 1: seven positive panes, fixed area/cell/tree, repeatable four-state cycle. |
| Fallback keeps each grid in its own frame and area | VERIFIED for the reported six-pane fixed point and the new fallback counterexample, with the qualification below. | Independent Rust assertions check minimum frame extents and all four outer bounds. The round 5 six-pane candidate reaches y=651; Y falls back to plain, with final maximum bottom y=609 inside area height 624. X remains snapped. This does not guarantee separation: finding 2. |
| Existing four-pane convergence, offset and staggered tiling cases | PASS. | Included in the independently rerun 152 desktop tests; no assertions/tests edited by this reviewer. |

The area-containment argument for plain fallback is conditional: when a received layout is inside viewport `(C,R)`, that viewport fits the **current** `deepest` reserve, cells are positive, and the minimum clamp does not force an oversized viewport, then each right edge is at most `C*cell_x + sx*(PAD_X+GAP) - GAP/2 <= area_width-GAP/2`; the same argument applies vertically. Each plain frame has exactly its grid extent plus padding. Candidate leaves also retain at least that extent. This explains the positive containment results, but the code does not make containment unconditional for undersized areas or an old frame during a window resize. `fit` deliberately clamps to 20x5, so an area too small for that grid cannot physically contain it. These existing constraints are not separate blocking findings. Most importantly, per-frame containment alone does not protect a grid from another overlapping frame.

Odin calls actually used, all with `project: "crewdesk"`, rooted at `D:\CrewDesk`:

| Odin call | Arguments relevant to this review | Observed result |
| --- | --- | --- |
| `project_analysis` | `max_evidence: 4`, `sample_files: 8` | SUCCESS. Correct project root; configured Rust backend for `.rs`. Structure/configuration only, no test/build claim. |
| `find_symbol` | `geometry.rs`, regex `snap_stack\|snap_boxes\|deepest\|lanes\|fit`, `include_body: false`, `limit: 12` | SUCCESS from real LSP (`source: lsp_not_regex`), 10 matching symbols including regression functions, one successful document, no backend errors, not truncated. Located production `lanes`, `deepest`, `fit`, `snap_stack`, `snap_boxes`. |
| `find_symbol` | `view.rs`, regex `viewport\|tab_rects\|panes`, `include_body: false`, `limit: 8` | SUCCESS from real LSP, 5 symbols including `tab_rects`, `panes`, `viewport`, no backend errors, not truncated. |
| `find_referencing_symbols` | `geometry.rs`, `name_path: "snap_stack"` — called twice | Initial query returned zero locations during backend warm-up. After other semantic results established real callers, re-query returned 7 locations: `snap_area`, reserve test, offset test, aligned/offset test, both feedback tests, and `view::viewport`. The initial empty result was not treated as absence of callers. |
| `find_referencing_symbols` | `geometry.rs`, `name_path: "deepest"` | SUCCESS, 10 references including `reserve`, `snap_stack`, geometry tests, and `view::viewport`. |
| `find_referencing_symbols` | `geometry.rs`, `name_path: "snap_boxes"` | SUCCESS, 5 references: tiling helper, side-by-side test, offset test, six-pane regression, and `view::panes`. |
| `find_referencing_symbols` | `view.rs`, `name_path: "viewport"` | SUCCESS, 2 references: `App::refit` at `app.rs:608` and `viewport_fits_the_area`. |
| `find_referencing_symbols` | `geometry.rs`, `name_path: "lanes"` | SUCCESS, 8 references including `deepest`, `place`, `snap_boxes`, tests, and `view::panes`. |
| `call_hierarchy` | outgoing, `view.rs`, zero-based position `(158,8)` | SUCCESS, current Rust document. `viewport -> tab_rects`, `snap_stack`, `deepest`, `fit`. |
| `call_hierarchy` | outgoing, `geometry.rs`, zero-based position `(246,8)` | SUCCESS, current Rust document. `snap_stack -> deepest`. |
| `get_symbols_overview` | `geometry.rs`, `scope: "snap_boxes"`, `depth: 1`, `limit: 8` | SUCCESS, Rust LSP, one symbol, correct range, not truncated. |
| `get_diagnostics_for_file` | `geometry.rs` — twice, initial and final freshness checks | SUCCESS, `provider: rust`, `source: lsp_pull`, `status: clean`, 0 diagnostics, `freshness: current`, `pending: false`, `stale: false`, `version_verified: true`, version 1. |
| `get_diagnostics_for_file` | `view.rs` — twice, initial and final freshness checks | Same current/clean/zero-diagnostic result, version 2. |

These were real semantic tool results, unlike round 5's missing-backend responses. Odin explicitly reports `clean_build_proven: false` for diagnostics and `index_complete_proven: false` for call hierarchy; neither is presented as a complete build or complete reference-index proof. No backend/global configuration was changed and no Odin mutation tool was used.

Independent validation performed on the current sources:

- `cargo +1.96.1 test --locked --lib desktop_acme`: **PASS, 152 passed, 0 failed**, including both feedback regressions and all snap tiling/view tests. The workspace sessions crate selected zero tests; it is not additional test coverage.
- `cargo +1.96.1 fmt --all --check`: **PASS**, exit 0, no output.
- `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`: **PASS**, exit 0, `Finished dev profile` in 0.44s.
- Source-based standalone harness: `rustc +1.96.1 --edition=2024 -O -Awarnings -o target/round6-review.exe -`, followed by `target/round6-review.exe`: final compile and execution **exit 0**. Positive assertions confirm the original six-pane convergence, snap/plain equality, Y fallback, grid extents and area bounds. Counterexample assertions confirm the seven-pane cycle over eight transitions and the stable six-pane 10x18 overlap. These confirmed failures of acceptance properties remain FAIL despite successful harness execution.

The harness loads current `geometry.rs` verbatim into a module and current `layout.rs` with only external serde derives and the unused preset-module import removed. It loads `tab_rects` and `viewport` directly from `view.rs`; a minimal `PaneRect`/`GridFrame` DTO replaces transport dependencies. A read-only observer added inside the harness exposes the candidate produced by the unchanged private `drawn`/`place` functions. No formulas in the final targeted reproduction were manually reimplemented. Exploratory seeded tree searches found the counterexamples; their absence elsewhere is not treated as proof. Initial harness-only compile/expectation mistakes were corrected before the final successful targeted run; no product code was changed.

Candidate SHA-256 values matched between semantic inspection and the final filesystem check:

- `geometry.rs`: `4ff773c25aca057475c6b7658be4aa2a4349a264b092e765d0795c0d322d18f0`.
- `view.rs`: `d558e91e3f03c4c43293b2bc7e1619d11c5d58b680c702c87845b522dad3c5d5`.

Human / Agent / Control acceptance: human-visible stationary layout behavior remains FAIL by the concrete cycle/overlap evidence; independent agent inspection and headless reproduction completed; the requested read-only source boundary was preserved. Live GUI/PTY resizing, actual overlap painting/click routing, clipboard/IME acceptance, full isolated test suite, and remote CI were NOT_RUN. No daemon/browser/service restart, commit, push, or source/test edit was performed. Antigravity's reported results were not substituted for independent evidence.

BLOCK
