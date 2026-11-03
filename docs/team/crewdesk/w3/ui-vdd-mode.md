# W3 virtual display mode helper

`target/crewdesk-evidence/ui-polish/vdd-mode.ps1` provides a bounded Windows helper for the nonprimary `\\.\DISPLAY5` display. It uses `EnumDisplayDevicesW` and `EnumDisplaySettingsExW` to identify and snapshot the display, then calls `ChangeDisplaySettingsExW` for explicit mode changes. It refuses an absent, unattached, or primary DISPLAY5 and has no parameter for selecting another display.

Use one fresh state path under the run's private `CREWDESK_HOME` directory. Snapshot it before trying any resolutions, and call Restore in the caller's `finally` block:

```powershell
$state = Join-Path $env:CREWDESK_HOME 'display5-original.json'
& .\target\crewdesk-evidence\ui-polish\vdd-mode.ps1 -Action Snapshot -StateFile $state
try {
    & .\target\crewdesk-evidence\ui-polish\vdd-mode.ps1 -Action Set -StateFile $state -Width 1600 -Height 900
}
finally {
    & .\target\crewdesk-evidence\ui-polish\vdd-mode.ps1 -Action Restore -StateFile $state
}
```

`Snapshot` creates the state file and refuses to overwrite an existing snapshot. The JSON records schema version 1, the fixed device name, current width/height, bits per pixel, display frequency, orientation, and desktop position. `Set` requires that state file, accepts width `320..16384` and height `200..16384`, and emits one compact JSON object with exactly `Supported`, `Width`, `Height`, and `Error`. Width and height in that result are the requested values; `Supported` is true only when both the `CDS_TEST` check and the explicit mode change succeed. A rejected or failed Set still returns the four-field result with `Supported: false` and an error string. `Restore` tests and reapplies the saved mode, including its original desktop position.

The mode change is deliberately opt-in: Snapshot only reads the current mode; Set and Restore are the only actions that apply one. The helper does not enumerate arbitrary adapters or claim that a device's driver is virtual based on a label; its safety boundary is the exact `\\.\DISPLAY5` identity plus the nonprimary/attached checks. Source inspection and syntax/interop compilation do not establish that this device is present or prove that a live mode change and restore succeed.
