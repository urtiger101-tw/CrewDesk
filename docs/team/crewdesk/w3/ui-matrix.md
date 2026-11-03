# CrewDesk UI screenshot matrix runner

Source helper: `matrix.ps1`. This is a source-only handoff; no GUI process, display mode, screenshot, CLI request, or server was run while writing it.

## Invocation

Run from the reviewed guardian shell that already sets `CREWDESK_HOME` and `CREWDESK_SOCKET`:

```powershell
& 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' -NoLogo -NoProfile -ExecutionPolicy Bypass -File 'D:\CrewDesk\target\crewdesk-evidence\ui-polish\matrix.ps1'
```

Before writing files or launching anything, the script requires `CREWDESK_HOME` below `D:\CrewDesk\target\crewdesk-evidence\w1-guardian\runs\` and `CREWDESK_SOCKET` matching `crewdesk-test-<32 lowercase hex>` with an optional `.sock` suffix used by the current CLI. It preserves the inherited real `USERPROFILE` and fails if it changes. It removes inherited `CREW_*` and `TMUXLIKE_*` controls from its own process environment, then sets `CREWDESK_SESSION_ROOTS='[]'` and `CREWDESK_NATIVE_NPM_BINS='[]'`.

The only application binaries are `D:\CrewDesk\target\debug\crewdesk.exe` and `D:\CrewDesk\target\debug\crewdesk-cli.exe`. Each launched GUI is tracked by its returned PID. Window enumeration, resize, foregrounding, capture crop, and `WM_CLOSE` target only one visible, unowned top-level window owned by that PID. `WM_CLOSE` is the only close action; the script never force-terminates a process or stops the private daemon.

## Cases and preferences

The eight requested cases are 1920x1080 and 1280x720 physical display modes, each crossed with dark/light and zh-TW/en. Before each launch, the runner writes an eframe RON storage map to the guardian home `desktop.ron`, with the typed value for `crewdesk_preferences_v1`: version 1, requested language and light flag, sidebar enabled, 320-DIP sidebar width, 0.55 split, and privacy enabled. It writes a run-private config with a profile-free Windows PowerShell shell, no persisted pane state, agent detection disabled, and left sidebar.

The VDD mode helper is expected at `D:\CrewDesk-ui-vdd\target\crewdesk-evidence\ui-polish\vdd-mode.ps1`. The runner calls `Snapshot` once before changes, `Set` for each requested physical mode, and `Restore` in `finally`, using a new state file inside the guardian home. It verifies the live DISPLAY5 dimensions independently after each mode request.

If 1280x720 is unsupported or cannot be verified, those four physical-resolution results are marked `PhysicalStatus=NOT_RUN`. The runner still captures a 1280x720 native client window on DISPLAY5. If the display remains 1920 pixels wide, each corresponding case records `DisplayStill1920Window1280=true`; physical and window-size evidence stay separate.

## Capture and evidence

For each case, the runner launches the exact GUI binary, confirms the guardian daemon through the exact private CLI `doctor --json`, and sizes the GUI's native client to the requested pixels. It records the active display mode and bounds, monitor DPI, window DPI, global client rectangle, private socket/daemon PID, mode result, and PNG path in `matrix-report.json`.

The AutoGui CLI path comes from its installed `runtime.json`. Capture uses `autogui-control.exe display capture '\\.\DISPLAY5' <temporary-full-display.png>`. The runner crops that image to the Win32 `GetClientRect` plus `ClientToScreen` rectangle, saves the native client PNG, and deletes the temporary full-display PNG in `finally`.

All output goes under:

```text
<CREWDESK_HOME>\ui-polish-matrix\<UTC-run-id>\
```

Each case has one cropped PNG. `matrix-report.json` says `OverallStatus=CAPTURED` only when it contains eight captured windows; a physical mode can still be `NOT_RUN` if the window-size fallback was captured. VDD restoration failure is reported and exits unsuccessfully. The runner stops only its own private daemon through the scoped CrewDesk CLI after closing its GUI and restoring DISPLAY5.

## Current validation boundary

Only PowerShell source parsing was performed. Runtime matrix, screenshot pixels, display mode support/restoration, UI appearance, DPI, and image dimensions remain `NOT_RUN` until the root runs the helper under the reviewed guardian.
