# Brief: resize panes in the desktop GUI

Read `AGENTS.md`, then `agents/implementer/AGENTS.md`, then this file. You are the implementer (Sigma with `gpt-6.1-sol` xhigh). Branch `feat/pane-resize` in `D:\CrewDesk`.

In this run you have file tools only, so you cannot build or run anything. The supervisor runs fmt, clippy and tests and sends you errors. Rust 2024, toolchain 1.96.1, no new crates.

## Goal

Let the user change a pane's width and height in the desktop GUI.

Current state: the daemon's layout tree already holds split ratios, and `src/layout.rs` has `resize(target, dir, delta)` (about line 185). The desktop GUI has no draggable divider; it only has layout presets, snap mode and pane swap drag (`src/desktop_acme/drag.rs`).

## Behaviour

1. Mouse: hovering the boundary between two panes shows the left-right or up-down resize cursor. Dragging it moves that boundary live. It must work both with the normal gap between panes and in snap mode, where frames touch: use a hit band of about 4px on each side of the boundary. The band must not steal clicks from pane close buttons, headers or the terminal grid beyond that band.
2. Keyboard: Alt+Shift+Left/Right/Up/Down grows or shrinks the focused pane by a small step. First check `src/desktop_acme/shortcuts.rs` and its "unbound" table for conflicts. If a conflict exists, choose another combination, say which and why, and update HELP and the shortcut tests.
3. Double-click on a boundary resets that split to 50/50.
4. Ratios are held by the daemon and survive restart through the existing persistence. Panes keep the existing minimum size clamp; a drag stops at the limit without jumping.
5. While a pane is zoomed, or a dialog or menu is open, resizing is off.

## Requirements

1. The daemon stays authoritative. Add a typed Grid action through `GuiAction` and `GridAction` (for example resize by pane and direction, or set a split's ratio), handled in `src/server/desktop.rs`, using the existing layout logic. Add a capability name negotiated in hello, like `close_tab`. Against a hub or older daemon without it, the hit band and shortcuts do nothing and no error is shown.
2. Reject stale pane ids and invalid or non-finite values at the daemon. Scope the action to the requesting client's workspace and tab, as `CloseTab` does.
3. Performance: the GUI must never block. Coalesce drag updates to at most about 20 per second and always send the final position on release. Show the drag immediately in the GUI if practical, without waiting for the daemon round trip, otherwise the daemon-driven update is acceptable; say which you chose. No polling or timers when not dragging, so idle CPU stays near 2.6%. Terminal PTY resize follows the existing path; do not flood it.
4. Pointer capture: track the press with the existing `Press` pattern in `host.rs`. Release or focus loss ends the drag cleanly. Do not conflict with title-bar edge resize or the pane header swap drag.
5. New GUI logic goes in new `src/desktop_acme/pane_resize.rs`, written as pure functions where practical: boundary detection from pane rects, hit testing, drag-to-delta conversion, throttling. Keep edits to `host.rs` small. Every new file stays under 800 lines.
6. Do not change TLS, LAN, pairing or storage code. No `unwrap` in production paths.

## Tests

- boundary detection for side-by-side, stacked and nested layouts, in normal and snap mode
- hit band does not cover close buttons or headers
- drag delta conversion, clamping at the minimum size, and final value sent on release
- throttle coalesces updates and never drops the last one
- capability absent: no action sent
- daemon handler: valid resize, stale pane, non-finite value, wrong workspace, zoomed pane
- protocol round trip for the new action
- shortcut mapping and the absence of conflicts
- layout ratio persists through the existing persist path

## Files you own

`src/desktop_acme/pane_resize.rs` (new), `src/desktop_acme/mod.rs`, `src/desktop_acme/host.rs` (small edits), `src/desktop_acme/shortcuts.rs`, `src/desktop_acme/canvas.rs`, `src/desktop_model.rs`, `src/desktop_backend.rs` (mapping and capability arms only), `src/desktop_protocol.rs`, `src/server/desktop.rs`, `src/layout.rs` and `src/server.rs` only if the existing logic needs a small addition. Nothing else. No git commands.

## Report

End with the report block from `AGENTS.md`, list anything you could not determine, and write it to `docs/team/r13-pane-resize/report.md`.
