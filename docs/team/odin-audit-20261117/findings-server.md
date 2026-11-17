The harness blocked writing `docs/team/odin-audit-20261117/findings-server.md` ("subagents should return findings as text"), so no report file exists. The full report in the brief's format is below the list; it needs to be saved to that path.

**Findings**
- **SRV-1, P1:** `src/server/spawn.rs:310-312` (with `desktop.rs:209/290`, `attach.rs:153`). OSC 52 app copies to desktop clients are almost always dropped. The Dirty wake fills the capacity-1 channel, so the clipboard `try_send` that follows fails. **Verified** by a scratch test with the real channel capacity, which passed.
- **SRV-2, P1:** `src/server.rs:414-427` (also `pane_io.rs:94-96`, `teardown.rs:97`). The render tick does blocking pipe writes to terminal clients while holding the global State lock. One stalled terminal freezes the whole hub. Inferred.
- **SRV-3, P1:** `src/server/input_writer.rs:267-273`. One 2-second timeout on an active input write permanently closes the pane's input queue. All later desktop, terminal and API input fails, and the terminal path fails silently. **Verified** by the existing test `active_timeout_closes_queue_and_shutdown_does_not_replay`.
- **SRV-4, P1:** `src/server/teardown.rs:113-121`. `kill_session` skips the process-tree cleanup that `pane_exited` does. Processes left running in panes whose shell or console host already exited leak on kill-session, server stop, QuitAll and Hub restart. Inferred.
- **SRV-5, P2:** `src/server/conn.rs:204-205`, `src/input/mod.rs:51-52`. Terminal attach and resize sizes have no upper bound. vt100 allocates the full grid at once, so a 65535x65535 hello can crash the daemon out of memory. The LAN ingress forwards these hellos unchanged. Inferred, not run.
- **SRV-6, P2:** `src/server/desktop/resume.rs:51-53, 68`. Resume receipts are never evicted and are capped at 256, failed attempts included. After that, Resume fails until the hub restarts. Verified by reading.
- **SRV-7, P2:** `src/desktop_backend/reader.rs:31-40`. The snapshot ACK shares the 128-slot input queue and is sent with `try_send`; a full queue drops the connection. The server's 2-second submit waits count against its 10-second ACK deadline. Inferred.
- **SRV-8, P3:** `src/desktop_backend.rs:662-671`. The Detach that `Backend::drop` queues is never written. The writer sees `closed` and exits first. Verified by reading.

**Odin:** `find_referencing_symbols` and `call_hierarchy` returned empty results (`index_complete_proven: false`), so they are not evidence. I traced call sites with `rg` instead.

**Scratch test:** it lives in a repo copy at `F:\CrewDesk\target\audit-server\repo` and was run with `cargo test --lib audit_clipboard`. No repo files were edited.

---

# Findings — server area (auditor: Opus 5.5, read-only)

Scope: `src/server.rs`, `src/server/**`, `src/desktop_backend*`, `src/desktop_lifecycle.rs`, `src/desktop_hubs*`, `src/desktop_model.rs`, `src/events.rs`, `src/bridge.rs`.
Focus: concurrency, locking, ordering, framing, leaks, panics on untrusted input. Line numbers are against the working tree of 2026-11-17 (HEAD f9c761f).

## Odin calls made
| Call | Result |
|---|---|
| `project_analysis {}` | OK. `backends_started: false`, rust backend probe NOT_RUN at that point |
| `get_symbols_overview src/server/input_writer.rs` | OK (LSP backend), symbol list returned |
| `find_symbol wait_timeout` (input_writer.rs) | OK: `impl Receipt/wait_timeout` at lines 256-282 |
| `find_referencing_symbols` with `Hub/app_clipboard`, `Receipt/wait_timeout` | BACKEND_ERROR "found 0" (the name path needs the `impl X/` prefix) |
| `find_referencing_symbols` with `impl Receipt/wait_timeout`, `impl Hub/app_clipboard`, `impl State/write_pane`, `impl State/kill_session` | Returned `locations: []` for all of them. The index looked incomplete, so these results are not evidence. I used `rg` for the call sites instead (listed per finding) |
| `call_hierarchy incoming` on `teardown.rs:102 kill_session` and `desktop.rs:272 app_clipboard` | `result: []`, `index_complete_proven: false`. Not evidence, same reason as above |
| `get_diagnostics_for_file src/desktop_backend.rs` | clean (0 errors and 0 warnings) |
| `get_schemas call_hierarchy` | OK |

Scratch harness: a copy of the repo at `target/audit-server/repo` (built with the shared `target/`), with one test appended to the copy's `src/server/desktop/tests.rs`. I ran it with `cargo +1.96.1-x86_64-pc-windows-msvc test --lib audit_clipboard`, and it **passed**, which confirms SRV-1. No repo file was edited.

## SRV-1 — P1 — OSC 52 app copies are almost never delivered to desktop clients
- **Where:** `src/server/spawn.rs:310-312`, `src/server/desktop.rs:209` and `:290`, `src/server/desktop/attach.rs:153`
- **Defect:** Each native client's wake channel is `mpsc::sync_channel(1)`. The pane reader calls `desktop.pane_changed()` (which reaches `invalidate()` and does `try_send(Wake::Dirty)`) and then, under the same State lock, `app_clipboard()` (which does `try_send(Wake::Clipboard)`). The Dirty wake fills the only slot, so the clipboard `try_send` fails and the copy is silently dropped (`app_clipboard` returns 0).
- **Scenario:** A TUI in a pane (vim, lazygit, an agent's mouse selection) emits `ESC ] 52 ; c ; … BEL`. That chunk always reaches `pane_changed` first, so the copy only gets through if the attach worker happens to dequeue Dirty in the few nanoseconds between the two `try_send`s. When the worker is busy (a frame is pending, or an older Dirty is already queued), the copy is always lost. The user sees no clipboard update.
- **Evidence:** A scratch test with the real capacity. It runs `hub.pane_changed(1,(24,80),false,false)` and then `hub.app_clipboard(1,1,"copied")`; the call returns 0, the receiver holds only `Wake::Dirty`, and no Clipboard is queued. The existing test (`desktop/tests.rs:2945`) builds the channel with `sync_channel(4)`, which hides the problem.
- **Status:** verified (test).
- **Minimal fix:** Don't share the capacity-1 slot. Store the copy in the `Subscription` (for example `pending_clipboard: Option<GridClipboard>`, latest wins), then `try_send(Wake::Dirty)` as the doorbell, and have the worker take the pending copy at the top of its loop. Another option is to call `app_clipboard` before `pane_changed` and raise the capacity to 2; this is weaker because a queued Dirty still blocks it.

## SRV-2 — P1 — The render tick writes to ANSI clients while holding the global State lock
- **Where:** `src/server.rs:414-427`. The same pattern is in `pane_io.rs:94-96` (`set_clipboard`) and `teardown.rs:97` (`drop_clients_of`).
- **Defect:** `write_msg(&mut c.sender, ServerMsg::Output(out))` is a blocking named-pipe write, and it runs inside `let mut st = lock(&sh)`. If one TUI client stops reading, the pipe buffer fills and the write blocks with the lock held.
- **Scenario:** A user starts a mouse selection in a classic conhost window with QuickEdit (this pauses console output), or suspends or freezes the terminal hosting `crewdesk attach`. The client's stdout write blocks, so it stops draining the pipe. The daemon's render tick then blocks in `write_msg` while holding State. As a result:
  - every pane reader (`spawn.rs:286`) blocks on the lock, so no PTY output is drained and children block on stdout;
  - every native desktop worker (`capture`, `action`) blocks;
  - every API call blocks.

  The whole hub freezes until that one terminal resumes. The code already admits this: `pane_io.rs:74-75` says "their writes run under this lock, so that needs a per-client writer first".
- **Evidence:** `server.rs:414-423` (the `std::mem::take(&mut st.clients)` loop runs with `st` still held).
- **Status:** inferred. The blocking-under-lock part is directly readable in the code; I did not reproduce the QuickEdit freeze.
- **Minimal fix:** Give each ANSI client a bounded writer queue (a thread plus `sync_channel`, similar to the native `Connection`). Render under the lock, `try_send` the bytes, and on Full mark the client for a full redraw or drop it. Keep the deliberate "reply under lock" in `conn_kill`/`conn_run`; that one is a single-socket reply.

## SRV-3 — P1 — A single 2-second input stall permanently disables a pane's input
- **Where:** `src/server/input_writer.rs:267-273`, reached from `src/server/desktop/action/input.rs:144` and `src/api/pane/submit.rs:373/437/499/542`
- **Defect:** `Receipt::wait_timeout` sets `pending.closed = true` when the timed-out job is the *active* write. Nothing recreates the writer (`QueuedWriter::new` is only called at `spawn.rs:154`), so every later `submit` returns BrokenPipe for the rest of the pane's life. The TUI path (`pane_io.rs:16`, `let _ = p.writer.write_all`) swallows that error, so keystrokes vanish without any message.
- **Scenario:** The user pastes a large block (bigger than the PTY input buffer) into a pane whose foreground program isn't reading stdin at that moment (a long build, `sleep`, a hung REPL). The desktop paste waits 2 s, times out, and closes the queue. After the program resumes, the pane still shows output, but neither the desktop, the TUI nor the API can type into it again. The only way out is to close the pane.
- **Evidence:** The existing test `input_writer.rs:416 active_timeout_closes_queue_and_shutdown_does_not_replay` asserts that a later `submit(b"third")` fails with BrokenPipe. `rg QueuedWriter::new src` shows no runtime re-creation.
- **Status:** verified for the permanent closure (existing test). The trigger scenario is inferred.
- **Minimal fix:** On an active-write timeout, fail the *queued* jobs (so no reordering can happen) but don't latch `closed`. Alternatively, let a later submit reopen the queue once the worker reports that the cancelled write returned. At minimum, log or surface "pane input disabled" instead of failing silently.

## SRV-4 — P1 — `kill_session` skips the verified process-tree cleanup that `pane_exited` does
- **Where:** `src/server/teardown.rs:113-121` compared with `teardown.rs:14-22`
- **Defect:** `pane_exited` calls `host::kill_tree(&p)` before `p.child.kill()`, which terminates the survivors of panes in the `host_lost` or `root_exited` state. `kill_session` only calls `p.child.kill()`. For those panes the root has already exited, so that call does nothing.
- **Scenario:** A pane's conhost crashes, or its shell exits while `codex.exe`/`node.exe` keep running under it. The pane then shows the host-lost banner, which exists precisely so that closing it ends the survivors. If the user closes the *workspace* instead of the pane (`kill-session`, `workspace close`, `server stop`, Hub restart, desktop QuitAll), `kill_session` runs instead. The survivors are orphaned, and with stop/QuitAll the daemon then `exit(0)`s, which loses track of them for good.
- **Evidence:** `rg "kill_tree\(" src/server` finds only the call at `teardown.rs:14`. Callers of `kill_session`: `conn.rs:265/283/313`, `desktop/attach.rs:14`, `exec.rs:73`, `exec/session_cmds.rs:75/103`, `workspace.rs:699`, `metadata/display.rs:432/477`, `api/pane/layout.rs:418`.
- **Status:** inferred (code path; not run with real processes).
- **Minimal fix:** In `kill_session`, call the same `host::kill_tree(&p)` and record the same `pane.cleanup_failed` event before `p.child.kill()`. Better still, factor out one `fn teardown_pane(&mut self, pid, p)` that both paths use.

## SRV-5 — P2 — ANSI attach/resize geometry has no upper bound, so vt100 allocates eagerly and the daemon can be OOM-aborted
- **Where:** `src/server/conn.rs:204-205`, `src/input/mod.rs:51-52`. Contrast `desktop.rs:473-478`, where the native path clamps to `GridLimits` (512x256).
- **Defect:** `s.cols = cols.max(10); s.rows = rows.max(3)` accepts u16 values up to 65535. `relayout` then calls `set_size`. vt100 allocates all of it at once (`vendor/vt100/src/grid.rs:93-97`, `row.rs:18`), and with reflow it does this for every scrollback row too.
- **Scenario:** Any client on the socket sends `Hello(Attach{cols:65535, rows:65535})` or `Event::Resize(65535,65535)`. The daemon tries to allocate billions of cells, and the allocation failure aborts the process, taking down every session and pane. The LAN ingress (`src/net/server/ingress.rs:103-105`) forwards non-grid hellos to the local socket unchanged, so a paired LAN peer can do this too.
- **Evidence:** the code quoted above. I did not run it, to avoid exhausting memory on the shared machine.
- **Status:** inferred.
- **Minimal fix:** Clamp to a sane maximum (for example `GridLimits::default().max_cols/max_rows`, or a dedicated ANSI cap such as 1000x500) in both places: `cols.clamp(10, MAX)`. Consider also having the LAN ingress reject non-grid hellos.

## SRV-6 — P2 — Resume receipts are never evicted, so after 256 activations Resume fails until the daemon restarts
- **Where:** `src/server/desktop/resume.rs:51-53` and `:68` (`RESUME_RECEIPTS = 256`, `desktop.rs:60`)
- **Defect:** Every Resume reserves a nonce entry *before* the outcome is known, including attempts that then fail with `ResumeUnavailable` or `StaleTarget`. By design nothing is evicted during the daemon epoch, and once the map holds 256 entries every new Resume returns `LimitExceeded`. The client makes a fresh nonce per request (`send.rs:379`), so even a retry takes a new slot.
- **Scenario:** A long-lived hub (days of uptime) with heavy use of the conversation list: 256 resumes, plus any failed ones. After that, "Resume conversation" always shows "Desktop action rejected", and the only remedy is a Hub restart.
- **Evidence:** the code quoted above (verified by reading).
- **Status:** verified (by reading).
- **Minimal fix:** Evict receipts whose `reply` is `Some` and that are older than a TTL (they exist to catch duplicate deliveries within a reconnect window), or switch to a bounded LRU over only the completed receipts. Keep the in-flight reservations (`reply: None`) unevictable.

## SRV-7 — P2 — The client's snapshot ACK is `try_send`'d onto the same 128-slot queue as user input, and a full queue drops the connection
- **Where:** `src/desktop_backend/reader.rs:31-40` and `:73-77`, `src/desktop_backend.rs:18` and `:640-645`. On the server side, `src/server/desktop/action/input.rs:144` and `attach.rs:336-345`.
- **Defect:** `publish_snapshot` returns false, which tears down the connection, when `outgoing.try_send(Ack)` fails. That queue is shared with every key, pointer and paste. The server attach worker handles messages one at a time and can sit up to 2 s in `submit`'s `receipt.wait_timeout` per input. Meanwhile its reader thread blocks on the capacity-1 wake channel, the client writer blocks on the pipe, and the 128-slot client queue fills. The server's 10 s ACK deadline also keeps running during those waits.
- **Scenario:** The pane writer is stalled (see SRV-3, or a slow ConPTY) and the user holds a key with auto-repeat. Within a few seconds more than 128 actions are queued. The next snapshot's ACK fails, the reader breaks, and the GUI shows "Private desktop connection unavailable". The server side can also close after 10 s even though the ACK sits in its channel.
- **Status:** inferred.
- **Minimal fix:** Send control messages (Ack, Resync, Detach) through a separate small channel, or a reserved slot that the writer drains first. Never treat a full input queue as a fatal ACK failure. On the server, don't count time spent in `submit` waits against the ACK deadline, for example by moving the 2 s receipt wait off the worker or re-arming after it.

## SRV-8 — P3 — `Backend::drop` queues a Detach that is never written
- **Where:** `src/desktop_backend.rs:662-671` compared with `:474-481`
- **Defect:** Under the Shared lock, Drop does `try_send(Detach)` and then sets `closed = true`. When the writer dequeues the message it locks Shared, sees `closed` and `break`s before writing. So the graceful Detach is dead code, and the server only ever sees a cancelled or broken pipe.
- **Scenario:** Every window close and every hub restart (`desktop_hubs.rs:220` replaces the backend). The effect is benign today (the server treats EOF like Detach), but the intended orderly detach never happens and the code misleads readers.
- **Status:** verified (by reading; the ordering is enforced by the lock).
- **Minimal fix:** Let the writer write a Detach even when `closed` is set (for example `if closed && !matches!(message, Message::Detach{request_id} if request_id != 0) { break }`), or remove the send.

## Refactor / optimisation opportunities (clear payoff only)
1. **Per-client ANSI writer (fixes SRV-2).** Mirror the native `Connection` worker model: render under the lock, enqueue the bytes, write outside the lock. This removes the only remaining global-lock-across-I/O path and would also let OSC 52 be forwarded to terminals (the `pane_io.rs:74` TODO).
2. **Split the native wake channel into a doorbell plus mailbox (fixes SRV-1).** Keep `dirty: AtomicBool` and add `clipboard: Mutex<Option<GridClipboard>>` on the subscription, with `sync_channel(1)` used only as a doorbell. Then no producer can lose data to a full slot.
3. **Single pane-teardown helper (fixes SRV-4).** `pane_exited` and `kill_session` copy the same five steps (subagents, image_previews, desktop, events, kill); only one copy calls `kill_tree`. One `teardown_pane` prevents them drifting apart.
4. **`events.wait` polls the global lock every 25 ms per waiter** (`events.rs:189-196`). With up to 16 bridge waiters plus CLI waiters, that is up to about 640 lock acquisitions per second on the lock that pane readers need. A `Condvar` (or a generation counter in an `Arc<(Mutex<u64>,Condvar)>` bumped by `Journal::record`) would make waits free. This is a perf improvement, not a correctness issue.

## Checked and found OK (no finding)
- `bridge.rs` framing: the oversized-line loop drains to the newline without buffering, EOF ends cleanly, and the pending counter is decremented after `catch_unwind`.
- `events.rs`: cursor, loss detection and limit bounds are correct; there is an explicit epoch and future-cursor rejection.
- `InputSequence::accept` is monotonic (gaps are allowed), so a client-side seq consumed by a failed `try_send` is harmless.
- `conn.rs` `kill`/`run`/`stop` intentionally reply under the lock before exit; this is covered by tests.
- `desktop_lifecycle.rs` mutex/event handshake, and the bounded `restart.rs` probe timeouts.