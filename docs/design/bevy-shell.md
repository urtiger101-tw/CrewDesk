# Bevy desktop shell (`crewdesk-bevy`)

Status: optional second frontend, alongside the default Slint shell
([slint-shell.md](slint-shell.md)). Same daemon, same `crewdesk-grid` 1.0 protocol,
same `DesktopBackend`, profile and `crewdesk-*` isolation; only the renderer differs.

Bevy **0.19.1** (`bevy` 0.20 needs rustc 1.97.1; this repo pins 1.96.1).

![Bevy shell, offscreen render of the sample frame](bevy-shell.png)

## Build and run

| GUI | Command |
|---|---|
| Slint (default) | `cargo run --bin crewdesk` |
| Bevy | `cargo run --features bevy-desktop --bin crewdesk-bevy` |
| Bevy, software GL / VMs | `cargo run --features bevy-gles --bin crewdesk-bevy` |
| Bevy only, no Slint | `cargo build --no-default-features --features bevy-desktop --bin crewdesk-bevy` |

Features: `desktop-core` (backend, session index, lifecycle; no toolkit),
`desktop` = core + Slint (default), `bevy-desktop` = core + Bevy, `bevy-gles` adds
wgpu's GL backend. `cargo check --no-default-features` builds neither GUI.

Bevy features used: `default_app std bevy_winit default_font multi_threaded x11
ui_api ui_bevy_render system_font_discovery`. No audio, gamepad/udev, 3D, scenes,
picking or Wayland (Linux runs through X11/XWayland; `wayland-sys` needs libwayland
headers at build time). Windows uses DX12/Vulkan, macOS Metal.

## Boundaries

- `src/desktop_view/` is the toolkit-neutral layer both shells share: the
  controller (`App`: intents -> `GuiAction`), cell-run coalescing (`grid`), xterm
  palette, and `panes::PaneView`. The Slint shell re-exports it; behaviour there
  is unchanged.
- One daemon, one protocol. Both shells use the same Windows single-instance guard,
  so launching one while the other runs raises the running window.
- Event driven: the backend's repaint callback raises a flag and sends
  `WinitUserEvent::WakeUp`; winit runs `UpdateMode::reactive` (500 ms focused,
  2 s unfocused fallback), never a continuous frame loop.
- Terminal grid: one absolutely positioned text node per coalesced run (same rules
  as Slint: style runs, wide glyphs alone, blank default cells dropped), a
  background only where a run has one, plus cursor and IME preedit. Rebuilt only
  when the controller state changes.

## Modules (src/desktop_bevy/)

| File | Role |
|---|---|
| `mod.rs` | `Options`, app assembly, window, reactive winit settings, `run` |
| `state.rs` | `Controller` (mutex around the shared `App`), `Wake`, `ViewDirty`, `ShellUi` |
| `theme.rs` | glass fills, sheen, brushed-metal gradients, glows, shadows, cell metrics |
| `widgets.rs` | bundle builders: glass panel, metal button, chip, dot, labels, fonts |
| `chrome.rs` | static layout: titlebar, tab strip, sidebar, workspace, status bar, overlay |
| `view.rs` | rebuild tabs, lists, panes, dialogs, status and captions on change |
| `panes.rs` | glass pane cards placed by the daemon layout, header, terminal area |
| `terminal.rs` | run/cursor/preedit nodes, cell <-> pixel mapping |
| `sidebar.rs`, `dialogs.rs` | agent and recent rows; rename and about dialogs |
| `actions.rs` | `Action` component, press -> controller, metal hover feedback |
| `input.rs`, `keyboard.rs` | Bevy `Key` -> `TerminalKey`; text and IME commits -> `TextCommit` |
| `pointer.rs` | mouse buttons and wheel over a pane -> pointer / history |
| `sync.rs` | backend poll, workspace size -> daemon viewport |
| `lifecycle.rs` | repaint wake-up; Windows activation hook |
| `world_tests.rs`, `snapshot.rs` | headless ECS tests; offscreen GPU render (opt-in) |

## Visual language

Dark navy backdrop with two radial ambient glows; frosted panels (tinted
translucent fill, hairline light edge, top sheen, soft drop shadow, 16 px radius);
brushed-metal buttons with the 48/52 % specular break (dark, hover, accent, silver
brand plate). Bevy blends in linear space, so glass uses a dark blue tint instead
of Slint's white 6 % wash to read the same.

## Tests

- `cargo test --features bevy-desktop --lib desktop_bevy desktop_view`: key/IME
  mapping, cell geometry, layout percentages, viewport sizing, and a headless ECS
  run (no window/GPU) that builds the UI from the sample frame and checks a tab
  press sends `SwitchTab`.
- Offscreen render: `CREWDESK_BEVY_SNAPSHOT_OUT=/tmp/bevy.ppm cargo test --features
  bevy-gles --lib desktop_bevy::snapshot` (skips without the variable; needs a GPU
  or software GL, e.g. `LIBGL_ALWAYS_SOFTWARE=1 WGPU_BACKEND=gl`).

## Gaps

- Not interactively verified: no click/typing session was possible on the build
  box (the GL surface on Xvfb offers no present mode); only offscreen renders.
- IME: uses winit `Ime` events with `ime_enabled`; the candidate window position
  (`ime_position`) is not yet set to the cursor. Raw key text is dropped in frames
  where the IME commits, to avoid double input; untested with Windows TSF / Bopomofo.
- No clipboard paste (Ctrl+V reaches the terminal as ^V), no copy mode, palette,
  prefix bindings or toolbar controls (same gaps as the Slint shell, plus paste).
- Cell metrics are fixed (8.4 x 18 px at 14 px); fonts with a different advance
  drift within long runs. CJK falls back through the system font database.
- Windows activation un-minimizes and requests focus; Windows foreground rules
  may still only flash the taskbar.
