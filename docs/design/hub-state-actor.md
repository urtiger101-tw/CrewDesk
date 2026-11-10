# Hub state: single-owner actor vs targeted fixes

Status: proposal (analysis only). Author role: solution architect. Evidence: static reading of
`src/` on branch `refactor/architecture-p0-p2`. **No runtime timing was taken** (no daemon run, no
profiler); every "blocking" claim below is "the call can block", not "was seen to stall".

## 1. Decision (read this first)

The evidence does **not** justify the actor migration now. It justifies seven small, local fixes
(section 3) plus lock instrumentation to find out whether anything remains. Most lock users already
follow "snapshot under lock, do IO outside, re-lock to apply" (`agent_detection::refresh`,
`server::chrome::Cache`, `worktree::open_workspace`, `api::pane::submit`, `collab::daemon`, the
desktop grid worker in `server::desktop::attach`). The actor would re-solve a problem that is
confined to about six sites, at the cost of rewriting ~50 files that touch the lock. Re-evaluate
only if section 6 triggers fire after the fixes.

## 2. Current state (measured by reading)

Shared state: `server::State` in `Arc<Mutex<State>>` (`server::Shared`), locked via `api::lock`
(`into_inner` on poison, so a panic while locked does not kill the daemon). Up to 50 non-test
files match `lock(` (many are unrelated mutexes); the `State` users are the hub modules below.

Threads that take the hub lock:
- Accept loop in `server::run`: one thread per connection running `handle_conn`
  (`Command::Run`, `List`, `Kill`, `KillServer`, `Api`, `Attach`).
- Render/housekeeping thread in `server::run`: wakes on `notify` or every 500 ms. Holds the lock
  across tick work, autosave, `Hub::invalidate`, then `render_client` + socket write per TUI client.
- One PTY reader thread per pane (`State::spawn_pane_with_shell`): lock per 16 KiB read,
  runs `vt100` parse, query replies, `desktop.pane_changed`, journal, `autofocus_update`.
  After EOF it sleeps `HOST_EXIT_GRACE` *without* the lock, then `pane_host_ended`.
- API handlers (`api::handle`, `workspace`, `worktree`, `collab`, `metadata`, `agent_detection`):
  called on connection threads; waits poll with the lock released.
- Per desktop connection (`server::desktop::attach`): worker, reader and watchdog threads.
  Worker locks for `capture`/`controls`/message handling; socket writes and `Receipt::wait_timeout`
  run after `drop(state)`.
- Per-pane `pane-input` thread (`server::input_writer::QueuedWriter`) owns the PTY writer.

### Blocking work found while the lock is held

| # | Where (symbol) | What can block | When it runs | Severity |
|---|---|---|---|---|
| 1 | `persist::autosave` -> `write_atomic`, called from the render thread in `server::run` | `File::create` + `sync_all` + `rename`; also `remove_state_file` | every 500 ms tick, only when the snapshot JSON changed (serialize + compare run every tick) | High: fsync latency stalls every client |
| 2 | `State::pane_root_exited`, `pane_host_ended`, `reap_host_lost` (`server/host.rs`) via `refreshed` -> `agent_detection::live_tree_with` -> `windows_owned_processes` | Two ToolHelp process snapshots plus `OpenProcess` pin of *every* process on the machine | `reap_host_lost` runs per degraded pane on each tick; `pane_root_exited` per exited child; reader EOF path | High on Windows, degraded states only |
| 3 | `State::pane_exited` -> `host::kill_tree` -> `process_tree::terminate`, then `child.kill()`; `kill_session` also `child.kill()` | process enumeration (same as #2), terminate syscalls | every pane close that has `root_exited`/`host_lost` set | Medium |
| 4 | Render thread: `render_client` then `write_msg(&mut c.sender, ...)` for each TUI client | Blocking local-socket write; no write timeout (grep: none for IPC). One stalled terminal stops all rendering and all lock users | every dirty frame | High (latent): `State::app_clipboard` doc already admits "client writes run under this lock" |
| 5 | `State::spawn_pane_with_shell` (reached from `Command::Run`, API split/workspace create, GUI `Core` controls, `persist::restore_on_start`) | `openpty`, `is_dir`, `canonicalize`, `pane_utf8::resolve_shell`, `spawn_command` (process creation), `process_tree::capture`, 3-4 `log!` calls (each opens the log file) | per pane create; restore holds one guard across N spawns | Medium: tens of ms each on Windows |
| 6 | `handle_conn` arms `Command::Run`, `Kill`, `KillServer`, `Attach` error path: `st` guard still alive during `write_msg(&mut w, ..)` | write to the CLI socket; `KillServer` also `persist::clear()` (intentional, "so the render tick cannot autosave it back") | per CLI command | Low-Medium |
| 7 | `State::reload_config` (via `exec_global` `SourceFile`, GUI `Cmd::SourceFile`) | `Config::load_from`, `exists`, `fs::read_to_string` | rare | Low |
| 8 | `log!` macro (`lib.rs`) opens + appends the log file per call; used under lock in `spawn_pane_with_shell`, `pane_host_ended`, `pane_root_exited`, `pane_exited`, reader "answering queries" | file open per call | frequent in the spawn/exit paths | Low each |

Searched and found **none** for: `thread::sleep` while locked (all sleeps in `api::pane::*`,
`api::agent`, `events` sit between lock scopes); PTY writes (`QueuedWriter::write_all` only
enqueues; `Receipt::wait_timeout` is always after unlock: `api::pane::submit`, `desktop::attach`);
network IO (`net::server` and `desktop_backend` use their own mutexes, not the hub's; not audited
in depth); git / child processes (`chrome::Cache` uses a worker thread; `worktree` runs git before
entering workspace handlers). `capture` in `server::desktop` clones screens under lock: CPU only,
cost unmeasured.

## 3. Targeted fixes (recommended next step), each independently shippable

0. **Instrument first.** `api::lock` returns a guard wrapper (`#[track_caller]`) that records wait
   and hold time; `log!` any hold > 50 ms with the caller and a counter in `diagnostics`. No
   behavior change. Gives the missing measurements and a regression guard.
1. **Autosave off the lock** (#1): under lock produce the JSON string and compare to `last`; hand
   it to a `persist-writer` thread (latest-wins slot). `KillServer` sets a cleared generation the
   writer checks, keeping the existing no-resurrection guarantee.
2. **Process probes in three phases** (#2, #3): copy `(root_identity, known)` under lock, run
   `live_tree_with` / `terminate` unlocked, re-lock and apply only if the pane's identity is
   unchanged. This is exactly the shape of `agent_detection::refresh`. `pane_exited` already owns
   the removed `Pane`; push it to `State::pending_cleanup` and let the render thread drain it
   after unlock (kill_tree + `child.kill()`).
3. **Per-client writer queue for TUI clients** (#4): `render_client` under lock yields `Vec<u8>`;
   a bounded per-client writer thread (as in `desktop::Connection`, with a write deadline) sends
   it; on a full queue mark the client for a full redraw and drop the frame.
4. **`drop(st)` before `write_msg`** in `handle_conn` (#6), keeping `persist::clear()` under lock.
5. **Read and parse config before locking** (#7): handlers call `Config::load_from` first and pass
   the result to `State`.
6. **Cheap logger** (#8): `OnceLock<Mutex<File>>` or a channel to a log thread.
7. **Two-phase spawn** (#5): prepare under lock (id, cfg snapshot, `removing_worktrees` check),
   spawn unlocked, insert under lock. Highest risk: the worktree-removal reservation must be
   re-checked at insert and the id must not be reused. Do it last, and only if #0 shows spawn
   dominating hold time.

Rough size: fixes 1-6 are each under ~100 changed lines; none changes a public type or protocol.

## 4. If the actor is still wanted: API and stages

Principle: an actor serializes access but does **not** remove blocking. A command that does
file IO or spawns a process still stalls the owner thread, so section 3's "effect" separation is
a prerequisite, not an alternative. Design:

```rust
pub struct HubHandle { tx: mpsc::SyncSender<Envelope> }          // clonable, replaces Shared
struct Envelope { cmd: HubCmd, reply: Option<mpsc::SyncSender<HubReply>> }
enum HubCmd { Pty(PtyEvent), Client(ClientEvent), Api(Request), Desktop(GridMsg),
              Tick, Query(Box<dyn FnOnce(&State) -> Reply + Send>), Effect(EffectDone) }
enum Effect { SpawnPty(SpawnSpec), WriteClient(ClientId, Vec<u8>), SaveSnapshot(String),
              ProbeTree(PaneId, Identity), KillTree(Pane) }       // run on workers, return EffectDone
impl HubHandle { fn call<R>(&self, f: impl FnOnce(&mut State) -> R + Send) -> Result<R, HubGone>; }
```

Stages (each ships and passes CI alone):
- A0: all of section 3 (prerequisite; also correct without an actor).
- A1: add `HubHandle::call` backed by the existing mutex (same behavior). Convert `api::lock`
  callers module by module to `call`; closures must not block. No threads change.
- A2: move `State` into an owner thread; `call` becomes a channel round trip. `test_state()`
  stays; tests use a synchronous `HubHandle::inline`.
- A3: replace closures on hot paths with typed commands (`Pty`, `Tick`, `Desktop`) and add
  per-command timing.
- A4: optional: shard `Pane` parsers out of the owner (see section 5).

## 5. Render notification and PTY output

- `State::notify` (mpsc) becomes the actor's mailbox: the loop is `recv_timeout(500 ms)`, same
  cadence as `server::run` today. `Hub::invalidate` and `Wake::Dirty` for desktop workers stay
  as atomics, so desktop workers wake without a round trip.
- PTY reader threads send `Pty(Output{id, bytes})`. To avoid unbounded queues, readers append to
  a per-pane `Mutex<Vec<u8>>` and send one message only when an `AtomicBool queued` flips, so at
  most one message per pane is in flight and output coalesces under load. Query replies
  (`keys::query_replies`) go through the same `QueuedWriter`, as now.
- Cheaper alternative to A2-A3 for PTY cost: keep `vt100` parsing in the reader thread behind a
  per-pane lock and let the hub read a published `Arc<Screen>`; this removes the biggest CPU
  consumer from the hub lock without an actor.
- TUI frames: owner builds bytes, `Effect::WriteClient` sends them (fix 3 above).

## 6. Risks and triggers

- Rewrite volume: up to ~50 files (339 `lock(` hits, tests included), while `server.rs` and `server/desktop.rs`
  (2.4k and 5.8k lines) are being split: guaranteed merge conflicts; schedule after the split.
- Failure model: today `api::lock` recovers from poison and the daemon lives on. An actor panic
  kills the hub unless every command runs under `catch_unwind` and state invariants are rechecked.
- Latency: synchronous APIs (`submit`, `wait`, `events`) add a channel round trip and become
  head-of-line blocked behind any slow command; priority lanes would be needed.
- Races: two-phase effects (prepare/apply) mean a pane can vanish in between; every apply step
  needs an identity check. This risk is shared with section 3, not extra.
- Tests: many tests lock `State` directly; they need `inline` mode or rewrites.
- Triggers to revisit: after fixes 0-6, instrumentation still shows holds > 50 ms from sites
  other than CPU rendering; a lock-ordering deadlock appears; or a feature needs hub state from
  async code that cannot block on a mutex. Absent these, keep the mutex.

## 7. Rollback

Every section 3 fix is a self-contained commit that can be reverted alone. Stage A1 keeps the
mutex, so reverting any later stage returns to a known-good state; no protocol or on-disk format
changes in any stage.
