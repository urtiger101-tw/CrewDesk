# CD-PREFIX-COMPAT — native support for the remaining default prefix bindings

Owner request 2026-11-04: continue CrewDesk development with two sigma workers
(token-plan deepseek-v4.1-flash-1017, effort high). Lead: Claude.

## Goal
Close the documented W3 gap "unsupported original prefix operations" for the
default bindings that still resolve to `GridControlAction::Unavailable` in
`src/server/desktop.rs::control_action`:

| Key | Command | Target behavior |
|---|---|---|
| `,` | rename-window | GUI rename prompt for the tab of the target pane |
| `$` | rename-session | GUI rename prompt for the workspace of the target pane |
| `?` | list-keys | GUI overlay listing prefix + effective bindings |
| `&` | confirm-before kill-window | Core, always confirmed (like kill-pane) |
| `Tab`/`a`, `BTab` | next-attention [-p] | Core: focus next/previous pane needing attention (same order as the TUI) |
| `(` `)` | switch-client -p/-n | Core if it maps cleanly onto the client's workspace selection; otherwise Unavailable with a specific reason |
| `r` | source-file | Core: reload the private CrewDesk daemon config, then republish controls |
| `:` | command-prompt | stays Unavailable: "CrewDesk does not accept arbitrary commands" |
| `R` | resume-pane | stays Unavailable: "Use the Recent sidebar to resume a session" |

## Frozen contract (lead-owned, already committed — do NOT edit `src/desktop_protocol.rs`)
- `GridControlAction::Rename { target: RenameTarget }`, `RenameTarget::{Window, Session}`
- `GridControlAction::ListKeys` (GUI-local, uses `GridControls::bindings`)
- `GridAction::RenameTab { tab_id, name }`, `GridAction::RenameWorkspace { workspace_id, name }`
- `validate_display_name(name)` + `MAX_DISPLAY_NAME_BYTES = 64`: GUI checks before
  sending; daemon re-checks (authoritative).
- Placeholders marked `CONTRACT PLACEHOLDER` exist in `src/server/desktop.rs` and
  `src/desktop_ui.rs`; the owners replace them.

## Ownership (one file one owner)
- **S (server worker, pane p4)**: `src/server/desktop.rs` only (code + its tests).
- **U (UI worker, pane p5)**: `src/desktop_ui.rs` and `src/desktop_backend.rs` only (code + their tests).
- Anything else (protocol, i18n tables, docs, CHANGELOG, other modules): ask the lead
  in your report instead of editing.

## Hard rules
- Work only in your own worktree. Do NOT run git add/commit/push/checkout/stash/reset/rebase.
- Never connect to, start against, or stop the live Crew daemon (`crew-eda.sock`, `D:\Crew\...\crew.exe`).
  Do not run `crew`, `crewdesk`, the GUI, installers or scripts/*.ps1. No real agent/account/provider calls.
- Allowed commands: `cargo fmt --all`, `cargo check --all-targets --locked`,
  `cargo clippy --all-targets --locked -- -D warnings`, and focused unit tests
  `cargo test --locked --lib -q -- <your module filter>` (S: `server::desktop`, U: `desktop_ui desktop_backend`).
  The full suite runs only under the lead's guardian.
- Keep existing behavior and tests; do not delete or weaken assertions. No new dependencies.
- Security: names are display-only; never build commands or paths from them.
  Keep composition/IME, stale-target (revision/epoch/stable-ID) and confirmation safeguards.

## S tasks (server)
1. `control_action`: map RenameWindow/RenameSession -> `Rename{..}`, ListKeys -> `ListKeys`,
   KillWindow -> Core with `confirmation = true`, NextAttention, SourceFile (and SwitchClient
   if feasible) -> Core; CommandPrompt / ResumePane -> Unavailable with the reasons above.
2. `InvokeControl` execution: implement the new Core commands with the same semantics as the
   TUI/daemon command path (reuse existing helpers; find how the TUI executes them). Scope every
   mutation to the invoking client's workspace and stable IDs; stale -> `GridError::StaleTarget`.
3. `RenameTab` / `RenameWorkspace`: `validate_display_name`, resolve by stable ID (stale ->
   StaleTarget), apply through the same code path as the JSON `tab rename` / `workspace rename`
   API so persistence and events stay consistent; republish frame metadata.
4. Tests in the module's test section: mapping table for every default binding above; rename
   valid/invalid/stale; kill-window requires confirmation; next-attention order; source-file
   republishes controls.

## U tasks (UI)
1. `desktop_backend.rs`: add `GuiAction::RenameTab { tab_id, name }` and
   `GuiAction::RenameWorkspace { workspace_id, name }` mapped to the new `GridAction`s
   (follow how `NewTab`/`Layout` are mapped, including the action-kind name).
2. Rename prompt: on `Rename { target }`, resolve the target pane's tab / workspace from the
   latest frame (`TabMeta` / `WorkspaceMeta`); open a modal with a TextEdit prefilled with the
   current name; Enter submits only when `validate_display_name` passes and no IME composition is
   active (follow the existing search field `return_key(None)` approach); Esc / Cancel closes;
   show validation errors inline. The modal owns keyboard input (terminal receives nothing).
   Labels in zh-TW and en following the existing language selection.
3. List-keys overlay: show the prefix and every binding from `GridControls` (key, localized label,
   Unavailable entries dimmed with their reason), scrollable, Esc closes.
4. Headless tests following the existing desktop_ui test patterns: modal open/prefill/submit/
   cancel/invalid name/composition-blocks-submit, overlay lists bindings and closes.

## Report (print in chat when done)
Files changed; per task what was done or why not; new test names; each allowed command with its
final result line; deviations and anything you needed outside your files.
