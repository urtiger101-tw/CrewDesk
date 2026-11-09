Reviewed `fixes-round-1.md`, the refreshed `change.diff`, and the current sources. Four original findings are fixed, one is partially fixed, and one remains open. An additional gesture-ownership gap is recorded below. No production files were changed.

1. **HIGH — [src/server.rs:1323](/D:/CrewDesk/src/server.rs:1323) — Session recency does not establish user focus (round 1 finding 2, partially fixed).**  
   **Verified control flow; live clipboard scenarios inferred, NOT_RUN.** The new gate checks only the active pane and maximum session `last_used`. It does not require a connected viewer or an actually focused window. With one session, its active pane remains authorized after the user Alt-Tabs away or detaches every client. Its subsequent OSC 52 output can still replace the user's clipboard. Native focus loss only updates frontend state at `src/desktop_acme/host.rs:1092`; the daemon gate never receives it. The `osc52=false` opt-out is correctly fixed.

   The new gate also introduces false rejection: two native windows can show different workspaces; switching back to the older window does not update session recency. Clicking its already-active pane does not send `FocusPane`, and native pointer/key delivery updates the viewer's input timestamp rather than the session timestamp (`src/server/desktop.rs:1414`). A legitimate app copy there can therefore be rejected while the other workspace remains most recent.

   **Suggested fix:** authorize application clipboard writes through an attached, currently focused frontend and its displayed pane, using explicit focus gain/loss/disconnect state rather than session recency. Alternatively, deliver native clipboard requests to the frontend and let it enforce its actual focus. Add tests for no viewers, focus loss, and two native windows with different workspaces.

2. **HIGH — [src/server.rs:1310](/D:/CrewDesk/src/server.rs:1310) — Forwarding still performs blocking client I/O under the server mutex (round 1 finding 4, unresolved).**  
   **Verified locking/I/O path; backpressure scenario inferred, NOT_RUN.** The pane reader retains the shared mutex acquired at `src/server.rs:645` while calling `app_clipboard`. Each client's `write_msg` synchronously calls `write_all` and `flush` (`src/proto.rs:78`). A client that stops reading can block a permitted OSC 52 message, preventing other pane readers and control requests from acquiring the mutex. The 1 MiB limit bounds an individual payload, not the blocking duration; repeated smaller writes can also exhaust pipe capacity.

   The existing render loop has the same weakness, as the fixes note acknowledges. This new path nevertheless adds unconditional clipboard messages even when the app changes no rendered screen content, so the existing weakness does not make the new path safe.

   **Suggested fix:** enqueue clipboard output to bounded per-client writers that own their streams, with a slow-client policy, and perform blocking writes outside the shared server mutex. Add a regression using a client that stops consuming output.

3. **MEDIUM — [src/desktop_acme/app.rs:354](/D:/CrewDesk/src/desktop_acme/app.rs:354) — Gesture ownership is preserved only for application-origin drags.**  
   **Verified control flow; interaction inferred, NOT_RUN. Newly identified existing defect, not introduced by the round 1 fixes.** In mode 1002/1003, begin Shift+left-drag locally, move, release Shift, then release the mouse on another cell. `mouse_drag` is `None`, so `app_owns_release` is false; the now-unshifted release falls through to application delivery instead of finalizing the local selection. The app receives an unmatched release, the local selection misses the final release cell, and `selection.dragging` remains true. A local drag begun with reporting disabled has the same gap if the app enables reporting before release. The new tests cover application-origin gestures only.

   **Suggested fix:** retain the press owner for both local and application gestures. Always finalize a local gesture locally regardless of Shift or reporting-mode changes. Add the reverse-transition tests, asserting the final selection cell, `dragging == false`, and no application pointer events.

Disposition of all six round 1 findings:

| Original finding | Current disposition | Verification |
| --- | --- | --- |
| 1 — HIGH, invalid clipboard owner | FIXED in source: `src/clipboard.rs:230` creates a checked message-only HWND, `src/clipboard.rs:250` passes it to OpenClipboard, and close/destroy and HGLOBAL ownership paths are paired. | Source verified. Real clipboard round trip NOT_RUN in this review. |
| 2 — HIGH, background clipboard writes | PARTIALLY FIXED: originating pane is supplied and `src/server.rs:1301` enforces the opt-out, but the recency gate is not actual focus. | Opt-out/background rejection test PASS; remaining issue is finding 1 above. |
| 3 — HIGH, thread flood/order | FIXED in source: `src/clipboard.rs:164` uses one OnceLock-initialized worker, one pending-value slot, serialized writes, and reported initialization failure. | Source verified. Flood/order runtime test NOT_RUN. |
| 4 — HIGH, client writes under lock | OPEN at `src/server.rs:1310`; lower payload size does not resolve blocking. | Source verified; finding 2 above. |
| 5 — MEDIUM, stale application drag | Original scenario FIXED: `src/desktop_acme/app.rs:354` preserves application ownership through release; local presses clear stale application state. | Both new application-origin/lost-release regression tests PASS. The reverse ownership gap is finding 3 above. |
| 6 — LOW, stale hover deduplication | FIXED: application press/release and drag motion refresh the last reported hover cell at `src/desktop_acme/app.rs:399` and `src/desktop_acme/app.rs:440`. | `hover_after_a_drag_reports_a_return_to_the_old_cell` PASS. |

Fresh validation on the current sources:

- `cargo +1.96.1 clippy --workspace --all-targets -- -D warnings`: PASS.
- `cargo +1.96.1 test --lib desktop_acme`: 137 passed, 0 failed.
- `cargo +1.96.1 test --lib osc52`: 2 passed, 0 failed.
- `cargo +1.96.1 test --lib copy::`: 3 passed, 0 failed.

Full `cargo test`, the ignored real-clipboard test, live GUI acceptance, and flood/backpressure execution were NOT_RUN, consistent with the brief. The implementer's reported full-suite and clipboard round-trip results were not independently rerun. This report is the only file created by this review.

BLOCK
