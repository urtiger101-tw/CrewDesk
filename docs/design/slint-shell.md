# Slint desktop shell

Status: replaces the eframe/egui 0.33.3 + wgpu desktop. Supersedes the toolkit
choice in [crewdesk-spec.md](crewdesk-spec.md) (section "Select eframe/egui");
everything else there (daemon authority, `crewdesk-grid` 1.0 framing, isolation) stands.

## Boundaries

- The daemon still owns ConPTY/PTY, VT100 state and layout. The shell renders
  validated `GridFrame`s and forwards input as `GuiAction`s through the unchanged
  `DesktopBackend` (`src/desktop_backend.rs`, `crewdesk-grid` 1.0, 1 MiB frames).
- No second IPC protocol. `src/desktop_model.rs` holds the toolkit-neutral state
  and action types that used to live in `desktop_ui.rs`.
- Refresh is event-driven: the backend worker calls the repaint callback, which
  wakes the UI thread (`upgrade_in_event_loop`); there is no polling loop.
- Windows keeps the single-instance guard (`desktop_lifecycle.rs`), now raising
  the Slint window. Other platforms open the same shell without the guard.

## Modules

| `.slint` (ui/) | Role |
|---|---|
| `theme.slint` | `Theme` global: glass fills, sheen, brushed-metal gradients, state colours, radii, fonts |
| `models.slint` | view structs and the `AppState` (host -> UI) / `AppLogic` (UI -> host) globals |
| `main.slint` | `MainWindow`, cell-size probe, ambient backdrop glows, composition |
| `components/glass.slint` | `GlassPanel`: translucent fill, sheen, hairline bevel, soft shadow, focus glow |
| `components/metal-button.slint` | `MetalButton`: brushed-metal pill with specular edge |
| `components/status-chip.slint` | state chip with glowing dot |
| `components/titlebar.slint`, `tab-strip.slint` | header, tabs (double-click renames), actions, AutoFocus toggle |
| `components/sidebar.slint`, `agent-list.slint`, `recent-list.slint`, `section-title.slint` | workspaces, layouts, agent status board, resumable sessions |
| `components/workspace-view.slint`, `pane-frame.slint`, `terminal-view.slint` | daemon layout rectangles, glass pane frames, cell-grid renderer |
| `components/terminal-input.slint` | key capture plus hidden `TextInput` for IME |
| `components/statusbar.slint`, `dialogs.slint` | connection/AutoFocus/notice strip, quit and rename modals |

| Rust (src/desktop_slint/) | Role |
|---|---|
| `mod.rs` | `Shell`: window, fonts, repaint wake-up, activation hook |
| `app.rs` | re-exports the shared controller (`src/desktop_view/controller.rs`, also used by the Bevy shell) plus the Slint key adapter |
| `bridge.rs` | `GuiState` -> `AppState` models |
| `wiring.rs` | `AppLogic` callback registration |
| `grid.rs` | re-exports `desktop_view::grid`: cell rows -> styled runs (wide cells kept on the grid) |
| `palette.rs` | shared xterm 256-colour mapping (`desktop_view::palette`) + Slint colour |
| `input.rs` | Slint key events -> `TerminalKey` chords |
| `snapshot.rs` | headless software-renderer test of the whole shell |

## Visual language

Dark workspace backdrop with soft radial glows; panels are frosted glass
(translucent fill, top sheen gradient, 1 px outer edge and inner bevel, drop
shadow). Slint has no backdrop blur, so the frost is layered translucency, not a
real blur. Buttons and pane headers use vertical brushed-metal gradients with a
specular top line. Radii: 6 / 10 / 16 px. Focused panes glow accent blue, or
amber when blocked.

## Input

Special keys and Ctrl/Alt chords are captured before children and forwarded.
Printable text goes to a hidden `TextInput`, so the platform IME composes and
commits natively; commits become `TextCommit` (or `Paste` when multi-line/long).
Ctrl+V pastes through that field. The GUI does not yet send `Composition`
state to the daemon and has no local selection/copy mode.

## Licensing

Slint is used under the Slint Royalty-free Desktop, Mobile, and Web Applications
License 2.0, which requires attribution: the About dialog (ⓘ in the title bar)
shows the `AboutSlint` widget, and the status bar also says "Built with Slint".

## Known gaps vs the egui shell

Command palette, prefix-key bindings and configured toolbar controls
(`InvokeControl`), local copy mode/selection, light theme toggle, saved window
preferences, workspace rename. The daemon APIs for these are unchanged.
