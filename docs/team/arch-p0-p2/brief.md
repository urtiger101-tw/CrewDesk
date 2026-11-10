# Architecture P0–P2 — shared brief

Goal: land the architecture items below on branch `refactor/architecture-p0-p2`. User-visible behaviour, wire formats, CLI output and state-file format stay the same unless your task says otherwise.

Background (read-only): `result_20261110_072251.md`, `AGENTS.md`, `docs/principles.md`.

## Task owners

Each agent owns only the files listed for its task. It may edit `Cargo.toml`, `Cargo.lock` or `src/lib.rs` only when its task says so; the lead merges those.

| Task | Owned files | Work |
|---|---|---|
| T1 hub-grid split | `src/server/desktop.rs`, new `src/server/desktop/**` | Split `fn action` (about 1,080 lines) into per-domain handler modules; `action` keeps only the dispatch. Move the inline test module (from line 3038) to `src/server/desktop/tests.rs`. Split `attach` and `capture` into focused helpers where that needs no behaviour change. |
| T2 GUI backend split | `src/desktop_backend.rs`, new `src/desktop_backend/**`, `src/desktop_acme/host.rs`, new `src/desktop_acme/host/**` | Split `Backend::send` (about 460 lines) by `GuiAction` domain and `reader` (267 lines) into helpers. Move tests of both files to `tests.rs` submodules. Split `Host::run_action` by domain. `host.rs` production code ends under 800 lines if that is reachable by moving whole `impl` groups into submodules. |
| T3 server core | `src/server.rs`, new `src/server/exec.rs`, `src/server/conn.rs`, `src/server/spawn.rs` or similar | Split `State::exec`, `handle_conn`, `spawn_pane_with_shell` and move groups of `impl State` methods into domain files. Make `State` fields `pub(crate)` (`State` is not part of the public API). In the housekeeping loop in `run()`, apply the 8 ms coalescing sleep only when a notification arrived, not after a `recv_timeout` timeout. |
| T4 hermetic tests | `tests/common/**`, test modules that need it, `src/brand.rs` test-only code, `src/ipc.rs` test-only code, `docs/local-validation.md` | Make `cargo test --workspace` pass with no `CREWDESK_*`/`CREW_*` variables set. See "T4 details". Production defaults stay the same. |
| T5 P2 chores | `src/persist/**`, new `src/logging.rs`, `src/lib.rs` (only the `log!` macro and `mod logging;`), `deny.toml`, `.github/workflows/release.yml`, new `.github/workflows/pr-gate.yml`, `.gitignore`, `scripts/` moves, new `vendor/vt100/CREWDESK-PATCHES.md` | See "T5 details". |
| T6 proto crate | new `crates/crewdesk-proto/**`, `src/desktop_protocol.rs`, the `Dir` definition in `src/layout.rs`, the `Snapshot` DTOs in `src/subagent.rs`, `Cargo.toml`, `Cargo.lock`, `src/lib.rs` (only the `desktop_protocol` line and re-exports) | See "T6 details". |

### T4 details

- Lead runs give the failure list; read `docs/team/arch-p0-p2/baseline-hermetic-failures.md` first.
- Tests must get private homes, sockets and config from a shared helper in `tests/common` or from `cfg(test)` defaults. Do not add required dependencies.
- A test that truly needs an external tool or a packaged binary must locate it itself (for example with `env!("CARGO_BIN_EXE_...")`) or skip with a visible message; a silent pass is not allowed.
- No test may connect to the default socket of the real user.

### T5 details

1. Persist migration chain. `src/persist/snapshot.rs` rejects any `version != 1`. Add a `migrate(raw: serde_json::Value) -> Result<Snapshot, String>` step with an ordered list of migrations (empty apart from v1 today), keep the rejection of versions newer than `VERSION` with a clear message, and add a v1 fixture test under `tests/fixtures` or the persist tests. The v1 file format does not change.
2. Logger. Replace the body of `log!` with a call to `$crate::logging::write(format_args!(...))`. `logging.rs` holds one lazily opened append handle behind a `Mutex` (lock with poison recovery like `api::lock`), keeps today's line format `[<epoch ms>] <message>`, and rotates once to `<log>.1` above 8 MiB. If `$CREWDESK_LOG` is not set, nothing is written, as today. Log calls must never panic.
3. `deny.toml` for `cargo-deny`: advisories, licences matching the crates in `docs/design/dependency-license-inventory.json`, `sources` allowing crates.io and the AcmeUI git repo. Do not add it to required checks.
4. `release.yml`: add a SHA-256 checksum file next to the release artefacts if it is not already produced.
5. `pr-gate.yml`: fmt, clippy and Linux portable-core tests on `pull_request`, with the job guarded by `if: vars.CREWDESK_PR_CI == 'true'`, so no hosted minutes are spent until the owner sets that variable. Pin actions by SHA like `ci.yml`. Do not change the triggers or guards in `ci.yml`.
6. `.gitignore`: add `/result_*.md`. Move `scripts/swap-release-20261109.ps1`, `scripts/swap-release-20261109-hub.ps1` and `scripts/smoke_temp.py` to `scripts/archive/` with `git mv` semantics only if nothing outside `docs/team` references them; otherwise leave that file and report it. Leave untracked files alone.
7. `vendor/vt100/CREWDESK-PATCHES.md`: list every difference from upstream vt100 0.16.2. Get upstream from the cargo registry cache or by downloading the crate into a new empty scratch directory, and diff it. Do not build or run downloaded code.

### T6 details

- New crate `crewdesk-proto`, `publish = false`, dependencies limited to what `desktop_protocol` needs (`serde`, `serde_json` if needed).
- Move `src/desktop_protocol.rs` to `crates/crewdesk-proto/src/desktop_protocol.rs`, split its tests to their own file. `crate::layout::Dir` and the subagent `Snapshot` DTO tree move to the new crate, and the old paths stay valid through `pub use`. A root-crate `impl` on a moved type must become a free function or extension trait, or the method moves with the type.
- `src/lib.rs` keeps `crate::desktop_protocol` working with `pub use crewdesk_proto::desktop_protocol;`, so other modules need no edits. A test that needs `crate::proto` moves to the root crate.
- Add the crate to `workspace.members` and `default-members`. `--locked` must keep working after the lead takes your `Cargo.lock`.

## Hard rules

- Work only in your own git worktree. Never run `git add`, commit, stash, checkout, switch, reset, rebase, clean or restore.
- Edit only your owned files. If you need a change elsewhere, stop and report it.
- No new required dependency, apart from the T6 path crate.
- Do not change behaviour, error text, wire format or public CLI. Keep each split a move; do not rewrite logic as you move it.
- Keep functions under 50 lines where the split is natural and files under 800 lines; do not contort code to reach a number.
- Do not start, stop or connect to a real CrewDesk daemon. Never run a bare `cargo test`: it can reach the live daemon socket.
- Do not touch `target/` of `D:\CrewDesk`, and do not run `D:\CrewDesk\target\release\*`.

## Checks

Use your own target directory `D:\crewdesk-target\<task>` (for example `D:\crewdesk-target\t1`). The runner is:

`pwsh -NoProfile -File C:/Users/eda/AppData/Local/Temp/claude/3f00cc53e7ac2bb3/9f78835a-0502-464b-b84e-26b1fa525e27/scratchpad/ci_env.ps1 -Root <your worktree> -Target D:/crewdesk-target/<task> -Out D:/crewdesk-target/<task>.log -Mode full`

- `-Mode full` runs fmt, clippy `-D warnings`, build and the full test suite in a private environment. A full run can take over 10 minutes, so run it in the background and read the log.
- `-Mode test -CargoArgs "--lib server::"` runs a filtered set while you iterate.
- `-Hermetic` (T4 only) removes every `CREWDESK_*` variable and uses a throwaway user name.
- Acceptance: `RESULT=PASS` from `-Mode full`; the test count is not lower than baseline unless a test legitimately moved and still runs.

## Report

End with this block, in your final message and in `docs/team/arch-p0-p2/report-<task>.md` inside your worktree:

```text
Agent Role:
Instruction File:
Assigned Task:
Files Modified:
Tests Executed:
Verification Results:
Unresolved Issues:
Handoff Notes:
```

State PASS, FAIL, BLOCKED or NOT_RUN for each check, with the log's final `RESULT=` line and the number of tests passed.
