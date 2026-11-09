Reviewed `fixes-round-2.md`, the refreshed `change.diff`, and the corresponding current sources. In `src/server/desktop.rs`, review was restricted to the four named clipboard hunks: CAPABILITIES, `Wake::Clipboard`, `Hub::app_clipboard`, and the worker's clipboard arm. Antigravity's input-target/composition implementation and `input.rs`, `paint.rs`, and `grid.rs` changes were excluded from code review. This report is the only file created or edited by this review.

1. **HIGH — [src/server.rs:2382](/D:/CrewDesk/src/server.rs:2382) — Terminal clipboard forwarding still blocks under the shared server mutex (round 2 finding 2, partially fixed).**  
   **Verified source/locking path; live backpressure scenario inferred, NOT_RUN.** `State::app_clipboard` now queues terminal text without doing I/O, and native clipboard messages use their client worker. However, the terminal render loop holds the shared mutex acquired at `src/server.rs:2270` while taking `pending_clipboard`, prepending OSC 52, and synchronously calling `write_msg`. That function still performs blocking `write_all` and `flush`.

   **Failure scenario:** an attached terminal client stops consuming output while its session's active app emits a permitted large OSC 52 write. Even if `render_client` returns no screen changes, the new pending-clipboard branch makes the output nonempty. Once pipe capacity is exhausted, the render thread retains the mutex and stalls pane readers and control requests. Reusing an existing write site changes where the stall occurs, not the blocking behavior.

   **Suggested fix:** have a bounded per-client output writer own each terminal stream and perform blocking writes outside the shared mutex, with a slow-client policy. Add a regression where a nonreading terminal client receives clipboard-only output and unrelated state/control work must still complete.

2. **HIGH — [src/server/desktop.rs:217](/D:/CrewDesk/src/server/desktop.rs:217) — Clipboard size estimation can admit a frame that disconnects native clients.**  
   **Verified size arithmetic and serializer/worker control flow; live disconnect inferred, NOT_RUN.** The new guard estimates JSON size as `text.len() * 2 + 256`. JSON control characters such as U+0001 require six bytes each (`\u0001`). This estimate can therefore pass text that exceeds the negotiated frame limit when actually serialized. The worker's clipboard arm at `src/server/desktop.rs:2716` treats the serialization error as a reason to break out of the client worker, rather than dropping the oversized clipboard event.

   **Failure scenario:** an app emits OSC 52 containing 200,000 U+0001 characters. Its base64 payload is 266,668 bytes, below the 1 MiB parser cap. The hub estimate is only 400,256 bytes, below the default 1,048,576-byte frame limit, so it queues the event. The serialized text alone requires 1,200,000 bytes, causing `write_frame` to fail its bounded serializer and the clipboard arm to terminate each receiving native client worker.

   **Suggested fix:** check the actual serialized message size, including its envelope, or use a correct conservative escaping bound. Oversized clipboard events should be dropped without closing an otherwise healthy viewer. Add cases with JSON-escaped controls and reduced negotiated frame limits.

3. **MEDIUM — [src/desktop_acme/geometry.rs:119](/D:/CrewDesk/src/desktop_acme/geometry.rs:119) — Snap leaves gaps in staggered split layouts.**  
   **Verified geometry arithmetic from the current implementation; actual rendered appearance inferred, GUI NOT_RUN.** Each pane grows to the minimum neighbour start coordinate over its entire span. Neighbours can have different pixel starts because `lanes` counts different overlapping panes, so the nearest edge for one part of a pane does not close the rest of its boundary.

   **Failure scenario:** use cell size `(8, 18)`, pane area `(1034, 624)`, and these valid cell rectangles, expressed as `(row, col, rows, cols)`:

   - A, top-left: `(0, 0, 14, 60)`.
   - B, bottom-left: `(15, 0, 15, 60)`.
   - C, top-right: `(0, 61, 9, 60)`.
   - D, bottom-right: `(10, 61, 20, 60)`.

   C starts at x=513, while D starts at x=535 because D overlaps both left panes. A snaps its right edge to C at x=513 and its bottom to B at y=315. C ends at y=225; D begins at `(535, 225)`. No snapped frame covers `513 < x < 535, 225 < y < 315`: a 22-by-90-pixel empty strip remains. The existing snap tests cover aligned boundaries and do not catch this case.

   **Suggested fix:** derive consistent shared pixel boundaries from the layout partitions before snapping, rather than independently growing to the minimum overlapping neighbour. Add the staggered four-pane case and assert absence of internal uncovered regions, alongside unchanged cell-grid sizes.

Disposition of the three round 2 findings:

| Round 2 finding | Current disposition | Verification |
| --- | --- | --- |
| 1 — HIGH, session recency used as focus | FIXED for the reviewed redesign. The daemon clipboard writer/recency gate is removed. `src/desktop_acme/app.rs:129` consumes each clipboard sequence once and checks current window focus plus active-tab visibility. Terminal delivery is scoped to clients showing the originating session's active pane and leaves system clipboard policy to their outer terminal. | Source verified; `an_app_copy_reaches_the_clipboard_only_when_focused_and_on_screen` PASS. Native transport and live focus acceptance NOT_RUN. |
| 2 — HIGH, client writes under lock | PARTIALLY FIXED. `State::app_clipboard` performs no client I/O; the named native clipboard worker arm writes without acquiring the state lock. Terminal forwarding still performs blocking I/O under that lock. | Source verified; remaining issue is finding 1 above. |
| 3 — MEDIUM, local gesture release changes owner | FIXED at `src/desktop_acme/app.rs:397`. `local_drag` preserves local ownership, finalizes the final release cell, and clears the dragging state despite Shift/mode changes. | Both `a_local_drag_finishes_locally_after_shift_is_released` and `a_local_drag_stays_local_when_the_app_turns_on_mouse_mode` PASS. |

The snap preference defaults on, is loaded/saved through the existing preferences path, and is wired to the fourth sidebar layout button. The new square-frame flag reaches frame/header/body painting; terminal rows, columns, and grid hit geometry remain unchanged. The staggered-layout defect above prevents concluding that snapping closes all internal gaps.

Input integration was reviewed at the allowed call sites: `App::composition` at `src/desktop_acme/app.rs:283`, the preedit/commit/clear transitions in `host.rs`, and `Host::terminal_key`'s fallback call at `src/desktop_acme/host.rs:850`. No additional confirmed defect was established within that scope. The excluded fallback implementation and server composition-capture logic were not independently reviewed; actual IME, fast-typing, and AutoFocus interaction acceptance remains NOT_RUN.

Fresh validation on the current sources:

- `cargo +1.96.1 clippy --workspace --all-targets -- -D warnings`: PASS.
- `cargo +1.96.1 test --lib desktop_acme`: 146 passed, 0 failed.
- `cargo +1.96.1 test --lib osc52`: 1 passed, 0 failed.
- `cargo +1.96.1 test --lib copy::`: 3 passed, 0 failed.

Full isolated `cargo test`, live GUI/clipboard/IME acceptance, malicious-frame delivery, and slow-client execution were NOT_RUN. The implementer's reported full-suite result was not independently rerun. No new regression tests were added under the read-only restriction.

BLOCK
