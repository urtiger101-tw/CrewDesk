# Round 3 fixes (review round 4)

1. HIGH: terminal forwarding under the lock is removed.
   - `State::app_clipboard` no longer forwards OSC 52 to terminal clients at all. The `Client::pending_clipboard` field and the render-loop prepend are deleted, so the render loop is byte-for-byte the original code.
   - App copies now reach only desktop clients, through `Hub::app_clipboard` and each client's own worker.
   - The function also requires the copying pane to be the active pane of its window, and `osc52 = false` disables it.
   - Before this change, app OSC 52 was dropped for every frontend, so terminal clients keep their previous behaviour.
   - Recorded as follow-up: a bounded per-client writer, before terminal forwarding can come back.
   - Test: `app_clipboard_never_reaches_terminal_clients_or_background_panes`.
2. HIGH: the size estimate is replaced by an exact check.
   - New `desktop_protocol::fits_frame` measures with the same `LimitedWriter` and the same `frame_bytes.min(MAX_FRAME_BYTES)` cap that `write_frame` uses.
   - `Hub::app_clipboard` drops any copy that does not fit a client's limit, so the worker never gets a frame it cannot write.
   - Test `fits_frame_measures_json_escaping_exactly` covers your 200 000 × U+0001 case.
3. MEDIUM: snap layout is rewritten on shared boundaries.
   - `geometry::snap_boxes(rects, cell, area)` gives every distinct first column/row one pixel position: `c*cell + rank(c)*(PAD+GAP) + GAP/2`. Each pane ends at the next boundary at or after its last cell, or at the area edge.
   - Each boundary adds one frame reserve, so every pane keeps room for its full grid.
   - In snap mode, `view::viewport` and `App::refit` reserve `geometry::snap_stack`, one frame per boundary, instead of `deepest`. Toggling snap refits, which may change the PTY grid by a cell or two. Grids always equal the daemon layout.
   - Tests:
     - `assert_tiles` samples every 3 px of the area and requires each point to be covered by exactly one frame: no gap and no overlap.
     - It runs on side-by-side, three-tile, and your staggered four-pane case.
     - It also checks that the grid fits and that every frame stays inside the area.
     - `snap_reserves_one_frame_per_shared_boundary` covers the reserve.

Verification:
- `cargo fmt --all --check`: clean.
- clippy `-D warnings`: clean.
- Isolated CI-equivalent full test: 984 passed, 0 failed, 4 ignored, and all 25 groups ok.
