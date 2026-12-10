# Stream B2: never write to an ANSI client socket while holding the hub state lock (herdr 48987295)

Read `common.md` first. Same worktree `F:/crewdesk-ws/b`; keep your earlier Copilot changes.
Report: append a section "B2" to `docs/team/herdr-t3code-r2/report-b.md` (with its own report block).

## Confirmed problem (your report-b finding, verified by the supervisor)

`src/server.rs` render loop (~line 431) calls `write_msg(&mut c.sender, ...)` for every attached
ANSI client while holding the shared state lock. A client that stops reading fills the socket
buffer, the write blocks, and the whole hub (PTY readers, other clients, API) stalls. Other
writes under the lock: `src/server/exec/client_cmds.rs:32`, `src/server/pane_io.rs:102`
(OSC 52 forward), `src/server/teardown.rs:111`.

## Required design

- Each ANSI `Client` gets its own writer thread. The hub never performs a blocking socket write
  under the state lock; it only hands bytes to the client's outbox.
- The outbox is bounded. ANSI output is a diff against `Client.frame`, so frames cannot simply be
  dropped: when the previous output has not been taken by the writer yet (client is behind), do
  not render a new diff for that client. Mark it stale instead. When the writer has drained, reset
  that client's frame baseline so the next render produces a full repaint (for example
  `c.frame = Frame::default()` or whatever forces a complete redraw in `render_client`), and
  hand that over. Memory per slow client stays bounded to about one frame plus small control
  messages; the newest screen arrives once the client reads again.
- Control messages (`ServerMsg::Exit`, OSC 52 forwarding) must not be dropped silently and must
  keep their order relative to output. Bound them too (a small cap; on overflow, disconnect that
  client rather than grow without limit).
- A writer error or a disconnected client removes the client just as the current `gone` handling
  does (the writer can flag it; the render loop removes it on its next pass). `Exit` must still be
  delivered before the writer closes the socket when the client is reading.
- Keep the `Client.sender` field type change contained; adapt the four call sites.

## Owned files

`src/server.rs` (render loop and client handoff), `src/server/model.rs` (`Client` struct and a
new small outbox type, only that region: another stream edits `PaneCallbacks`/`Pane` in this
file, so do not touch those), `src/server/conn.rs`, `src/server/exec/client_cmds.rs`,
`src/server/pane_io.rs` (only the OSC 52 forward line), `src/server/teardown.rs`, a new module
for the outbox if you prefer (e.g. `src/server/client_outbox.rs`), and tests.

## Tests

- A client whose writer side never reads (e.g. a `Write` impl that blocks on a channel/condvar
  or a socket pair whose peer is not read): the render loop's per-client handoff returns without
  blocking, memory stays bounded across many renders, and after the client resumes it receives a
  full repaint that reproduces the latest screen.
- A second, healthy client keeps receiving output while the first is stuck.
- `Exit` ordering after output for a reading client.

Run fmt, workspace clippy, and the targeted server tests (`test --locked -p crewdesk --lib server`
or the narrowest filters that cover your changes, plus `tests/` integration files that attach ANSI
clients if any exist; find them with grep for `Attach`).
