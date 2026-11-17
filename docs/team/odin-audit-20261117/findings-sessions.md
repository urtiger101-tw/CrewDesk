I found 8 findings in the sessions area. I couldn't write the report to `docs/team/odin-audit-20261117/findings-sessions.md`: the harness blocks subagents from writing report files. The full report text is below so you can save it there.

- **SESS-1 · P1 · `src/desktop_sessions.rs:732-738`** (also `:826-829`, `:88`) — verified. One sibling file with an oversized line keeps deleted sessions on the list forever, shown as stale. The index also stays "partial; retry refresh", which retrying can't clear.
- **SESS-2 · P1 · `crates/crewdesk-sessions/src/lib.rs:392-398`** — verified. A single torn or malformed JSONL record, such as a crashed final line, hides the whole session. The result is cached, so it stays hidden until the file changes.
- **SESS-3 · P1 · `crates/crewdesk-sessions/src/sqlite.rs:81-84,250-262`** — verified. Opening a WAL-mode SQLite database read-only still creates `-wal`/`-shm` files in the agent's data folder. The closing check then sees the WAL, so these stores are never readable.
- **SESS-4 · P2 · `src/desktop_sessions.rs:718-722`** — verified with a fake clock. A file whose parse always runs past the 250 ms tick deadline is requeued forever. The scan never finishes and the worker wakes every 500 ms.
- **SESS-5 · P1 · `src/persist/mod.rs:694-706`** (with `:344-348`, `src/server.rs:278`) — inferred; the rename-failure step is verified. If moving a bad state file to `.bad` fails, the next autosave deletes or overwrites the only copy of the saved layout.
- **SESS-6 · P2 · `src/persist/mod.rs:695-696,499-500`** — verified. A second quarantine overwrites the existing `.bad` / `.partial.bad`, so the earlier saved layout is lost.
- **SESS-7 · P2 · `src/persist/mod.rs:386-389,428-433,708-714`** — inferred. A failed state-file delete is only logged and never retried, so sessions the user closed come back on the next start.
- **SESS-8 · P2 · `src/desktop_sessions.rs:565-583,1470-1477`** — inferred. Once Codex's `session_index.jsonl` passes 1 MiB, all Codex thread names silently disappear. Below that, only the oldest 4096 lines are read, so newer renames are ignored.

The verified findings come from a throwaway test crate at `F:\CrewDesk\target\audit-sessions-scratch`. It compiles the real `src/desktop_sessions.rs` and links `crates/crewdesk-sessions`. Odin's find-references calls returned no results, so I traced callers with `rg` instead.

---

# Findings — sessions area (auditor: Opus 5.5, read-only)

Evidence harness: `F:\CrewDesk\target\audit-sessions-scratch\` (scratch crate that includes the real `src/desktop_sessions.rs` via `#[path]` and links the real `crates/crewdesk-sessions`). Run: `cargo +1.96.1-x86_64-pc-windows-msvc test --offline --target-dir ../audit-scratch-target audit -- --nocapture --test-threads=1`. No repo files were edited.

## SESS-1 — P1 — deleted sessions are never removed while any sibling file reports a content diagnostic
- **Where:** `src/desktop_sessions.rs:732-738` (retention); `:826-829` (`report` marks the whole source partial); `:889-891` (cache reuse re-reports the diagnostic every generation); `:88` (`Oversized` → `SafeReason::Budget`).
- **Defect:** any per-file diagnostic (Oversized, Malformed, Unsupported, …) sets `scans[i].partial`. Retention keeps every unseen row whose source is partial.
- **Scenario:** a Claude store holds `A.jsonl` plus `B.jsonl`, which has one record over 64 KiB (an ordinary large tool result). After a complete scan there are 2 rows. Delete A and run 3 more complete generations: still 2 rows, with A `stale=true` until the app restarts. The index also stays partial, showing "Session refresh is partial; retry refresh", which retrying can't fix.
- **Evidence:** verified. Test `audit_deleted_session_lingers_when_sibling_has_oversized_line` printed `rows=2 stale=[true,false]`. The control test without the oversized sibling removes the row.
- **Fix:** only "walk incomplete" should block pruning at line 737: discovery Denied/Io/Budget, a cancelled run, or a file that was requeued. File-content diagnostics should not. Map `Oversized` to a reason that doesn't say "retry".

## SESS-2 — P1 — one torn or malformed JSONL record hides the entire session
- **Where:** `crates/crewdesk-sessions/src/lib.rs:392-398`. `Malformed` is cacheable (`src/desktop_sessions.rs:1204`).
- **Defect:** a parse error on any record returns `entry: None`, even when the session id and cwd were already read from earlier records.
- **Scenario:** a crashed or still-writing transcript ends in a half-written line. The session vanishes and the UI says "Session format is not supported". It stays hidden until the file changes.
- **Evidence:** verified. Test `audit_truncated_last_line_hides_session`: one valid record plus a torn tail gave `rows=0`, `diags=[Unsupported]`.
- **Fix:** treat a malformed record like an oversized one: mark the result Partial, add `Malformed` once, and `continue` (or `break` when it is the final record). The existing guard at `lib.rs:505` keeps the fail-closed behaviour for files whose identity was never read.

## SESS-3 — P1 — WAL-mode SQLite stores are never readable, and reading them writes side files
- **Where:** `crates/crewdesk-sessions/src/sqlite.rs:81-84` and `:250-262`; `crates/crewdesk-sessions/src/lib.rs:123,166`.
- **Defect:** opening a WAL-mode database with `SQLITE_OPEN_READ_ONLY` still creates `-wal` and `-shm` files. The closing source check then finds the WAL, returns `Unsupported` and clears the rows. The leftover `-wal` makes every later read fail at the first check.
- **Scenario:** an OpenCode database in WAL mode, closed cleanly with no `-wal` present. First refresh: 0 rows, `Unsupported`, and both side files now exist. Every later refresh: `Unsupported`. I did not check which journal mode the real OpenCode 1.19.3 uses; this applies to any WAL-mode store.
- **Evidence:** verified. Test `audit_sqlite_wal_mode_db_after_clean_close`: `wal before=false` → first read `entries=0 [Unsupported]` with `wal_after=true shm_after=true` → second read `[Unsupported]`.
- **Fix:** during `SourceStamp::capture`, read database header bytes 18/19 (value 2 means WAL) and reject before opening. Alternatively, if quiescent WAL stores should be supported, open with the URI `mode=ro&immutable=1`; the existing stamp re-check already detects concurrent changes.

## SESS-4 — P2 — a parse that always crosses the tick deadline is requeued forever
- **Where:** `src/desktop_sessions.rs:718-722` (`push_front` requeue), `:853-855` and `:1210` (a budget cut is only cacheable when it finished inside the tick). SQLite sources are never cached, so they are always eligible for requeue.
- **Defect:** nothing limits retries, so the scan generation never completes. Nothing is pruned, the listing is never cached, and the worker wakes every 500 ms indefinitely.
- **Scenario:** a slow disk, an antivirus-scanned large transcript, or a debug build where one 1 MiB parse takes more than 250 ms.
- **Evidence:** verified with a fake clock that advances 1 ms per call. Test `audit_slow_parse_never_completes_generation`: still scanning after 50 forced ticks.
- **Fix:** retry each path at most once per generation; on the second deadline hit, accept the partial result and mark the source partial.

## SESS-5 — P1 — if quarantine fails, autosave deletes or overwrites the unreadable state file
- **Where:** `src/persist/mod.rs:694-706` (a failed rename is only logged), `:453-455` and `:477`, `src/server.rs:278-281` (restore errors are only logged), `src/persist/mod.rs:344-348` (empty server → `Remove`) and `:390`.
- **Scenario:** the state file fails to decode or read, and the rename to `.bad` also fails. Causes include a sharing violation from antivirus, backup or the indexer, or `.bad` existing as a locked file or a directory. On the first 500 ms tick, autosave removes the only copy of the layout, or `write_atomic` replaces it.
- **Evidence:** the full chain is inferred from code. The rename-failure step is verified: renaming onto a `.bad` directory returns os error 5 and leaves the source in place (test `audit_rename_semantics`).
- **Fix:** when quarantine fails, mark the path "poisoned" for this process and make `commit_autosave` and `clear_at` skip it. Or copy the file to a uniquely named `.bad.N` before returning the error.

## SESS-6 — P2 — a second quarantine overwrites the first `.bad` / `.partial.bad`
- **Where:** `src/persist/mod.rs:695-696` (`fs::rename`) and `:499-500` (`fs::copy`).
- **Scenario:** a valid file is quarantined because every saved cwd is on an unplugged drive. Later the same thing happens again, and the first saved layout is lost.
- **Evidence:** verified. On Windows, renaming over an existing `.bad` succeeds and replaces its contents (test `audit_rename_semantics`).
- **Fix:** use a unique name (`.bad.N` with `create_new`, or a timestamp suffix) and cap how many are kept.

## SESS-7 — P2 — a failed state-file delete is swallowed, so closed sessions come back
- **Where:** `src/persist/mod.rs:708-714`, `:386-389` (`Remove` sets `last=""` even on failure), `:428-433`; `src/server.rs:366-370` (`clear()` then `exit(0)`).
- **Scenario:** the user closes the last workspace while antivirus or the indexer has `state.json` open without delete sharing. The delete fails, the server exits, and the next start restores everything the user closed.
- **Evidence:** inferred. The `Write` branch only advances `last` on success; the `Remove` branch does not.
- **Fix:** have `remove_state_file` return a `Result` and only advance `last` on success. In `clear`, retry briefly, then fall back to atomically writing an empty snapshot.

## SESS-8 — P2 — Codex titles vanish above 1 MiB, and only the oldest 4096 lines are used
- **Where:** `src/desktop_sessions.rs:565-583` and `:1470-1477`.
- **Defect:** `session_index.jsonl` is append-only, but the reader rejects the whole file above 1 MiB and otherwise keeps only the first 4096 lines.
- **Scenario:** renames and new sessions after line 4096 are ignored. Past 1 MiB, every Codex row loses its name with no diagnostic.
- **Evidence:** inferred from code.
- **Fix:** read the last 1 MiB of the file, drop the first partial line, and keep the last value per id.

## Refactor / optimisation opportunities
1. **One "walk complete" flag.** Use it for both pruning and listing caching instead of the mixed `SourceScan.partial`; this removes the root cause of SESS-1 and SESS-4.
2. **`index_jsonl` reads small files three times.** It hashes the file, parses it, then hashes it again (`lib.rs:570-592`): 3 opens and reads for every file of 64 KiB or less. Hashing while parsing would cut parse I/O by about 3×.
3. **Duplicate WAL check.** `sqlite.rs:74-80` repeats the check inside `SourceStamp::capture`; put the SQLite read-only policy in `capture` (header check for SESS-3) and delete the duplicate.

## Checked and OK
- **`parse_jsonl` / `utc_millis`:** index and underflow arithmetic is guarded by the budget checks and length checks.
- **`DiscoveryCursor`:** the modulo on an empty walk list can't be reached, and the overflow restart keeps its ordering.
- **`quote_resume`:** in PowerShell 5.1, `a,b` arrives as a single argument (tested with node).
- **`metadata::handle`:** the `unwrap()`s at `metadata.rs:365,367` run under the same lock as the existence check, so they can't fail.

## Odin calls
| Tool | Args | Result |
|---|---|---|
| `get_symbols_overview` | `src/desktop_sessions.rs` | OK, 200+ symbols |
| `find_symbol` | `refresh` | OK: `impl SessionService/refresh`, lines 539-782 |
| `find_referencing_symbols` | `SessionService/refresh` | BACKEND_ERROR (no symbol with that name) |
| `find_referencing_symbols` | `impl SessionService/refresh`, `read_database`, `quarantine`, `bounded_file`, `parse_jsonl` | all empty `locations: []`; callers traced with `rg` instead |
| `call_hierarchy` | `quarantine` | INVALID_ARGUMENT: needs `position` |
| `search_for_pattern` | regex | failed on my JSON escaping |
| `get_diagnostics_for_file` | `src/desktop_sessions.rs`, `crates/crewdesk-sessions/src/lib.rs` | clean, 0 findings |