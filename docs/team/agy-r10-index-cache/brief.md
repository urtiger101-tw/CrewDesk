# Brief: make idle recent-session index walks almost free (agy, Gemini 3.8 Flash High)

Role: **Implementer**. First read `D:\CrewDesk\AGENTS.md`, then `D:\CrewDesk\agents\implementer\AGENTS.md`, then `D:\CrewDesk\docs\principles.md`. Claude (pane p1) supervises, accepts, and commits. An independent reviewer reviews your work later.

Communication: do not narrate in the pane. When you finish, print only the AGENTS.md report block.

## Background
- PR #9 (`99e779f`, `ba0ac8f`) slowed the recent-session indexer, which walked about 6.4 GB of conversation stores:
  - one walk every 60 s;
  - an idle cap of 5 min;
  - files are re-parsed only when their (len, mtime) changes.
- Two follow-ups are still open:
  - **F1**: cache the parsed `Entry` values, so unchanged files cost nothing beyond a stat. `Entry` may need `Clone` in `crates/crewdesk-sessions`.
  - **F2**: cache the discovery listings, meaning the directory enumeration per store root, so an unchanged directory tree is not fully re-enumerated. Prefer directory-mtime checks first. Use a file watcher only if it needs no new dependency.

## Goal
In steady state, with no new or changed session files, an idle walk performs no file reads or parses. It does only the minimal stat and directory-mtime checks. When a session file changes, it still appears in the list on the next walk.

## Owned files (only these)
- `src/desktop_sessions.rs`
- `src/desktop_index_worker.rs`
- `crates/crewdesk-sessions/**`
- Your report: `docs/team/agy-r10-index-cache/report.md`

**Do not touch any other file.** Codex is editing these files at the same time:
- `src/clipboard.rs`
- `src/desktop_acme/{app,host,mod,paste,prefs}.rs`
- `src/agent_detection.rs`
- `src/desktop_backend.rs`

If you need a change outside your owned files, stop and report it.

## Hard rules
- No git commands at all.
- No new dependencies. Do not change `Cargo.lock`.
- No protocol change.
- Never build into `target\release`.
- Never stop or restart the running CrewDesk.
- Use `--target-dir D:\CrewDesk-agy-target` for every cargo command, so you do not lock Codex's builds.
- Before you run cargo, clear the inherited `CREW*` and `CREWDESK*` environment variables.

## Acceptance
- Unit tests:
  - an unchanged tree causes zero parses;
  - a changed file is re-parsed;
  - a new file is discovered;
  - a deleted file is removed;
  - a changed directory mtime triggers re-enumeration.
  - Use a counter or hook that runs only under `cfg(test)`.
- A measurement on the real stores, read-only:
  - time an idle walk before your change and after it;
  - count files parsed per walk, before and after;
  - put the numbers in the report.
- Gates, all with `--target-dir D:\CrewDesk-agy-target`:
  - `cargo +1.96.1 fmt --all --check`;
  - `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`;
  - the focused tests;
  - the full isolated suite: `powershell -File D:\CrewDesk\docs\team\codex-round9\ci_env_test.ps1 -Out D:\CrewDesk\docs\team\agy-r10-index-cache\full-suite.log`. That script uses `D:\CrewDesk\target`; run it only after Codex's round 10 has finished. Otherwise mark it NOT_RUN.
- Report: `docs/team/agy-r10-index-cache/report.md`. It ends with the AGENTS.md report block.
