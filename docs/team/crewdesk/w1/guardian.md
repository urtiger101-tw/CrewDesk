# W1 Windows test guardian

**Status: authored; runtime and independent review NOT_RUN.** Do not run Windows tests until the lead has reviewed the guardian and the namespace/cleanup changes and authorized each invocation. The self-test is synthetic, but its actual invocation is also controlled by the lead and wrapped as directed. This is an observation guard for trusted commands, not an OS sandbox or a claim that protected files are unchanged. No CI acceptance is implied.

The original source at base `a56b20d` has `doctor::run` call `client::request(ServerDoctor)` (`src/doctor.rs`); `src/client.rs` selects `start=false` for that request. This conclusion applies only when the lead verifies that the exact executable supplied is the audited original build. The SHA-256 parameter verifies its bytes against the lead's independently established value, not its provenance by itself. Its doctor output must identify that same executable. The probe uses the single explicit `CREW_SOCKET=crew-eda.sock` only in its own child environment; it never starts or stops a daemon. The guardian fails closed if the parent `USERPROFILE` does not match the OS profile, and obtains roaming/local roots from Windows KnownFolder with `DoNotVerify` rather than trusting inherited `APPDATA` or `LOCALAPPDATA`. The receipt records the protected socket, original executable/tree and roaming/local Crew paths as identity boundaries; it does not hash or monitor the contents of the data trees.

## Inputs and use after review

Use an existing **dedicated** evidence parent outside all protected directories, and a fresh simple run name. `commands.json` is a trusted JSON array of absolute native executable paths, argument arrays and integer timeouts (1–86400 seconds); no shell command string is evaluated. A shell/interpreter can itself execute whatever the trusted caller gives it, so inspect all arguments first. Set `PackageBin` only to the reviewed CrewDesk package directory containing its refusal-only `crew.exe`; its directory is prepended to PATH. When supplied, the same directory is set as `CREWDESK_TEST_PACKAGE_BIN` for the test-only CLI lookup; production ignores this variable. A mere file-presence check does not prove that binary is a guard. Omit it only when the planned check and reviewed test boundary do not need package PATH precedence.

```json
[
  {"exe":"C:\\tools\\example.exe", "args":["--version"], "timeout_seconds":30}
]
```

```powershell
pwsh -NoProfile -File scripts/crewdesk_guarded_checks.ps1 `
  -ProjectRoot D:/CrewDesk -CommandsJson D:/CrewDesk/target/guardian-commands.json `
  -EvidenceRoot D:/CrewDesk/target/guardian-evidence -RunName checks-001 `
  -OriginalExe D:/Crew/target/releases/<verified-directory>/crew.exe `
  -OriginalExeSha256 <independently-verified-sha256> -PackageBin D:/CrewDesk/target/debug
```

For each command the driver creates a new GUID private home and socket; supplies explicit `CREWDESK_HOME`, `SOCKET`, `CONFIG`, `STATE`, `PLUGIN_HOME`, `INBOX_STORE`, `MACHINES`, `LOG` and private HOME/APPDATA/LOCALAPPDATA; the private application-data directories are created before the command. It obtains `USERPROFILE` from the Windows OS profile folder rather than an inherited environment value, and fails before starting the batch if that folder is unavailable. This preserves authoritative Windows KnownFolder resolution needed to protect the original paths. It removes inherited Crew/Tmuxlike variables and sets the reserved inert `CREW_SOCKET`. Windows KnownFolder APIs can ignore environment overrides, so the product's reviewed explicit path implementation is a prerequisite; the guardian does not read original Crew data contents. Nested sanitizers must preserve the guard themselves. The doctor process has a separate sanitized environment. No environment is dumped.

Each command has a fresh before and after doctor probe, even when the child returns failure or throws during start. The tuple is compared to the before value and to the preceding command's after value. A missing, invalid, changed or mismatched executable identity, nonzero child, capture error or timeout stops the batch. Logs are capped at 262144 characters per stream, flag truncation, and may still contain whatever a trusted command prints: choose commands and handle evidence accordingly. The driver captures only doctor identity fields, not its full output. The direct timed-out process is terminated via its owned handle; **no descendant tree is killed**. Descendants may remain, including after timeout or incomplete pipe drainage. Inspect them before recovery. A doctor timeout also uses only its own probe handle.

`receipt.json` records before/after observations with UTC timestamps, command outcomes and namespace paths; stdout/stderr have numbered files. A pre-created `guardian-block.json` prevents concurrent or future batches until success. Failure, interruption or incomplete evidence leaves it in place. Lead must inspect the block, receipt and any surviving children, resolve the failure, and explicitly remove the block before a new run; removing it without understanding the incident invalidates the protection. The guard cannot force a receipt if its filesystem is inaccessible, so the persistent block is authoritative in that case. A clean success removes the block. No automatic live-daemon recovery or process-tree cleanup occurs.

The synthetic self-test uses the actual step/decision functions with fake callbacks. It checks unchanged and changed PID/start/executable, absent observations, child failure/start exception/timeout, after-probe execution and the between-command gate; it never connects to an endpoint or kills a process. It does not prove real CLI behavior, filesystem safety, or actual child isolation. After review, the lead can include `pwsh -NoProfile -File scripts/crewdesk_guardian_selftest.ps1` as a trusted child command under the outer guardian. Record runtime results separately.
