# R14 native acceptance — blocked at desktop interaction lease

Date: 2026-11-10. Scope: independently launch the integrated debug candidate in a private namespace and verify sidebar, generic subagent floating windows and the controller GUI. P1 fixes were still pending. No product source, Git state, user settings, or running owner GUI/daemon were changed; no Cargo or live inference was run here.

## Observed evidence

- `agent-desktop` status succeeded: Windows, accessibility granted, automation not required, state root `D:/CrewDesk/target/r14-desktop-control`, tool version 1.2.0. Read installed desktop and Windows skills plus system, observation, troubleshooting and permission/lease references. Started session `run-1794245915132-48504-0` and sealed it successfully after the failed launch.
- Copied the four `target/debug` binaries into `target/r14-native-package`; copied the identical desktop executable there as `r14-native-gui.exe` to avoid matching the owner's existing `crewdesk.exe` process. SHA-256: GUI and renamed GUI `358E08B23D770FF4E3556CE7AB1A3154D1387D2749F2D4AB6F7AB7089EC985B9`; hub `125A98ED7C260C880D2F4C5C6A06BF50CF0FD419BA8BADAEB678232D3B0E69C0`; CLI `FAF6F57884749692FB7A281BAC8E23CA3E52926D327004617D39A0A45057AC2C`; guard `CA9CBF03563106D5129E560035E046EAF7A07A3EFED4C088D7ED77D56D084F67`. These binaries are an observed build snapshot; source freshness and full-suite result belong to lead verification.
- After clearing inherited `CREW*`/`CREWDESK*`/`TMUXLIKE*`, retained real Windows `USERPROFILE` and set private `HOME`, `APPDATA`, `LOCALAPPDATA`, temp, Codex and Claude roots under `D:/CrewDesk/target/r14-native-home`. Set `CREWDESK_HOME` there, `CREWDESK_SOCKET=crewdesk-r14-native-20261110.sock`, empty session/native-npm discovery and reserved `CREW_SOCKET=crewdesk-guard-r14.sock`. Used `AGENT_DESKTOP_HOME=D:/CrewDesk/target/r14-desktop-control` and the session above.
- Exact failed action in that environment: `C:/Users/eda/.agents/tools/agent-desktop/bin/agent-desktop.exe launch D:/CrewDesk/target/r14-native-package/r14-native-gui.exe --no-attach --cwd D:/CrewDesk/target/r14-native-home`. Result: `ok=false`, `code=INTERNAL`, `details.kind=lease_directory_untrusted`, `message=lock directory is not trustworthy: 存取被拒。 (os error 5)`, `delivery=unknown`, `retry=unknown`. Trace: `target/r14-desktop-control/sessions/run-1794245915132-48504-0/trace/2728-1794245950986.jsonl` (the trace records INTERNAL but not the detailed envelope quoted here).
- An elevated, read-only process inventory after the failed launch showed no `r14-native-gui.exe`. The owner's GUI PID 364 (`D:/crewdesk-0.9.0/crewdesk.exe`), hub PID 29288 (`D:/CrewDesk/target/release/crewdesk-hub.exe`) and its pane children PIDs 40612, 24048 and 8832 remained present. A separate `target/debug/crewdesk-hub.exe` PID 38480 was visible during the concurrently running suite and was not touched. No owned GUI process was found to close; no private GUI/daemon was confirmed launched.

## Recovery and acceptance status

The installed troubleshooting document discusses a different error, `private file parent is owned by a foreign principal`, and suggests a new state root or matching elevation for that case. It does not specify a remedy for this `lease_directory_untrusted` error. The permission reference says not to bypass the cross-process interaction lease. The desktop skill permits repeating an action only when `disposition.retry` is `safe`; this action returned `unknown`. Despite the subsequent absence observation, no second launch or alternate automation route was attempted. ACLs, lease state, and existing processes were not modified.

| Acceptance | Status | Evidence / limit |
|---|---|---|
| Actual private GUI launch and sidebar at 720×440 | BLOCKED | Launch did not return success; no GUI observed. |
| Fixture streaming, actual child exit, automatic close, multiple children | NOT_RUN | Requires the private GUI and supported headless interaction. |
| Controller shell, offline proposal and manual fallback | NOT_RUN | Requires the private GUI and deterministic fixtures. |
| Terminal input retention, action accessibility, Human / Agent / Control | NOT_RUN | No interactive native behavior or screenshot observed. |
| Independent existing GUI/hub preservation | Observed unchanged at post-launch inventory | IDs and paths above; no process termination attempted. |

Lead should resolve the supported desktop lease failure and establish a new safe launch attempt under the tool's delivery rules, then repeat acceptance on a freshly fingerprinted integrated candidate. A successful build or headless unit test is not native acceptance.

```text
Agent Role: Tester / verification
Instruction File: agents/tester/AGENTS.md
Assigned Task: R14 isolated native GUI acceptance
Files Modified: docs/team/r14-usability-subagents/native-verification.md; ignored target/r14-native-package, target/r14-native-home and target/r14-desktop-control
Tests Executed: agent-desktop status and attempted headless launch; read-only process inventories
Verification Results: Native launch BLOCKED; GUI behavior NOT_RUN; control session sealed
Unresolved Issues: lease_directory_untrusted with unknown delivery/retry; no supported recovery documented for this specific error
Handoff Notes: Preserve owner GUI/hub and the concurrently running suite; resolve lease using supported mechanisms before a new safe acceptance run.
```
