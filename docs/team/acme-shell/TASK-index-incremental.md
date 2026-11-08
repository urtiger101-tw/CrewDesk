# Task I — incremental recent-session indexing (owner: Haiku I)

Lead: Claude. Read `BRIEF.md` in this folder first; its hard rules apply.

## Problem (measured natively)
With the GUI idle, one background thread burns ~1.1 CPU-s every 10 s (~11 % of a core).
It is `desktop_index_worker` → `SessionService::refresh` in `src/desktop_sessions.rs`:
every `POLL_MS` (10 s) a new generation re-walks **every** conversation file and re-parses
each one (`core::index_jsonl` / `core::sqlite::read_database`). On this machine that is
~6.4 GB of Claude/Codex JSONL, so a walk never really ends: `BURST_MS` (500) with
`TICK_MS` (250) keeps the thread busy half the time.

## Goal
Idle CPU of the index thread ≈ 0 when no conversation file changed: a new generation must
not re-parse a file whose identity is unchanged since it was last parsed.

## What to do (file: `src/desktop_sessions.rs` only, tests inside it)
1. Keep a per-path cache in `SessionService`: `path → (len, modified, parsed result)`, where
   the parsed result is what the walk needs to re-apply for that file (its entries and
   diagnostics). Use `std::fs::metadata` (`len()`, `modified()`); if metadata fails, parse
   as today.
2. When a generation reaches a pending path whose `(len, modified)` equals the cache, re-use
   the cached result instead of calling the parser, but go through **exactly the same**
   bookkeeping as a freshly parsed file (`seen` generation marks, availability, entry
   replacement, partial/diagnostic recording), so stale/deletion semantics are unchanged:
   a file that disappears is still dropped after a complete walk.
3. Re-used files must not consume the parse budget; the walk of an unchanged tree should
   finish in a single tick.
4. Bound the cache (drop entries for paths not seen in the last complete generation) so it
   cannot grow without limit.
5. Do not change public types used elsewhere, `POLL_MS`, privacy behaviour, or SQLite
   (OpenCode) handling beyond applying the same cache to its DB file path when safe; if
   unsure, leave SQLite uncached and say so.

## Tests
- A second refresh over unchanged files re-parses nothing (count parser calls via a test
  seam, e.g. a counter incremented where the parser is invoked under `#[cfg(test)]`, or by
  observing that a file made unreadable after the first walk still yields its row).
- A modified file (different len or mtime) is re-parsed and its row updates.
- A deleted file disappears after the next complete generation.
- Existing tests in the file keep passing.

## Rules
Only `src/desktop_sessions.rs`. No git writes, no `cargo clean`. Use
`CARGO_TARGET_DIR=D:/crewdesk-wt-target-i` (disk is tight: do **not** create other target
dirs). Run `cargo test --features desktop --lib desktop_sessions` and
`cargo clippy --features desktop --lib --tests -- -D warnings`; `rustfmt --edition 2024
src/desktop_sessions.rs`. Final message = report (files, behaviour, test/clippy lines,
limits).
