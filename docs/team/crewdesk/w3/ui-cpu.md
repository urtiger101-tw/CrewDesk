# W3 UI CPU evidence helper

`target/crewdesk-evidence/ui-polish/cpu.ps1` measures the explicitly supplied CrewDesk GUI, private daemon, and four private pane processes. It does not discover a process tree, so the manifest identities must come from the active private guardian run. The helper never launches or stops a process and never connects to a daemon. It reads cumulative CPU time, PID, UTC start time, and executable path, then writes one new JSON evidence file.

## Inputs

Run with PowerShell 7 on Windows. Both paths must be absolute. The output directory must already exist and the output file must not exist.

```powershell
pwsh -NoProfile -File D:/CrewDesk/target/crewdesk-evidence/ui-polish/cpu.ps1 `
  -ProcessManifest D:/CrewDesk/target/crewdesk-evidence/ui-polish/processes.json `
  -WarmupSeconds 30 `
  -DurationSeconds 60 `
  -OutputPath D:/CrewDesk/target/crewdesk-evidence/ui-polish/cpu-run-01.json
```

`WarmupSeconds` accepts 30–300 and defaults to 30. `DurationSeconds` accepts 60–600 and defaults to 120. Samples target a one-second cadence; the receipt records actual wall time between the first and last CPU samples. The 60-second value is a minimum requested interval, not a claim that the helper was run.

The UTF-8 manifest has `schema_version: 1` and exactly six distinct records. This is a shape example only; replace every placeholder with the corresponding private-run identity:

```json
{
  "schema_version": 1,
  "processes": [
    { "role": "gui", "pid": 1234, "started_at_utc": "2026-11-03T12:00:00.0000000Z", "executable": "D:\\CrewDesk\\crewdesk.exe" },
    { "role": "private_daemon", "pid": 2345, "started_at_utc": "2026-11-03T12:00:01.0000000Z", "executable": "D:\\CrewDesk\\crewdesk-cli.exe" },
    { "role": "pane_1", "pid": 3001, "started_at_utc": "2026-11-03T12:00:02.0000000Z", "executable": "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe" },
    { "role": "pane_2", "pid": 3002, "started_at_utc": "2026-11-03T12:00:03.0000000Z", "executable": "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe" },
    { "role": "pane_3", "pid": 3003, "started_at_utc": "2026-11-03T12:00:04.0000000Z", "executable": "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe" },
    { "role": "pane_4", "pid": 3004, "started_at_utc": "2026-11-03T12:00:05.0000000Z", "executable": "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe" }
  ]
}
```

The helper requires those six role names exactly, unique PIDs, UTC timestamps, and existing executable files. It resolves each path and checks the process against that path and its start time at every sample. The GUI path must end in `crewdesk.exe`; a `crew.exe` image is rejected. The daemon image is taken from the current private run manifest rather than inferred from its PID or a basename. Current source documentation names the CLI/daemon binary `crewdesk-cli.exe`, but this checkout has no captured W3 process receipt yet; use the guardian’s actual canonical path.

## Receipt fields

The JSON includes host logical processor count from `Win32_Processor.NumberOfLogicalProcessors`, requested and actual interval, UTC endpoints, every valid cumulative CPU sample, and raw start/end/delta CPU seconds for each process. Percentages are calculated as:

- `core_equivalent_cpu_percent`: `100 × scoped CPU seconds ÷ elapsed wall seconds`; one fully occupied logical processor equals 100%.
- `host_capacity_cpu_percent`: `100 × scoped CPU seconds ÷ (elapsed wall seconds × host logical processor count)`.

The combined figures cover only the six manifest processes. `scope.output_inactivity` is `NOT_OBSERVED_BY_HELPER`; record pane output inactivity separately before claiming the idle CPU acceptance. A process identity change, inaccessible process, or reversed CPU counter produces a `FAIL` JSON receipt and a nonzero exit. No partial data is presented as a PASS.

## Evidence status

Source parsing and source-boundary checks are the validation scope for this change. No W3 private GUI/daemon/four-pane measurement was run here (`NOT_RUN`); the helper is ready for the lead’s separate guardian run.