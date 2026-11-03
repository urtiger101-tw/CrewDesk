# W1 session-core author handoff

Task `CD-W1 session core`; author `/root/cd_session_core` (Terra xhigh); recipient `/root`; base and HEAD `579f96d8ea8e1420ae845ef72c9f5411795619f7`; worktree `D:/CrewDesk-w1-sessions`. Exclusive ownership was `crates/crewdesk-sessions/src/**`, `crates/crewdesk-sessions/tests/*.rs`, and this report. Fixtures, manifests, lock and shared exports were not changed. Author does not approve their own work.

The candidate contains bounded Claude/Codex JSONL and profiled OpenCode SQLite metadata adapters; explicit unsupported legacy result; in-memory title filtering and privacy mode; opaque store-scoped stable keys; typed resume arguments without process creation; safe diagnostic categories; and injected clocks/cancellation/budgets. `DiscoveryCursor::new(roots, max_depth, max_buffered)` and `next_page(&mut Budget, page_limit)` retain an opaque process-local cursor, scan sources round-robin, and emit source/path-ordered pages. When candidate capacity is exceeded, further bounded passes continue after the last emitted key; directory/depth limits and I/O errors remain partial. `sort_entries` sorts known UTC/epoch activity newest first, unknown last, then opaque key.

Windows checks drive type via `GetDriveTypeW`, rejecting remote or unknown volumes, and uses `GetFileInformationByHandle` for file identity. Linux accepts only recognized local types from bounded `/proc/self/mountinfo`; other platforms fail closed. Each source is checked under an explicitly approved root with reparse/symlink checks. JSONL's entire content is SHA-256 fingerprinted within the supplied budget before and after parsing, with file identity, length and mtime; activation rechecks those values using `prepare_resume(entry, evidence, &mut Budget)`. Large SQLite databases use bounded first/last 32 KiB samples with identity/mtime/length; active WAL is unavailable. These are cooperative checks and do not guarantee a hard wall clock limit for OS calls.

## Evidence and status

- **PASS:** standalone `rustfmt --edition 2024` on the six authored Rust files, Windows, worktree above, exit 0. This only verifies rustfmt parsing, not compilation or behavior.
- **NOT_RUN:** Cargo, build, tests, clippy, SQLite execution, portable/Windows runtime validation, independent review, GUI, real agents, live IPC/daemon. No real stores read and no network/service/provider/Git mutations performed.
- Test code covers the 17 fixture cases, 500-file pagination, round-robin fairness, cancellation, invalid UTF-8, large lines, local-drive category decisions, stable ordering, sensitive titles, scoped keys, modified/deleted source and deleted cwd. Tests are **NOT_RUN**, and assertions have not been verified against the resolved dependency versions.
- Dependency proposal: `serde_json`, `sha2 = 0.10.9`, `unicode-segmentation` 1.x, optional `rusqlite = 0.41.1`, `default-features = false`, features `bundled`, `limits`, `hooks`, via crate feature `sqlite`; Windows `windows-sys = 0.61` features `Win32_Storage_FileSystem` and `Win32_Foundation`. Lead owns manifest, lock, resolution, notices and checks.

## Limits and integration

1. The opaque cursor is in-memory and is not restart-persistent. Candidate rescans trade bounded memory for additional I/O; mutation during a multi-pass scan can produce a partial/inconsistent view and requires an upstream generation refresh. No runtime performance measurement has been made. OS directory iteration and volume calls are cooperative, not interruptible deadlines.
2. Full JSONL fingerprints consume the shared byte budget on each pass; files exceeding it correctly yield partial/unavailable. SQLite edge sampling cannot detect every same-size change in the unsampled interior when timestamps are preserved. Ancestor checks and subsequent opens are separate operations, so this is not a same-user adversarial filesystem sandbox. Retain these limitations in risk review; independently verify source identity before any launch.
3. Native executable trust/profile resolution and activation nonce are lead/server integration responsibilities. Evidence passed to `prepare_resume` must come from that boundary. Active SQLite WAL read-only compatibility remains **NOT_RUN**; no immutable-mode shortcut is used.
4. Clock-driven refresh scheduling, generation management and UI integration are outside this slice. `utc_millis` currently accepts UTC `Z` timestamps (including up to three fractional digits); other timestamp formats sort as unknown. Titles remain sensitive; screening cannot prove the absence of all credentials.
5. No acceptance PASS is claimed until integrated dependency resolution, targeted tests, guardian-protected Windows validation and independent review finish. Exact behavior under filesystem permissions, OS locks, cancellation during SQLite and release build remains unverified.

SHA-256 after final rustfmt:

```text
aabb423a057763ec787b396d1063d80d505f3872508b2da3093488b7014a66a2 crates/crewdesk-sessions/src/discovery.rs
d88b6cb8e4db2173efea1343a2742986a9f9b21227de468511d9ba900605e119 crates/crewdesk-sessions/src/lib.rs
1590c39fee8de8e70489c369a24e04c5d58e23149d4ca9fb42d54e3177a95877 crates/crewdesk-sessions/src/sqlite.rs
3208f6ce5e1439e070fc2f68a4e52e1392a2008f9c96fdb70252120dd0270373 crates/crewdesk-sessions/src/title.rs
61fca272ab359e941717aa7595f959445565033496472ac3b8b75d3e4dc731a1 crates/crewdesk-sessions/tests/sqlite.rs
ba6808ddef722ed308c34657aacd8a955b4ffef967eacd9def13bb2825069467 crates/crewdesk-sessions/tests/synthetic.rs
```

Next owner: lead, to integrate manifest, compile, run focused tests under the stated guardian boundary and arrange one nonauthor review. Fix actual failures and retain the limitations above in the acceptance decision.
