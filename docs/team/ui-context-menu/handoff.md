# New pane button and context menus

User request: add a visible New pane button and app right-click actions. User chose
right-click menus (copy/paste/pane operations) while keeping Ctrl+V paste.

Owner: main implementer. Scope: desktop Acme chrome/menu/model/canvas, host event
routing/actions/clipboard, App clipboard target, existing GUI action/backend
mapping for targeted pane creation, associated focused tests, this task folder.
Preserve all prior AutoFocus/colour/radius work and unrelated untracked files.

Plan: reuse the existing popup menu drawing, keyboard handling and confirmations;
add an explicit toolbar button; contextual pane/tab/background menus. Bind pane
operations and clipboard requests to the clicked pane rather than asynchronous
focus state. No daemon wire-protocol change, no service restart, no git mutation.

Acceptance: one click creates one pane; right-click opens a menu without pasting
or sending terminal mouse input; copy/paste target the clicked pane; tab rename
and close use existing flows; Escape/outside click dismiss menus; popup bounds
and toolbar controls fit the minimum supported window in both languages.
Run focused tests, fmt/clippy, one independent review and build the candidate.

## Implemented behavior

- The titlebar has a persistent `+ Pane` / `+ 窗格` button, separate from the
  existing new-tab `+`. The layout reserves its width before allocating tabs.
- Right-click the terminal body/header or an agent row for Copy, Paste, New pane
  here, and Close pane. Copy is enabled only for that pane's nonempty selection.
- Right-click a tab for New tab, Rename tab, Close tab; existing close dialogs
  retain confirmation. Blank workspace space offers new pane/tab, AutoFocus,
  sidebar visibility, and settings. The Windows titlebar system menu is preserved.
- Existing popup Escape/arrows/Enter/outside-click behavior is reused. Opening
  the context menu does not focus another pane, paste, or emit terminal mouse input.
- `NewPaneAt` maps a specific pane to the existing daemon NewPane action;
  the protocol is unchanged. Text clipboard requests now carry `GridTarget`,
  including image/file fallback to text, so context paste does not depend on
  asynchronously changing active focus. Ctrl+V, bracketed paste and image/file
  routing are preserved.

## Verification (2026-11-10)

| Check | Result | Evidence |
| --- | --- | --- |
| Initial right-click regression | Expected FAIL | `right click opens a context menu`; 0 passed, 1 failed; `target/ui-context-red.log` |
| `cargo +1.96.1 test --locked -p crew --lib desktop_` | PASS | 455 passed, 0 failed, 2 ignored; 21.30s; `target/ui-context-tests.log` |
| `cargo +1.96.1 fmt --all --check` | PASS | exit 0 |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS | exit 0; 17.71s; `target/ui-context-clippy.log` |
| Independent review | APPROVE | `review.md`, with independent focused tests and Odin limitations |
| `git diff --check` | PASS | no whitespace errors |
| Native desktop tool capability | BLOCKED | Fresh `agent-desktop status`: PERM_DENIED, private file DACL grants an untrusted principal |
| Actual GUI right-click / OS clipboard / visual acceptance | NOT_RUN | Native tool unavailable. Unit event/scene tests are not live GUI evidence. |
| Hosted CI / full workspace suite | NOT_RUN | Focused local validation only |

The two existing ignored tests are manual OS clipboard image smoke and a real
session-store baseline measurement. They are not counted as passed tests.
Human: simulated pointer/menu flows and bilingual minimum-window bounds pass;
live GUI acceptance remains open. Agent: typed action mapping/target tests pass.
Control: close confirmation is preserved; no global settings, services, commits
or remote resources changed.

## Build / handoff

`cargo +1.96.1 build --locked --release --bin crewdesk` compiled and linked the
new GUI, but exited 101 when Cargo tried to replace the running top-level
`target/release/crewdesk.exe`: access denied, OS error 5. This command is not
reported as PASS. The linked output is `target/release/deps/crewdesk.exe`,
23,104,000 bytes, timestamp 2026-11-10 13:59:39 +08:00.

The linked candidate was copied without disturbing the running application to:
`D:/CrewDesk/target/ui-context-menu-20261110-135939/crewdesk.exe`.
SHA-256: `05990C681D5C76F572C8340F376E624D9C0827CD3AE51220D6CF69F1A73AF633`.
Its `--version` check returned `crewdesk-hub 0.9.0`; the binary contains the new
`New pane here` and `Rename tab` labels. These prove artifact provenance/startup
in CLI mode, not live GUI acceptance. The candidate folder also contains the
existing release `crewdesk-hub.exe`, `crewdesk-cli.exe`, and `crew.exe`; those
unchanged companion binaries were copied, not rebuilt.

A live inventory shows the owner's running GUI still uses
`target/release/crewdesk.exe` (PID 38576). No running process was restarted or
terminated by this task. Close the current GUI and open the candidate executable
to apply the change; the daemon wire protocol is unchanged. No commit or push.

Agent Role: Implementer (main agent)
Instruction File: agents/implementer/AGENTS.md; root AGENTS.md; user Fix-First instructions
Assigned Task: Visible New Pane button and right-click context menus; preserve Ctrl+V
Files Modified: 17 Rust source/test files in the scope above; this handoff; reviewer owns review.md
Tests Executed: RED regression; 455 passing focused desktop tests, 2 existing ignored; fmt; clippy; candidate --version and SHA-256; independent reviewer checks
Verification Results: Source/test checks PASS; review APPROVE; linked candidate packaged; Cargo final-path replacement BLOCKED by running executable
Unresolved Issues: Native GUI and OS clipboard acceptance NOT_RUN due desktop tool DACL error; hosted CI/full suite NOT_RUN
Handoff Notes: Candidate ready in separate folder; running GUI/hubs preserved; no git mutation
