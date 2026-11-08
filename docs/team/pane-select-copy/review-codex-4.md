Reviewed `fixes-round-3.md`, the refreshed `change.diff`, and the corresponding current sources. Review of `src/server/desktop.rs` was limited to CAPABILITIES, `Wake::Clipboard`, `Hub::app_clipboard`, and the worker's clipboard arm. Antigravity's other changes remain outside this review. Only this report was created or edited.

1. **HIGH — [src/server/desktop.rs:221](/D:/CrewDesk/src/server/desktop.rs:221) — The exact size check omits the transmitted ServerMsg envelope (round 3 finding 2, partially fixed).**  
   **Verified serialization declarations, framing contract, and byte-count calculation; live transport failure inferred, NOT_RUN.** `Hub::app_clipboard` measures a `GridServerMessage::Clipboard`. The native reader instead consumes a `ServerMsg::Grid` envelope (`src/desktop_backend.rs:325`, `src/proto.rs:65`). That outer JSON wrapper adds nine bytes. `fits_frame` measures its supplied value correctly, but the hub supplies the inner message rather than the complete on-wire value.

   **Failure scenario:** for pane 1, use 174,754 U+0001 characters. With the declared `type/data` serde representation, the inner clipboard message is 1,048,575 bytes and passes the 1,048,576-byte limit. Its complete `ServerMsg::Grid` representation is 1,048,584 bytes and cannot fit the negotiated frame. The original text's base64 payload is only 233,008 bytes, below the OSC 52 cap. The clipboard worker still terminates on write error; an oversized transmitted frame would also be rejected by the reader. Thus a near-limit app copy can still disconnect a native viewer instead of being dropped.

   **Suggested fix:** measure the complete `ServerMsg::Grid` value with the same cap used for transmission, or explicitly reserve its exact envelope size. Add boundary tests that pass the wrapped value to both the size check and `write_frame`, including this escaped-control case. Keep oversize-copy rejection independent of viewer lifetime.

2. **HIGH — [src/desktop_acme/view.rs:160](/D:/CrewDesk/src/desktop_acme/view.rs:160) — Snap's viewport reserve can oscillate after each resize.**  
   **Verified source-derived numerical trace; live GUI/PTY execution inferred, NOT_RUN.** The new viewport reserve counts distinct first-cell coordinates in the current layout. Those coordinates are rounded by `Node::layout` and can merge or separate when the viewport changes. `App::poll` refits every new frame, so the reserve can change again in response to its own resize.

   **Failure scenario:** use a 544-pixel-wide pane area with 10-pixel-wide cells. Arrange two stacked rows, each split left/right, with split ratios 0.50 and 0.49. Both are valid ordinary layout ratios.

   - At 50 columns, the available split width is 49 cells. The first panes round to 25 and 24 cells, so right panes start at columns 26 and 25. Distinct starts are `{0,25,26}`: three frame reserves. `fit` requests `floor((544 - 3*22)/10) = 47` columns.
   - At 47 columns, the available width is 46 cells. Both first panes round to 23 cells, so both right panes start at 24. Distinct starts are `{0,24}`: two reserves. `fit` requests `floor((544 - 2*22)/10) = 50` columns.

   Each resulting frame causes `src/desktop_acme/app.rs:608` to request the other size again. With a stationary window and snap enabled, the PTYs can therefore resize and redraw continuously.

   **Suggested fix:** derive reserves from stable layout topology/boundary identities rather than the current rounded cell coordinates, or otherwise ensure the layout/refit calculation converges. Add a regression that feeds successive daemon layouts back into refit and verifies a stable viewport for these ratios and dimensions.

3. **MEDIUM — [src/desktop_acme/geometry.rs:132](/D:/CrewDesk/src/desktop_acme/geometry.rs:132) — An unrelated boundary at a separator cell still leaves a snap gap.**  
   **Verified current geometry arithmetic; actual rendered appearance inferred, GUI NOT_RUN.** The new `end` lookup picks any global first coordinate at or after `first + len`. When a pane in another row starts at this pane's separator cell, that unrelated coordinate is selected instead of the actual adjacent pane's start.

   **Failure scenario:** use cells `(8,18)`, area `(1034,624)`, and rectangles `(row,col,rows,cols)`:

   - A, top-left: `(0,0,14,40)`.
   - B, top-right: `(0,41,14,80)`.
   - C, bottom-left: `(15,0,15,39)`.
   - D, bottom-right: `(15,40,15,81)`.

   Global first columns are `{0,40,41}`. A ends at cell coordinate 40, so the lookup snaps its right edge to x=345, which is D's start. Its actual right neighbour B starts at x=375. A and B both span y=3 through y=315, leaving the 30-pixel-wide strip `345 < x < 375, 3 < y < 315` uncovered. Point `(360,100)` belongs to no frame. This layout has ordinary one-cell separators and fits the new reserve calculation.

   **Suggested fix:** choose a pane's far boundary using its actual adjacency and separator, rather than an unrelated global start. Keep genuinely shared boundaries aligned. Extend the tiling tests to include split positions differing by exactly one cell, as well as the previously reported staggered case.

Disposition of the three round 3 findings:

| Round 3 finding | Current disposition | Verification |
| --- | --- | --- |
| 1 — HIGH, terminal forwarding under lock | FIXED by removing app-to-terminal forwarding. `State::app_clipboard` only queues native delivery; the pending terminal field and render prepend are gone, and the render loop has no clipboard change in the refreshed diff. | Source verified. This closes the introduced blocking path; terminal forwarding is now deferred functionality, not an implemented original goal. |
| 2 — HIGH, JSON size underestimate | PARTIALLY FIXED. Exact inner-message measurement rejects the original 200,000-control-character case, but omits the outer transport envelope near the limit. | Source verified; remaining issue is finding 1 above. `fits_frame_measures_json_escaping_exactly` was inspected but is not selected by the brief's allowed test filters, so its execution here is NOT_RUN. |
| 3 — MEDIUM, staggered snap gaps | The original four-pane case is FIXED and its new tiling regression passes. The new shared-boundary implementation still leaves a gap for one-cell-offset splits and introduces a resize feedback problem. | `snapped_staggered_splits_leave_no_strip` and the other snap geometry tests PASS. Remaining issues are findings 2 and 3 above. |

Static calculations above used the declared serialization shapes and the current `Node::layout`, `snap_stack`, `fit`, and `snap_boxes` formulas. They establish concrete counterexamples; they are not live Rust transport, PTY, or GUI reproductions. No production code or regression tests were added or changed.

Fresh validation on the current sources:

- `cargo +1.96.1 clippy --workspace --all-targets -- -D warnings`: PASS.
- `cargo +1.96.1 test --lib desktop_acme`: 148 passed, 0 failed.
- `cargo +1.96.1 test --lib osc52`: 1 passed, 0 failed.
- `cargo +1.96.1 test --lib copy::`: 3 passed, 0 failed.

Full isolated `cargo test`, live GUI/clipboard/IME acceptance, wrapped-frame boundary delivery, and PTY resize-feedback execution were NOT_RUN. The implementer's full-suite result was not independently rerun.

BLOCK
