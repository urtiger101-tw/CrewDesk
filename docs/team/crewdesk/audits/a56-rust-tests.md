# a56b20d Rust test and process-isolation source audit

Date: 2026-11-03. Base: `a56b20d22ca88ed13ad1c8427b989092502dfa5a`. Scope: the Rust test harnesses and reachable child-process/cleanup code requested by CRL 148 M1. Source references below are relative to this unchanged baseline. This audit used file reads and wrote this report only: **no Cargo, tests, live Crew IPC, pane commands, daemon lifecycle, process termination, Git mutation, or product-source changes**.

**Conclusion: the reported old live-daemon disappearance has an UNPROVEN cause.** There are concrete isolation gaps in source, including a PPID-only survivor walk leading to raw-PID tree termination and a real-PTY unit test that starts profile-enabled PowerShell. Neither the available test receipt nor this source inspection connects those paths to the historical daemon identity. Historical PID 22324 is an incident reference, not the identity to protect after a restart.

## Evidence and execution boundary

The existing Windows receipt is `D:/CrewDesk/target/crewdesk-evidence/baseline-pinned-a56b20d/test.log`; this audit did not rerun it. Its adjacent `result.json` records the base SHA, Rust `1.96.1`, format/clippy/tests exit 0, private root `C:/Users/eda/AppData/Local/Temp/crewdesk-pinned-eb0bd2693da34ecda003f7cd4629b6d0`, and socket `crewdesk-pinned-baseline-29464.sock`. The receipt totals 665 passed, 0 failed, 4 ignored. PASS establishes test execution and assertions, not zero connections to the protected endpoint, immutable production data, or daemon survival.

| Existing receipt lines | What is established |
| --- | --- |
| 153 | `api::pane::layout::tests::creation_commands_reach_new_panes_on_server_paths` executed and passed. |
| 178 | `automation::process::tests::slow_adapter_is_stopped` executed and passed; its timeout cleanup is intentionally exercised. |
| 714-719 | `agentcmd_cli_reports_missing_cargo_and_rejects_offline_without_source` passed; this is an early-error test, not an upstream agentcmd build. |
| 729-745 | Five inbox CLI tests and one autofocus integration test passed. |
| 747-755 | Three host-loss tests passed, including helper-exit and intermediate-shell-exit cases. The simultaneous host/shell test was explicitly ignored. |
| 757-801 | Layout, reorder, resume, UTF-8, and plugin-pane-path integration binaries ran and passed. |

The pinned receipt directory contains `result.json`, `tested-sha.txt`, `toolchain.txt`, and format/clippy/test logs; it has no `environment.json`. The result records private paths/socket but does not itself attest every inherited variable or every descendant's environment. The runtime process-creation/termination trace, old daemon's historical parent identity, active profile content at the incident time, and endpoint connection trace are unavailable to this audit. CRL 148 supplies the incident window and PSReadLine crash correlation; correlation is not a kill-chain finding.

## 1. Endpoint selection and direct test helpers

`src/ipc.rs:9-22` reads `CREW_SOCKET` first. Only if it is absent or unusable does it form `crew-<user>.sock`; `USER` precedes `USERNAME` at `:30-33`. Changing `USERNAME` alone cannot override an explicit valid socket. `src/brand.rs:15-31` reads only the current `CREW*` names; legacy `TMUXLIKE*` is not an alternate endpoint override.

The two `env_clear` helpers found in Rust tests explicitly put the private endpoint back:

- `tests/pane_autofocus.rs:97-114`: explicit `CARGO_BIN_EXE_crew`, then `env_clear`, private cwd/HOME/USERPROFILE/socket/state/config/log, and selected OS/PATH variables. The Python lookup before this helper (`:26-41`) runs `python -c` via PATH, then uses the discovered interpreter with a repository fixture; it is not a real agent CLI.
- `tests/pane_layout.rs:79-96`: explicit `CARGO_BIN_EXE_crew`, then `env_clear`, private cwd/HOME/USERPROFILE/socket/state/config/log, and selected OS/PATH variables. Its configured shell has `-NoProfile` (`:22-26`).
- `tests/inbox_cli.rs:56-73` removes inherited current/legacy Crew variables, then explicitly restores private socket/state/config/plugin-home/log. Its Windows shell is an explicit SystemRoot PowerShell path with `-NoProfile` (`:32-44`).

Other direct CLI helpers also use `CARGO_BIN_EXE_crew` and set their own socket/config/state: `tests/client_nesting.rs:36-46` (also its PTY client at `:195-200`), `pane_host_lost.rs:84-90`, `pane_reorder.rs:19-28`, `pane_resume.rs:94-104`, `pane_utf8.rs:181-187`, and `plugin_pane_path.rs:56-64`. `agentcmd_cli.rs:27-34` sets a private socket/state/plugin home and an empty PATH. Their fixture stop/kill-server calls reuse those helpers; no direct helper was found that clears `CREW_SOCKET` and then invokes its normal Crew CLI without replacing it.

This is a boundary-level source observation. Several helpers preserve most inherited environment and PATH, and only inbox/plugin-pane-path/agentcmd CLI explicitly isolate plugin home in their shown command setup. `src/plugins/store.rs:59-71` otherwise uses the local-data `crew/plugins` registry. A private socket/config/state is not proof that all user data, executable lookup, or descendants are isolated. Explicit config bypasses default lookup (`src/config.rs:136-140`); explicit nonempty state bypasses default state resolution (`src/persist/mod.rs:28-38`). Removing those overrides reopens defaults, including the `crew`/`tmuxlike` config compatibility lookup (`src/brand.rs:34-43`).

## 2. PPID-only survivor adoption can feed `taskkill /T`

**Confirmed source gap; incident causality UNPROVEN.** `src/agent_detection.rs:263-269,418-423` stores PID, parent PID, and executable basename, with no process creation time or owned handle for each discovered descendant. `tree_from` unconditionally seeds the numeric root (`:313-314`), accepts previously known PID + same executable name (`:315-321`), and follows parent-number equality (`:323-339`). Same-name PID reuse is not excluded by that known-process check, despite the stronger wording of the comment at `:276-279`.

A concrete wrong-tree trigger is an **already-running older unrelated process** whose dead historical parent's PID is later allocated to a new fixture root or intermediate member. Its retained numeric PPID matches the new member; the walk has no creation-order check to reject it. The older process itself need not exit or reuse its PID. If the newly adopted entry is retained as a survivor and the pane is closed, `src/server/host.rs:114-119,132-153` rescans with that root/known set, then issues `taskkill /PID <pid> /T /F`. `src/server.rs:1025-1031` invokes this tree cleanup when removing a pane. `host.rs:74-100` refreshes stale lists, but refreshing with the same numeric relationship does not establish historical parentage.

This condition could include an older daemon **only if** its historical parent number matches a new fixture tree member and the relevant survivor/close path occurs. No preserved evidence in this audit ties the old live daemon's historical parent number to any fixture PID, shows that it appeared in a survivor list, or records a taskkill targeting it. Do not report this mechanism as the incident's cause or claim its likelihood is measured.

Distinguish that trigger from a simple claim that a pane root exited and its PID was immediately reused while its child object was held. The locked dependency is portable-pty 0.9.0; locally inspected `C:/Users/eda/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/portable-pty-0.9.0/src/win/mod.rs:21-23` retains `Mutex<OwnedHandle>` in `WinChild`, `:41-55` kills through `TerminateProcess(handle)`, and `:109-115` obtains its PID from that handle. These held handles materially constrain the simple root-PID-reuse explanation. They do not validate the separate numeric PPID walk or provide owned identities for every survivor. No Job Object ownership mechanism was found in the inspected project/dependency Windows PTY code.

## 3. The executed layout unit test starts profile-enabled PowerShell

**Confirmed executed shell boundary; default-endpoint contact UNPROVEN.** `src/api/pane/layout.rs:263-290` calls `test_state`, then replaces its shell with bare `powershell.exe` on Windows and creates a workspace with `cwd: None`. `test_state` itself creates in-memory state (`src/server.rs:105-136`), but the subsequent workspace/split/window operations use the production spawn path and create real PTYs (`src/api/pane/layout.rs:314-345`; `src/server.rs:430-453`). Its initial no-listener/no-PTY construction comment must not be interpreted as a guarantee for later handler calls. Receipt line 153 confirms this test ran.

The production spawn path does set `CREW_SOCKET` to the server process's selected endpoint immediately before spawning (`src/server.rs:464-486`). With no cwd it selects `dirs::home_dir()` (`:487-506`). The test supplies neither an explicit shell executable path nor `-NoProfile`; tokenization does not add that flag. A profile or user startup command can change environment/PATH, run arbitrary commands, or invoke a different `crew.exe`. If it removes/replaces the private socket before a stray Crew call, the original default endpoint is reachable. That requires actual profile/startup behavior; the receipt does not show it happened. Private HOME and a parent socket override alone do not prove that Windows shell startup has no external effects.

The test closes the created session (`src/api/pane/layout.rs:374`), so real process cleanup is also reachable. PSReadLine-related crashes reported in the incident window are consistent with real interactive PowerShell activity, but neither a crash nor the test's PASS identifies who ended the live daemon.

## 4. Product build children deliberately drop the endpoint guard

**Confirmed conditional path; execution in the Windows baseline is not established.** Generic plugin installation forms a configured build command and removes `CREW` and every case-sensitive `CREW_*` key before capture (`src/plugins/install.rs:209-222`). `src/plugins/process.rs:26-40` leaves bare executable names on normal PATH lookup. Therefore a configured build such as bare `crew ...`, or a build script invoking it, can use the user's original Crew binary with no private `CREW_SOCKET` and reach its default endpoint. It also loses explicit config/state/plugin-home overrides. The build must actually be enabled, approved, and reached; this is not a claim that a Windows test used such a build. The generic build unit-test module is `#[cfg(all(test, unix))]` at `install.rs:378` and did not run in that Windows binary.

The real pinned-agentcmd build similarly removes current Crew variables, case-insensitively, before invoking bare `cargo` (`src/plugins/agentcmd.rs:652-671`). A build dependency/build script or selected tool can then invoke bare `crew` without the guard. The Windows test `tests/agentcmd_cli.rs:27-50` intentionally removes PATH and checks missing-source/missing-cargo errors, so its PASS at receipt line 717 is **not** proof of reaching that build. Agentcmd registration unit tests use a fixture binary (`src/plugins/agentcmd.rs:737-750`), so their PASS is also not evidence of an upstream Cargo build. No actual configured build/default-endpoint connection was established from the inspected receipt.

## 5. Process termination inventory and ownership limits

| Source path | Target selection and trigger | Execution boundary |
| --- | --- | --- |
| `tests/pane_host_lost.rs:41-48,169-200,221-228` | `taskkill /PID /F` on raw host/shell IDs obtained from markers and the process table; no `/T` in this direct helper and no creation-time/handle check at termination. | Nonignored host-loss tests passed in receipt 751-753. |
| `tests/pane_host_lost.rs:105-120` | Drop checks PID + recorded parent + executable basename before raw-PID `/F`, then `kill-server` through the fixture's explicit private endpoint. It does not use `/T` here. | Fixture cleanup is reachable; no historical target trace is retained. Same-name/parent checks are stronger than PID alone but are not owned process identities. |
| `tests/pane_host_lost.rs:264-274` | `powershell.exe -NoProfile -Command Stop-Process -Id <host>,<helper> -Force` on recorded raw IDs. | Nonignored helper-exit test passed. No process-name-wide kill is present in this command. |
| `tests/pane_host_lost.rs:357-374` | Similar raw-ID Stop-Process for host + shell. | **NOT_RUN** in the baseline: `#[ignore]`, confirmed receipt 750. |
| `src/server/host.rs:132-153` | Survivor rescanning then raw-PID `/T /F`; includes the PPID-adoption boundary above. | Reachable in real host-loss/pane-close tests. Actual targets of the historical run are unknown. |
| `src/automation/process.rs:63-86,128-141` | Holds a `std::process::Child`, checks `try_wait`, then timeout executes `taskkill.exe /PID <child.id()> /T /F`, followed by owned-child kill/wait. | The intentional 100 ms timeout test passed at receipt 178. Its Windows shell uses `-NoProfile`. Holding Child differs from a freely stale PID, but `/T` still delegates descendant selection to taskkill. |
| `src/plugins/process.rs:69-85,103-134` | Holds Child; tree termination on timeout, wait error, or incomplete output, then child kill/wait. | Direct process tests are Unix-only (`:145`). The Windows receipt does not prove this cleanup branch ran. |
| `src/server.rs:1030-1031,1126`; `src/api/pane/submit.rs:305,353,370,384,424` | PTY child `.kill()`; production pane removal first calls the separate survivor cleanup. | A Windows PTY kill uses portable-pty's retained process handle; do not equate every `.kill()` match with a raw-PID tree kill. |
| `tests/pane_layout.rs:121-133`; `pane_autofocus.rs:161-172`; `pane_resume.rs:119-124`; `client_nesting.rs:224,240`; `pane_utf8.rs:134`; `src/remote/transport.rs:177-184` | Private-endpoint stop and/or owned child/PTY kill paths. | Source reachability only for individual fallback branches; no name-wide Crew kill was found. |

Raw fixture host/helper/shell IDs are intended to select the fixture tree. A wrong historical relationship, exit/reuse between observation and termination, or the PPID adoption condition must be demonstrated before attributing an unrelated daemon death to them. In particular, an already-live daemon cannot be explained as reusing the still-running fixture child PID. No source site here hardcodes historical protected PID 22324.

## Required acceptance implications; no runtime validation performed

Protect the full live identity and namespace: endpoint `crew-eda.sock`, `%APPDATA%/crew`, `%LOCALAPPDATA%/crew`, and the original executable directory. Record the current daemon's read-only `doctor` PID + started-at/executable identity immediately before and after each separately authorized Windows test run. A previous daemon's numeric PID alone is insufficient after a restart. This report performed no such live probe and establishes no current daemon identity.

H1's distinct CrewDesk CLI name, packaged-bin PATH precedence, inert original-`CREW_SOCKET` sentinel in children, and updated agent skills/docs address accidental original-binary/default-endpoint calls. Preserve or reapply the sentinel at every boundary that clears environment, including plugin/build children; a parent-only guard is insufficient. Keep real shell fixtures explicit and profile-free, and require the A1 stray-original-named-binary fixture to observe zero protected-endpoint connects. A PID tree cleanup also needs identity evidence independent of endpoint isolation; this audit proposes no unreviewed product patch.

Python smoke/installer source reachability is covered separately in `a56-smokes.md`; standalone Cargo does not imply those scripts ran. **NOT_RUN for this audit:** reproduction, process kill tracing, default-endpoint connection tracing, shell-profile execution, all tests/validators/installers, and any repair. **UNKNOWN:** actual cause of old daemon disappearance; whether its historical PPID ever matched a test process; whether any profile/build child contacted a protected endpoint. No source-only finding upgrades those unknowns to PASS or a causal conclusion.
