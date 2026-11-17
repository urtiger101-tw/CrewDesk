# Desktop follows hub focus across workspaces — 2026-11-17

## Goal
When a hub command explicitly moves focus to a pane/workspace in a *different* workspace, native desktop
viewers that follow the shared workspace must switch to it. Background creation must not move them.

Owner decision (option 1): follow on explicit focus only.
- Follow: `pane focus <id>`, `pane focus --direction` (same workspace anyway), `agent focus`, `workspace focus`,
  `new` without `-d` (if it goes through a path that focuses), `pane split --focus` / tab/workspace create with focus
  when the result lands in another workspace.
- Do NOT follow: `new -d`, `pane split --no-focus`, any background creation, autofocus internals (already handled).

## Root cause (verified by supervisor)
- Desktop viewers keep their own `desktop.clients[..].workspace`.
- Only `State::switch_session` (src/server/control.rs:6) calls `desktop.shared_workspace_changed(previous, selected)`, and it
  needs a TUI client id. With no TUI client attached, API focus paths (`State::focus_pane` src/server/panes.rs:7,
  `focus_workspace` src/workspace.rs ~466, `focus_agent` src/api/agent.rs:416, `focus` src/api/pane/layout.rs:190) never move the desktop.
- Native follower semantics already exist: `Hub::shared_workspace_changed` moves clients whose workspace == previous shared
  workspace and that have no composition; desktop `select_workspace` (src/server/desktop/action/workspace.rs) is the model.

## Design guidance
- Add one State-level helper, e.g. `State::follow_workspace(&mut self, target_si)`, that computes the previous shared workspace
  (the same way `select_workspace` does: `target_session(None)`), and if it differs from the target calls
  `self.desktop.shared_workspace_changed(previous_id, target_id)`. TUI clients keep their existing behaviour (don't double-switch).
- Call it from the explicit-focus API paths only. Keep `focus_pane` itself unchanged if other internal callers rely on it not moving viewers
  (check every caller with rg/Odin before deciding).
- Viewers with a composition (independently attached) must not move — that's the existing policy.
- No wire/serde/CLI changes.

## Tests (required)
- Desktop-only (no TUI client): `pane focus` on a pane in another workspace moves a following native viewer's workspace; a viewer with
  composition stays.
- `workspace focus` with no TUI client moves the following viewer.
- `pane split --no-focus` / `new -d` into/as another workspace does not move the viewer.
- Existing tests unchanged unless a named expectation legitimately changes (explain).

## Rules
Read AGENTS_bak.md and agents/implementer/AGENTS.md. No git state changes. Edit only src/** files needed for this (list them).
Odin CLI wrapper available: bash C:/Users/steven/AppData/Local/Temp/claude/5407c014361dc4c1/a76c06d2-e573-4105-a01b-4d9dd84b322e/scratchpad/odin.sh <tool> '<json>' (see docs/team/odin-audit-20261117/brief.md).
IMPORTANT build-cache note: shared target/ has produced stale results; run checks with CARGO_TARGET_DIR=target/follow-verify
(fresh) and confirm "Compiling crew" appears. Toolchain: cargo +1.96.1-x86_64-pc-windows-msvc.
Checks: fmt --all --check; clippy --locked --workspace --all-targets -- -D warnings; test --locked -p crew --lib (whole lib; report counts).
Final message: plan, files/functions changed, tests added, exact results, anything not done, shared report block.
