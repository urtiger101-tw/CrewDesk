# Round 2 fixes and new scope (review round 3)

## Redesign for round 2 findings 1 and 2: the daemon never writes the system clipboard

- `State::app_clipboard(pane, text)` in `src/server.rs` does no I/O:
  - It returns early when `osc52 = false`.
  - Terminal clients: the text is queued only for clients whose session's active pane is this pane (`Client::pending_clipboard`), and it is sent as OSC 52 inside that client's next render frame, on the existing write. So there is no new write site, and the outer terminal applies its own focus policy.
  - Desktop clients: `Hub::app_clipboard` (in `src/server/desktop.rs`) does `try_send(Wake::Clipboard)` to clients of that workspace that enabled the new `clipboard` capability. Each client's own worker writes `GridServerMessage::Clipboard` outside the state lock. A full queue or an oversized copy is dropped.
- GUI (`src/desktop_acme/app.rs::take_app_clipboard`): the copy is written only while the window has focus and the pane is laid out in the active tab. Otherwise it is dropped, never deferred, and `seq` ensures each copy is handled once.
- The daemon clipboard writer and worker in `src/clipboard.rs` were removed. The backup patch is `clipboard-daemon-writer.patch`.

## Round 2 finding 3: local gesture ownership

- `local_drag` records a local left press. Its release always finishes locally, even if Shift was released or the app turned on mouse reporting.
- An app press clears `local_drag`.
- Tests: `a_local_drag_finishes_locally_after_shift_is_released`, `a_local_drag_stays_local_when_the_app_turns_on_mouse_mode`.

## New scope: snap (magnetic) pane mode (owner request: no empty strip between panes)

- `geometry::snap_boxes` grows each pane box right and down to its nearest neighbour's box, or to the pane-area edge (minus GAP/2). Boxes never move or shrink.
- Cell grids, and so the PTY sizes, are unchanged.
- `view::panes(.., snap)`: snapped frames are drawn square (radius 0), and the glow has no extra radius.
- Sidebar layout row: a 4th button `◫` toggles snap (`ButtonKind::IconOn` while on). It is persisted in `desktop-prefs.json` as `snap`, default on.

## New scope: input integration requested by the Antigravity agent (pane p2)

- `App::composition(active)` sends `GuiAction::Composition`. Host calls it when the IME preedit opens or closes, on commit, and in `clear_preedit`.
- `Host::terminal_key` uses `input::fallback_text(text, character | " " for Space without preedit, shift)` to recover characters that winit dropped (`text: None`).

## Not yours to review

The Antigravity agent owns the other changes in `src/server/desktop.rs` (validate_input_target, composition capture), `src/desktop_acme/input.rs`, `paint.rs` and `grid.rs`. Review only the four clipboard hunks in desktop.rs:
- CAPABILITIES `"clipboard"`;
- `Wake::Clipboard`;
- `Hub::app_clipboard`;
- the worker's `Wake::Clipboard` arm.

## Verification

- `cargo fmt --all --check`: clean.
- Isolated CI-equivalent full `cargo test`: 981 passed, 0 failed, 4 ignored, and all 25 result groups ok.
- clippy `-D warnings`: clean except one `nonminimal_bool` in the Antigravity agent's `paint.rs:207`, which was reported to it.
