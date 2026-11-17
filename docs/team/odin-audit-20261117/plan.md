# Odin audit 2026-11-17 — fix plan (adviser triage)

I checked the findings by reading the cited lines and tracing callers and tests with `rg`. I made no Odin calls, so nothing below is an Odin result. I ran no tests; "confirmed" means the defect is visible in the code as written. Line numbers refer to the current working tree.

Lib crate is `crew` (root package, no `[lib] name` override; there is also a bin named `crew`, so always pass `--lib`). Workspace crates are `crewdesk-sessions` and `crewdesk-proto`.

Test command prefix used below:
`T = cargo +1.96.1-x86_64-pc-windows-msvc test`

## 1. Triage

### Rejected (not bugs, or intended and tested)

| ID | Verdict | Why |
|---|---|---|
| PLATFORM-2 | Reject | The 4-attempt budget is intended. `net/pairing.rs` tests `each_failed_attempt_decrements_and_correct_fifth_attempt_is_rejected` and `..._can_pair_on_fourth_try` assert exactly this. Code burning by an allowed peer is inherent to any attempt budget. |
| SESS-2 (as written) | Reject the broad fix | "Malformed file is non-resumable, entries = []" is a documented contract (`tests/fixtures/cases.json` `claude_malformed_json` / `codex_malformed_rollout`, fixtures README "Finding F2"). Only a narrow variant is accepted: a torn, unterminated final record (see WP-5). |
| SRV-6 | Reject as a bug; owner decision | "Never evict a nonce during this daemon epoch: eviction could replay a spawn" is an explicit invariant (`server/desktop.rs:195`, `resume.rs:66`). The 256 cap is a real limit, but lifting it is a policy change. |
| AUT-3 | Downgrade P1 to P3, defer | An undelivered offer stays in `state.undelivered()` and is retried on the next tick. The only defect is that the send error is not logged. |
| API-5 | Defer, fix as proposed is unsafe | `simple()` uses a read error as its normal end-of-reply signal. A closed named pipe may surface as `BrokenPipe` rather than EOF (I did not verify what `interprocess` returns), so filtering by error kind risks failing every one-shot command. A correct fix needs an end-of-reply marker, which is a wire change. |

### Severity corrections (still in the fix set unless noted)

- **GUI-2**: P1 to P2. Confirmed: acme-platform maps `LineDelta(y)` to `y * 32` px, and each event scrolls a fixed 3 lines whatever its size.
- **AUT-1**: P1 to P2 (false rejection, no data loss).
- **AUT-4**: P1 to P2. The `None` on mixed kinds is deliberate and tested; the side effect (`parent_ended` flipping Claude subagent views when Claude launches codex) is the bug. The fix changes one explicit test expectation, so the supervisor may veto it.
- **SESS-3**: stays P1. The module header says active WAL is unsupported by design; the bug is opening the database at all, which writes `-wal`/`-shm` into the agent's data directory.
- **SRV-7**: P2 to P3, deferred. A full 128-slot queue already means the writer is stalled.

### Confirmed and in the fix set

- **P1**: API-1, API-2, SRV-1, SRV-3, SRV-4, SESS-1, SESS-3, SESS-5, GUI-1.
- **P2/P3**: SRV-5, API-6, API-10, SESS-2 (narrow), SESS-4, SESS-6, SESS-7, SESS-8, GUI-2, GUI-3, GUI-6, GUI-7, AUT-1, AUT-2, AUT-4, AUT-7, AUT-9, AUT-11, PLATFORM-3, PLATFORM-4, PLATFORM-14 (non-finite numbers only).

### Deferred

| ID | Reason |
|---|---|
| SRV-2 (P1, confirmed at `server.rs:414-427`, `pane_io.rs:94`, `teardown.rs:97`) | Needs a per-client writer thread and queue. Too large for this round; top candidate for the next one. |
| PLATFORM-1 (P1) | Pairing flow rework (confirm the fingerprint before opening the pairing connection). It touches `setup::join`, which I did not read, so I am not offering a small version. |
| API-3, API-8, API-9 | Need disconnect plumbing into wait loops, or changes to the 1,600-line submit state machine. |
| API-7 | `sent:true` semantics change across three API handlers. Do it together with SRV-2. |
| API-4, API-11, SRV-8, GUI-8, GUI-10, GUI-11, AUT-12, PLATFORM-11, PLATFORM-12, PLATFORM-13 | P3, low payoff or not unit-testable. |
| GUI-4, PLATFORM-7 | Moving clipboard reads off the UI thread, and retry/timeouts, is a design change. |
| GUI-5 | Policy: the server already caps OSC 52 by frame size, and the client gates on focus and visibility. |
| GUI-9 | Needs a grapheme dependency in the root crate. |
| AUT-5 | Changing the hook command changes the Codex trust hash; only reachable with exotic install paths. |
| AUT-6 | The lock message says a stale lock "requires inspection", so this is deliberate. A liveness check needs PID-reuse handling. |
| AUT-8 | Line-safe chunking needs a partial-line hold plus a stale-tail flush timer; cosmetic. |
| AUT-10 | Retry policy design. |
| PLATFORM-5 | The fail-closed "existing files preserved" behaviour is deliberate; regenerating could silently break existing pairings. Owner decision. |
| PLATFORM-6 | Needs per-pane parser state for split CSI sequences. |
| PLATFORM-8, PLATFORM-9, PLATFORM-10 | Platform behaviour changes that are not unit-testable here. |
| PLATFORM-14 (rest) | Relay accept loop, `--max-conns` bound, log rate limiting: untestable or policy. |
| events.rs condvar, orchestrator.rs:499 sender | Not checked this round. |

## 2. Rules for every implementer

- Edit only the files your package lists. If a fix seems to need another file, stop and report.
- Shared working tree, no git state changes. Never touch `AGENTS.md`, `AGENTS_bak.md`, `scripts/cleanup-d-drive-20261108.ps1`, `vendor/**`, `notices/**`, `installer/**`.
- Keep serde/IPC wire names, config keys, CLI flags and public signatures stable. Additive `pub` items are allowed only where a package says so.
- If a compile failure is in a file you do not own, another package is mid-edit: wait and retry.
- Run your filtered tests. The supervisor runs `cargo +1.96.1-x86_64-pc-windows-msvc fmt --all --check` and `clippy --locked --workspace --all-targets -- -D warnings` once at the end.
- Report which tests you added, which existing expectations you changed and why, and anything you could not test.

## 3. Work packages (file ownership is disjoint)

### WP-1 — pane input writer recovery (model: opus)

**Covers**: SRV-3.
**Files**: `src/server/input_writer.rs` (tests are inline).

**Defect**: `Receipt::wait_timeout` on the active job sets `pending.closed = true` (lines 267-273). One slow PTY write kills the pane's input until restart.

**Design**
1. Add `cancelling: Option<u64>` to `Pending`. `closed` keeps meaning "permanently dead" (last handle dropped, or a real write failure).
2. In the `pending.active == Some(self.id)` branch of `wait_timeout`:
   - Set `pending.cancelling = Some(self.id)`.
   - Drain the queue with `Err(unavailable())` as today. Input queued behind an uncertain write must not be delivered.
   - Subtract the drained jobs' bytes and count from `pending.bytes` / `pending.messages`. The worker still subtracts the active job itself at lines 108-109.
   - Do not set `closed`. Drop the lock, then call `shared.cancel(Some(self.id))`.
3. In the worker, after the write returns and the lock is re-taken:
   - `let cancelled = pending.cancelling == Some(job.id); if cancelled { pending.cancelling = None; }`
   - The failure is recoverable only if `cancelled` and the result is `Ok`, or the error is the cancellation itself. On Windows that is `raw_os_error() == Some(995)` (`ERROR_OPERATION_ABORTED`); on non-Windows, any error while `cancelled`.
   - Recoverable: send the job its result (`Err(unavailable())` if the write failed) and continue the loop.
   - Otherwise keep the existing close, drain and break.
4. Change `Shared::cancel` to take `target: Option<u64>`.
   - `None` (the `Drop` path) keeps today's loop until `exited`.
   - `Some(id)`: each iteration takes the `pending` lock, breaks if `exited` or `pending.cancelling != Some(id)`, and calls `CancelSynchronousIo` while holding the lock. Then it unlocks and sleeps 5 ms.
   - Holding the lock is what makes this safe: the worker clears `cancelling` under the same lock before it can pop the next job, so a cancel can never hit a later job's write. The worker holds no lock while writing, so there is no deadlock.
5. Non-Windows `cancel` stays a no-op. The blocked write finishes when the PTY drains, and later submits time out individually through the existing queued branch.

**Edge cases**
- The timeout races with write completion: the worker finds `cancelling == Some(id)` with an `Ok` result, clears it and continues.
- Drop while cancelling: `closed` wins and the worker exits.
- `idle_activity` is unchanged.

**Tests**
- Replace `active_timeout_closes_queue_and_shutdown_does_not_replay`. It asserts the buggy latch (`submit("third")` returning `BrokenPipe`). Split it into:
  - `active_timeout_fails_queued_input_but_keeps_the_writer_usable`: active gets `TimedOut`, queued gets `BrokenPipe`, then `submit(b"third")` is `Ok`. After release, `third.wait_timeout(1s)` is `Ok` and the output is `b"firstthird"`.
  - `dropping_the_last_handle_stops_the_worker_without_replay`: the old tail of the test (drop while the active write is blocked with one job queued, `exited` becomes true, output is `b"first"`).
- New `cancelled_write_error_does_not_close_the_queue`: a writer whose first write blocks and then returns the platform's aborted error; a later submit succeeds.
- New `uncancelled_write_error_still_closes_the_queue`: a writer that fails immediately; the next submit returns `BrokenPipe`.
- Read the `wait_timeout` callers (`rg -n "wait_timeout" src`) without editing them. Report any caller that relies on the latch.

**Run**: `T -p crew --lib server::input_writer`

### WP-2 — OSC 52 delivery to desktop clients (model: opus)

**Covers**: SRV-1.
**Files**: `src/server/desktop.rs`, `src/server/desktop/attach.rs`, `src/server/desktop/tests.rs`.

**Defect**: the wake channel is `sync_channel(1)` (`attach.rs:153`). In the pane reader (`spawn.rs:310-312`), `pane_changed` calls `invalidate`, which does `try_send(Wake::Dirty)` and fills the slot. `app_clipboard` then does `try_send(Wake::Clipboard)` (`desktop.rs:290`), which fails, so the copy is dropped.

**Design** (mailbox plus doorbell)
1. Add `clipboard: Arc<Mutex<Option<GridClipboard>>>` to `Subscription`. Create it in `attach()` next to `dirty` and pass it through `register`. `rg -n "Subscription \{" src` to find every constructor; all should be in owned files.
2. `Hub::app_clipboard` keeps the same filters (workspace, `clipboard` capability, `fits_frame`). For each match it stores the copy in the mailbox (latest wins) and does `let _ = client.wake.try_send(Wake::Dirty)`. A full slot means a wake is already pending. Return the number of mailboxes set.
3. Worker loop in `attach.rs` (around line 336): at the top of each iteration, before `recv_timeout`, take the mailbox. If it holds a copy, write `GridServerMessage::Clipboard(copy)` with `limits.frame_bytes` and break on error, as today.
   - The check is at the loop top so every `continue` path drains too.
   - No wake is lost: the hub stores before ringing, and the worker drains after every receive.
4. Remove `Wake::Clipboard`. Update the `app_clipboard` doc comment: a full wake queue no longer drops the copy.

**Tests** (`src/server/desktop/tests.rs`)
- `app_clipboard_measures_the_wrapped_frame_and_drops_an_oversized_copy` changes legitimately. It uses `sync_channel(4)` and expects `Wake::Clipboard` on the channel. Switch to capacity 1 and assert on the mailbox:
  - Oversized: mailbox is `None` and the receiver is empty.
  - Fitting: the mailbox holds the copy (take it and `write_frame` as before).
  - The later `"ok"` copy is present.
- New `app_clipboard_survives_a_full_wake_slot`: capacity-1 channel with `Wake::Dirty` already sent; `hub.app_clipboard(..)` returns 1 and the mailbox holds the text.
- New `a_newer_app_copy_replaces_an_undelivered_one`.
- Update the `subscription(..)` test helper for the new field.

**Run**: `T -p crew --lib server::desktop`

### WP-3 — server I/O hardening (model: sonnet)

**Covers**: SRV-4, SRV-5, API-2, API-10.
**Files**: `src/server/teardown.rs`, `src/server/conn.rs`, `src/input/mod.rs`, `src/server/pane_io.rs`, `src/server/tests.rs`, `src/proto.rs`, `crates/crewdesk-proto/src/desktop_protocol.rs`, `crates/crewdesk-proto/src/desktop_protocol/tests.rs`.

**SRV-4** (`teardown.rs`): `kill_session` (113-121) skips `host::kill_tree`, so survivors of `host_lost` / `root_exited` panes are orphaned.
- Extract `fn remove_pane(&mut self, pid: usize) -> bool` containing exactly lines 8-23 of `pane_exited`: remove, the three `pane_removed` calls, the `pane.closed` event, `kill_tree` with the `pane.cleanup_failed` event, then `child.kill()`.
- Call it from both `pane_exited` and `kill_session`.
- Test `kill_session_runs_the_same_pane_cleanup_as_pane_exit` in `src/server/tests.rs`: a pane with `root_exited = Some(..)` whose identity cannot be refreshed should record `pane.cleanup_failed` under `kill_session`. If the fixtures cannot build such a pane, say so and assert event parity (`pane.closed`) instead.

**SRV-5**: ANSI attach and resize sizes are unbounded.
- Add `pub(crate) fn clamp_client_size(cols: u16, rows: u16) -> (u16, u16)` in `conn.rs`. It clamps to `10..=GridLimits::default().max_cols` (512) and `3..=max_rows` (256).
- Use it at `conn.rs:204-205` and `input/mod.rs:51-52`.
- Tests: `clamp_client_size_bounds_both_axes` in the `conn.rs` test module; `tui_resize_is_clamped_to_grid_limits` in `src/server/tests.rs` if a `State` fixture can take `Event::Resize(u16::MAX, u16::MAX)`.

**API-2**: a paste payload containing `ESC[201~` ends bracketed paste early.
- Add `pub fn strip_paste_end(text: &str) -> String` to `desktop_protocol.rs` (additive). It removes `"\x1b[201~"` repeatedly until none remains, because removal can splice a new marker (`"\x1b[20\x1b[201~1~"`).
- Use it in `paste_bytes` and in `State::paste_data` (`pane_io.rs:21-32`), only in the bracketed branch and after CRLF normalisation.
- The unbracketed branch is unchanged. The size check in `paste_bytes` stays on the original text. 8-bit C1 CSI is out of scope.
- Tests in `desktop_protocol/tests.rs`: `paste_bytes_strips_embedded_end_marker` (plain and spliced cases; the output ends with exactly one `ESC[201~`) and `unbracketed_paste_is_not_rewritten`.
- Test in `src/server/tests.rs`: `bracketed_paste_cannot_be_ended_by_its_payload` (feed `\x1b[?2004h` to the pane parser, then call `paste_data`).

**API-10** (`proto.rs`): `write_msg` casts the length to `u32` and does not enforce the 64 MiB limit that `read_msg` enforces.
- Add `const MAX_MSG: usize = 64 * 1024 * 1024`, used by both functions.
- Add a private `fn write_limited(w, msg, limit)` that returns `io::Error::other("message too large")` before writing anything. `write_msg` calls it with `MAX_MSG`.
- Test `oversized_message_is_refused_before_any_byte_is_written`, using a small limit.

**Run**: `T -p crewdesk-proto` ; `T -p crew --lib server::tests` ; `T -p crew --lib server::conn` ; `T -p crew --lib proto::`

### WP-4 — session index retention and scheduling (model: opus)

**Covers**: SESS-1, SESS-4, SESS-8.
**Files**: `src/desktop_sessions.rs` (tests are inline, from line 1749).

**SESS-1**: `report()` (826-830) sets `scans[index].partial = true` for any per-file diagnostic. Retention (732-738) keeps every unseen entry whose source is `partial`, so deleted sessions are never pruned once one file is oversized or malformed.
- Add `incomplete: bool` to `SourceScan`, meaning the walk did not see the whole source. Set it wherever `partial = true` is set today except in `report()`: lines 594 (unapproved or unavailable root), 672 and 680.
- Add `transient: HashSet<(usize, PathBuf)>` to the service, cleared where a new generation starts (around 584). In `visit`, insert the key when `parsed.errors` contains `Cancelled`, `Stale`, `Io` or `Budget`.
- New retention rule: keep an unseen entry only if its owner is missing, or the owner's scan is `incomplete`, or `(owner.source, owner.path)` is in `transient`.
- Leave `scan.partial`, `SourceStatus.partial` and `report()` alone. The contract says not to claim a full list when caps were hit.
- Tests:
  - `deleted_session_is_pruned_when_a_sibling_file_is_oversized`.
  - `transiently_unreadable_session_keeps_its_row`.
  - `incomplete_walk_still_retains_unseen_rows` (or confirm the existing depth-limit test near 2979 covers it).
- No existing `partial` assertion should need to change. If one does, report it.

**SESS-4**: at 718-722 a parse that crosses the tick deadline is pushed back unconditionally, so a file that always takes longer than 250 ms keeps the generation from completing.
- Add `retried: HashSet<PathBuf>` to `SourceScan`. Requeue only if `retried.insert(path.clone())` is true; the second result is accepted.
- Test `slow_file_is_retried_once_then_generation_completes` (fake clock that advances past the deadline on every parse).

**SESS-8**: at 565-583, `bounded_file(path, MAX_BYTES)` rejects a Codex `session_index.jsonl` over 1 MiB outright, and `.take(MAX_RECORDS)` reads the oldest lines.
- Add `fn bounded_tail(path, limit) -> Result<Vec<u8>, SafeReason>`. If `len > limit`, seek to `len - limit` and discard through the first `\n`. Leave `bounded_file` unchanged for its other callers.
- Iterate lines newest first (`.rev().take(MAX_RECORDS)`) and insert only when the id is absent, so the newest rename wins even if the deadline check breaks the loop early.
- Tests: `codex_titles_prefer_the_newest_rename`, `oversized_codex_title_index_uses_its_tail`.
- If an existing test asserts that an oversized index is ignored, that expectation changes legitimately. Name it in your report.

**Run**: `T -p crew --lib desktop_sessions`

### WP-5 — sessions crate (model: sonnet)

**Covers**: SESS-3, SESS-2 (narrow).
**Files**: `crates/crewdesk-sessions/src/lib.rs`, `src/sqlite.rs`, `src/tests.rs`, `tests/synthetic.rs`, `tests/sqlite.rs` (all under `crates/crewdesk-sessions/`). Do not edit the fixtures.

**SESS-3** (`sqlite.rs`): opening a WAL-mode database read-only creates `-wal`/`-shm` next to it; the audit reports the source then reads as Unsupported from then on.
- Before `Connection::open_with_flags` (line 81), read the first 20 bytes with `std::fs::File`. If byte 18 or 19 equals 2 (WAL format), return `Partial` + `Diagnostic::Unsupported` without opening SQLite.
- A short or unreadable header returns `Diagnostic::Io`.
- This keeps the documented "WAL is unsupported" contract and stops the side effect. Do not add `immutable=1` this round.
- Test in `tests/sqlite.rs`: `wal_mode_database_is_unsupported_and_left_untouched`.
  - Build a database with rusqlite, set `PRAGMA journal_mode=WAL`, create the fixture schema, close it.
  - Assert no `-wal` file exists before the call.
  - Call `read_database`; assert `Unsupported`, and that neither `-wal` nor `-shm` exists afterwards.
- `row_cap_and_active_wal_are_explicitly_partial` must pass unchanged.

**SESS-2 narrow** (`lib.rs:392-398`): a final record with no trailing newline (a write torn by a crash) hides the whole session.
- In the `serde_json::from_slice` error arm, if `ended` is true (EOF was reached while reading this record), set `Partial`, push `Diagnostic::Malformed` and `break` instead of returning.
- The guard at line 505 still withholds the entry when identity or cwd was not bound.
- A malformed record that ends in a newline keeps the current fail-closed `return`, as the fixtures require.
- Tests in `tests/synthetic.rs`:
  - `torn_final_record_keeps_the_session_as_partial` (valid identity and cwd line, then an unterminated `{"type":"assi`).
  - `torn_only_record_still_yields_no_entry`.
- `oversized_invalid_and_cancelled_sources_never_produce_an_entry` and the `cases.json` cases must pass unchanged.

**Run**: `T -p crewdesk-sessions`

### WP-6 — persistence safety (model: sonnet)

**Covers**: SESS-5, SESS-6, SESS-7.
**Files**: `src/persist/mod.rs`, `src/persist/tests.rs`.

**SESS-6**: `quarantine` renames onto `<file>.bad` and overwrites an earlier one.
- Add `fn free_bad_path(path) -> PathBuf`: `<file>.bad` if absent, else the first free `<file>.bad.N` for N in 1..=99, falling back to `<file>.bad`.
- `.bad` must keep existing whenever a quarantine has happened, because `quarantined` detection (lines 121-122) checks for it.
- Use it in `quarantine`. Give `keep_partial_copy` the same treatment for `.partial.bad`.

**SESS-5**: if the quarantine rename fails, the next autosave overwrites the only copy.
- On rename failure, fall back to `fs::copy(path, &bad)`. Report "copied to …" on success.
- If the copy also fails, log and return the existing "could not move" message. This residual risk remains; do not add autosave blocking.

**SESS-7**: `commit_autosave` (386-389) sets `*last = Some("")` even when the delete failed.
- `remove_state_file` returns `bool` (true for `Ok` or `NotFound`). Advance `last` only on true. `clear_at` ignores the result.

**Tests** (`persist/tests.rs`)
- `second_quarantine_keeps_the_first_bad_file`.
- `quarantine_copies_when_the_file_cannot_be_moved`. Find a portable way to make the rename fail while the copy succeeds; if there is none on Windows, say so and test `free_bad_path` plus the copy helper directly.
- `failed_state_removal_does_not_advance_last`, for example with the path being a non-empty directory.
- Existing `.bad` name assertions (336-342, 508-520, 646-661) must pass unchanged.

**Run**: `T -p crew --lib persist`

### WP-7 — collab policy, automation durability, agent detection (model: sonnet)

**Covers**: AUT-1, AUT-2, AUT-7, AUT-4.
**Files**: `src/collab/policy.rs`, `src/collab/store.rs`, `src/collab/tests.rs`, `src/automation/decision/local.rs`, `src/automation/decision/tests.rs`, `src/automation/workflow.rs`, `src/automation/orchestrator.rs`, `src/agent_detection.rs`.

**AUT-1**: the bare `"sk-"` substring rejects `task-store` and `disk-usage`.
- Add `pub(crate) fn sk_key_like(text: &str) -> bool` in `policy.rs`. It is true when `sk-` sits at a token start (start of text, or the previous char is not ASCII alphanumeric) and is followed by at least 20 chars of `[A-Za-z0-9_-]`.
- Remove `"sk-"` from both marker lists. `looks_secret` and `local::secret` call the helper (this is the dedup). The other markers are unchanged.
- Tests in the `policy.rs` module: `sk_marker_needs_key_shape` (`task-store`, `disk-usage`, `risk-based` pass; `sk-proj-` plus 24 chars and `key=sk-ant-…` are caught). Add a `secret()` case in `automation/decision/tests.rs`.

**AUT-2**: the scope overlap check compares raw strings.
- Normalise each scope: split on `/`, drop empty and `.` segments, ASCII-lowercase.
- The root is the run of whole segments before the first segment containing `*`, `?` or `[`. So `src/foo*` becomes `["src"]`.
- Two scopes overlap when one segment list is a prefix of the other; an empty root overlaps everything.
- This is deliberately conservative: `src/foo*` now conflicts with `src/bar.rs`. `valid_scope` is unchanged.
- `scope_conflicts_are_prefix_based` must pass unchanged. New `scope_conflicts_normalise_and_respect_partial_segments`: `src/foo*` vs `src/foobar.rs`, `./src/**` vs `src/a.rs`, `src//a` vs `src/a`, `SRC/a` vs `src/a` all conflict; `src/a` vs `src/ab` still does not.

**AUT-7**: state files are renamed into place without an fsync.
- `workflow.rs::save`: `file.sync_all()?` before `drop(file)`.
- `orchestrator.rs::save`: `.and_then(|()| file.sync_all())` before the drop and rename.
- `collab/store.rs::save`: replace `fs::write` with `File::create`, `write_all`, `sync_all`.
- No new test; durability is not unit-testable. Existing tests must pass.

**AUT-4** (`select_descendant_with`, 440-443): mixed agent kinds return `None` even when one agent launched the other.
- When `kinds.len() != 1`, take the unique minimum-depth entry as `top`. If two different kinds tie at the minimum depth, return `None`.
- Accept `top`'s kind only if every found process of another kind has `top.pid` among its ancestors (walk `by_id`, bounded as in the existing loop). Otherwise return `None`.
- Restrict the shim-child lookup to entries of `top`'s kind.
- Expectation changes:
  - In `windows_sigma_detection_prefers_parent_over_its_subagents`, the `mixed` case (crew → sigma → codex) changes from `None` to `sigma` with pid 58192, because the outer agent owns the pane. Update the comment.
  - In `windows_tree_selection_excludes_unrelated_and_ambiguous_processes`, the sibling case stays `None`.
- New `nested_agent_of_another_kind_does_not_hide_the_outer_agent`, plus a same-depth sibling case that returns `None`.

**Run**: `T -p crew --lib collab` ; `T -p crew --lib automation` ; `T -p crew --lib agent_detection`

### WP-8 — desktop GUI correctness (model: sonnet)

**Covers**: GUI-1, GUI-3, GUI-6, GUI-2, GUI-7.
**Files**: `src/desktop_acme/app.rs`, `src/desktop_acme/selection.rs`, `src/desktop_acme/host.rs`, `src/desktop_acme/host/pointer.rs`, `src/desktop_acme/host/tests.rs`, `src/desktop_acme/host/tests/*.rs`.

**GUI-1** (`app.rs:160-171`): `poll` settles the rename prompt from any `rename_outcome` whose id matches. The backend clears the outcome only on the next send (`desktop_backend.rs:650`), so reopening the prompt on the same tab closes it at once from the stale `Applied`.
- Add a private `rename_sent: bool` to `App`.
- `begin_rename` sets it false. `submit_rename` sets it to `self.local_notice.is_none()` after `self.send(..)`.
- The settle block also requires `self.rename_sent` and `outcome.attempt.target == RenameTarget::Window`.
- On `Applied`, clear `rename_sent`.
- Tests in the `app.rs` module: `stale_rename_outcome_does_not_close_a_reopened_prompt`, `rename_outcome_for_a_workspace_does_not_settle_a_tab_prompt`, `rename_reply_after_submit_still_settles`.

**GUI-3** (`app.rs:477-487`): PowerShell treats U+201C/201D/201E as double quotes, so a crafted filename can leave the `"..."` wrapper.
- Extract `fn quote_path(path: &str) -> String`.
- Use the single-quote form when the path contains `$`, a backtick, or U+201C/201D/201E. In that form, double `'` and each of U+2018/2019/201A/201B.
- Otherwise use `"..."` as today.
- Test `pasted_paths_with_smart_quotes_cannot_leave_their_quotes`.
- Note in your report that this follows PowerShell's tokenizer rules and was not run against a live shell.

**GUI-6** (`selection.rs:126`): a selection that starts on the right half of a wide cell drops the character.
- Compute `let w = u16::from(cell.width.min(2)).max(1);` and include the cell when `col + w - 1 >= c0 && col <= c1`.
- Test `selection_starting_inside_a_wide_cell_keeps_the_character`.

**GUI-2** (`host/pointer.rs:523-547`): every wheel event scrolls a fixed 3 lines.
- Add `wheel_carry: f32` to `Host` (in `host.rs`).
- Add `fn wheel_lines(&mut self, delta_y: f32) -> i32`:
  - Reset the carry when its sign differs from `delta_y`.
  - `exact = carry + delta_y / 32.0 * 3.0`; `lines = exact.trunc()`; `carry = exact - lines`.
  - One notch (32 px) is still 3 lines.
- Use it for `PaneBody`, `PaneScrollbar` (`saturating_add_signed`), and the subagent card and scrollbar. When `lines == 0`, do nothing and return false.
- The sidebar pixel scroll is unchanged.
- Expectation changes: `keys_rename.rs:538` and `subagent_gestures.rs:107` pass `3.0` px and expect movement. Change them to `32.0`, since 3 px is now under one line. Change `keys_rename.rs:389` and `:442` to `32.0` as well so they still test a full notch. `scrollbar.rs:31` (`-32.0` gives 3 lines) must pass unchanged.
- New `small_wheel_deltas_accumulate_into_lines` and `wheel_direction_change_drops_the_carry`.

**GUI-7** (`pointer.rs:222-289`): a second button press overwrites `Press::Pane`, so the first button never gets its release.
- At the very top of `press_at`, if `self.press` is `Some(Press::Pane(id, held))` and `held != name`, send `self.app.pointer(id, row, col, held, "release", self.shift, 1)` at the current cell (when `cell_at` resolves). Then continue.
- Test `second_button_press_releases_the_first_pane_button`. Put it in a new `host/tests/pointer_buttons.rs` registered in `host/tests.rs`, or in an existing file if one fits.

**Run**: `T -p crew --lib desktop_acme`

### WP-9 — small local fixes (model: sonnet; API-1, AUT-9 and AUT-11 are haiku-level if split)

**Covers**: API-1, API-6, PLATFORM-14 (non-finite only), AUT-9, AUT-11, PLATFORM-3, PLATFORM-4.
**Files**: `src/commands.rs`, `src/commands/tests.rs`, `src/config.rs`, `src/client.rs`, `src/integrations/subagent.rs`, `src/plugins/store.rs`, `src/net/server/mod.rs`, `src/net/tls.rs`.

**API-1** (`commands.rs:673-674`): `&rest[..2]` panics on a non-ASCII key spec.
- Replace it with `let Some(p) = rest.get(..2) else { break };`, keeping the `rest.len() > 2` condition.
- Test `normalize_key_never_panics_on_non_ascii` in `commands/tests.rs`: `"日本"`, `"C-あ"`, `"é"`, `"^é"`. Assert no panic and record the actual `Ok`/`Err` results.

**API-6** (`client.rs:326-425`): error paths leave raw mode and the alternate screen on.
- Add a private `struct TerminalGuard` whose `Drop` runs the existing restore sequence, ignoring errors.
- Create it immediately after `enable_raw_mode()?`. Drop it explicitly where the manual restore is today, before the final `println!`.
- No unit test (needs a TTY); build and clippy only. Say so in your report.

**PLATFORM-14** (`config.rs:345`): the `num` closure accepts NaN and infinity.
- Return `Err(format!("expected a finite number, got {v}"))` for them.
- Do not change the handling of negatives; they clamp to 0 today and existing configs may rely on it.
- Test `set_rejects_non_finite_numbers` for `scrollback`, `busy-secs` and `sidebar-width`.

**AUT-9** (`integrations/subagent.rs:237`): `println!` panics on a closed stdout and orphans the child.
- Use `let _ = writeln!(std::io::stdout().lock(), "{text}");`. No test.

**AUT-11** (`plugins/store.rs:122`): the temp name is pid plus milliseconds and collides within a millisecond.
- Append a `static AtomicU64` counter. `stamp()` is unchanged.
- Test `atomic_json_temp_names_do_not_collide`: 8 threads × 50 writes into one directory, all `Ok`.

**PLATFORM-3** (`net/server/mod.rs:273`): a malformed `pairing.json` makes `expire_at` fail inside the reload closure, which tears the listener down every second.
- Add `fn expire_pairing(dir: &Path, now: u64, last_error: &mut Option<String>)`. It logs only when the error text changes and never propagates. Call it in place of `pairing::expire_at(&dir, now())?`.
- `pairing::expire_at` is unchanged; `invalid_pairing_file_is_not_reset_by_create_or_expiry` relies on it returning `Err`.
- Test `malformed_pairing_file_does_not_fail_the_reload`: write `not-json`, call the helper twice, the file is preserved and `last_error` is set once. Put it in an existing test module of that file, or add a small one.

**PLATFORM-4** (`net/tls.rs:38-48`): a non-UTF-8 or non-ASCII hostname permanently fails identity creation.
- Add a pure `fn cert_hostname(raw: &[u8]) -> Option<String>`: valid UTF-8, trimmed, non-empty, at most 253 bytes, only ASCII alphanumerics, `-` and `.`.
- When it returns `None`, or the `hostname` command fails, build the certificate with SANs `["localhost", <listen ip>]` and CN `"crewdesk-hub"` instead of bailing.
- First read `src/net/client/verifier.rs` (read-only) to confirm peers pin the fingerprint rather than validating SAN names. If they validate names, stop and report.
- `identity_is_stable_with_expected_fingerprint_and_alpn` must pass unchanged. New `cert_hostname_rejects_non_dns_names`.

**Run**: `T -p crew --lib commands` ; `T -p crew --lib config` ; `T -p crew --lib plugins::store` ; `T -p crew --lib net::tls` ; `T -p crew --lib net::server` ; `T -p crew --lib client`

## 4. Refactors included (no ownership widening)

- WP-3: one `strip_paste_end` helper shared by the TUI and desktop paste paths; one `remove_pane` shared by `pane_exited` and `kill_session`; one `MAX_MSG` constant for both frame directions.
- WP-7: one `sk_key_like` helper replaces two diverging marker lists.
- WP-6: `free_bad_path` shared by `quarantine` and `keep_partial_copy`.
- WP-8: `quote_path` extracted from `paths_ready`; `wheel_lines` replaces three copies of the ±3 logic.

## 5. Final review checklist (adviser)

- WP-1: a cancel can never reach a later job's write (lock discipline); the byte and message counters stay balanced after a drain.
- WP-2: `Wake::Clipboard` is gone and there is no lost wake.
- WP-4: retention keeps rows when the walk is incomplete or the failure is transient, and prunes when the file is deleted.
- WP-7 / AUT-4 and WP-8 / GUI-2: only the named expectations changed.
- Workspace fmt and clippy are clean. Each package's filtered tests pass, plus `T -p crewdesk-proto` and `T -p crewdesk-sessions` in full.