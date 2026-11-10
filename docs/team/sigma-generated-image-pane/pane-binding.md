# Supplemental assignment: pane-bound image preview CLI (Implementer 2)

- Parent brief: `docs/team/sigma-generated-image-pane/brief.md` (read §7 hard rules; they apply here too)
- Role: Implementer (`agents/implementer/AGENTS.md`), second agy instance
- Report: `docs/team/sigma-generated-image-pane/report-pane-binding.md`
- Date: 2026-11-11

## 1. Why

Security review reproduced PATH-based executable shadowing: Sigma finds the preview CLI by PATH,
so a planted `crewdesk-hub`/`crewdesk-cli` earlier on PATH runs instead. Fix: the host hands every
pane an absolute CLI path; Sigma uses only that value and never searches PATH (Sigma side is not
in this assignment).

## 2. Change (only this)

In `src/server/spawn.rs`, `spawn_pane_with_shell`, where `CREWDESK_PANE_ID` and `CREWDESK_SOCKET`
are set (currently lines 88–89):

1. Resolve `crate::brand::cli_executable()` (hub, or the compatibility `crewdesk-cli`; already
   absolute and canonicalized; never PATH).
2. Set `CREWDESK_IMAGE_PREVIEW_CLI` to that path, passed through the same child-path normalization
   used for other child paths (`crate::process_path::for_child`) if needed so a Windows
   `\\?\` canonical prefix does not reach the child.
3. It must be set **after** `apply_pane_env(...)` and `plugin_paths::apply(...)`, so it supersedes
   both the inherited server environment and any pane/workspace-configured value.
4. If resolution or normalization fails: **remove** the variable (`env_remove`) so no inherited or
   configured value survives, log once via `crate::log!("pane {id}: ...")`, and still spawn the
   pane. Never fall back to a bare name or PATH lookup.

Keep it small: put steps 1–4 in one private helper (for example
`fn bind_image_preview_cli(cmd: &mut CommandBuilder, resolved: anyhow::Result<PathBuf>)`) so tests
can drive it without spawning a PTY.

## 3. Owned files (exclusive)

- `src/server/spawn.rs` and a new `#[cfg(test)]` module inside it (or a new
  `src/server/spawn/tests.rs` declared from `spawn.rs`).

Not owned: everything else, including `src/server/tests.rs`, `src/brand.rs`,
`src/process_path.rs`, `src/workspace.rs`, Sigma, and all files of the first implementer's scope
in `brief.md` §5. Do not change the first implementer's scope or files.

## 4. Required tests (new, local)

1. An inherited value (`cmd.env("CREWDESK_IMAGE_PREVIEW_CLI", "evil")` set before the helper) is
   replaced by the resolved absolute path.
2. A pane-configured value passed through `apply_pane_env` is replaced likewise.
3. The value is absolute and equals the (normalized) `cli_executable()` result; no `\\?\` prefix
   on Windows.
4. A resolution error removes the variable (`get_env` returns `None`), no bare-name fallback.

## 5. Hard rules

- Edit only owned files. No Git (add/commit/stash/checkout/switch/reset/restore), no push.
- Do not dispatch other agents. No new dependencies.
- If the change cannot be done inside `spawn.rs` alone, stop and report instead.

## 6. Checks

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 test --locked --lib server::spawn
```

Paste exact commands and pass/fail counts. Do not run full `cargo test` outside an isolated
environment.

## 7. Report

Write `report-pane-binding.md` ending with the standard block from the root `AGENTS.md`
(Agent Role … Handoff Notes).
