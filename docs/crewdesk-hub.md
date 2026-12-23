# CrewDesk Hub CLI and isolation

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

CrewDesk's CLI and daemon executable is `crewdesk-hub.exe` (`crewdesk-hub` on portable Unix builds). The native GUI is `crewdesk.exe`: no arguments opens the desktop; arguments such as `doctor --json` or `pane list` use the same CLI implementation and endpoint as `crewdesk-hub.exe`, including redirected JSON output and exit codes. `crewdesk.exe` is a GUI-subsystem executable: when cmd.exe or PowerShell runs it directly at a console prompt, or assigns its output to a PowerShell variable, the shell does not wait for it and exit codes are unreliable. Scripts and agents should call `crewdesk-hub.exe`; when `crewdesk.exe` must be used, pipe or redirect its output (for example `| Out-String`) or use `Start-Process -Wait`. Keep the GUI, CLI and guard from the same build together. The packaged `crew.exe` is a refusal-only compatibility guard: it prints the new CLI name and exits with code 2, without loading the library, using IPC or starting a daemon.

Use `crewdesk.exe doctor --json` and `crewdesk-hub.exe doctor --json` to compare `client_socket`, daemon `socket`, `pid` and `executable`; `client_executable` identifies the invoked entry point. This is diagnostic information, not an instruction to restart a running daemon or connect to the original Crew product.

Keep `crewdesk.exe`, `crewdesk-hub.exe`, `crewdesk-cli.exe` and the `crew.exe` refusal guard from the same build in one directory. The alias calls the same implementation and emits no deprecation warning on stderr, so existing JSON-reading hooks can continue to use it during 0.7.

Use `crewdesk-hub --help`, `crewdesk-hub pane --help`, and [the CrewDesk pane skill](../skills/crewdesk/SKILL.md). Original Crew release/install material remains historical. CrewDesk does not upgrade, discover, migrate or control that installation.

The default endpoint is `crewdesk-<user>.sock`. `CREWDESK_SOCKET` accepts a single `crewdesk-*.sock` filename; original `crew-*`, `tmuxlike-*`, full pipe paths and the reserved `crewdesk-guard-*` namespace are refused. Local and SSH request boundaries enforce the same rule.

Data defaults to the roaming application configuration directory's `crewdesk` child (Windows `%APPDATA%\crewdesk`). An absolute `CREWDESK_HOME` selects a private portable/test root. Defaults below that root are `config.toml`, `state-<socket>.json`, `plugins/`, `machines.json`, `inbox/<socket>.json` and `clipboard/`. Explicit `CREWDESK_CONFIG`, `CREWDESK_STATE`, `CREWDESK_PLUGIN_HOME`, `CREWDESK_MACHINES`, `CREWDESK_INBOX_STORE` and `CREWDESK_LOG` paths must be absolute. Existing ancestors are resolved once so symlink/junction aliases into original Crew data or its release executable tree are also refused. Invalid settings produce `invalid_argument`; there is no original-product fallback.

Children receive the verified sibling CLI/guard package directory first in PATH. Inherited and supplied `CREW*`/`TMUXLIKE*` control variables are removed. The intentional exception is `CREW_SOCKET=crewdesk-guard-<user>.sock`; the guard is reinstalled after environment clearing and caller overrides. Active pane controls use `CREWDESK`, `CREWDESK_PANE_ID`, `CREWDESK_SOCKET`, `CREWDESK_SERVER_PID` and `CREWDESK_HOME`. A deliberately invoked old executable is arbitrary same-user code; this boundary does not claim to sandbox it.

## Restart the local Hub from the desktop

With the local Hub selected, open **⋯ → Restart CrewDesk Hub…** and confirm. Save any drafts and finish running commands first. The Hub closes its pane processes and the desktop connects to the replacement in the same window. With layout persistence enabled, the Hub restores workspaces, tabs and split panes. Open saved conversations from **Recent** to continue them.

The status bar reports when the fresh connection is ready. A current Hub refuses to stop if it cannot save an enabled layout. An older Hub may acknowledge stopping without reporting a save error.

## Claude Code 五小時額度自動壓縮

需要 Windows、CrewDesk Hub 0.11.0 以上、啟用窗格行程偵測，以及 PATH 上的原生 `claude.exe`。在要啟用的 CrewDesk 窗格內，切到專案目錄後啟動 Claude：

```powershell
crewdesk-hub integration claude-compact run
```

接續既有對話時，先正常離開原本的 Claude，再於指定窗格執行：

```powershell
crewdesk-hub integration claude-compact run -- --resume SESSION_ID
```

此啟動方式沿用原本的 Claude HUD，使用本次啟動專用的設定。Claude 在 status line 回報五小時額度已用達 95% 時，CrewDesk 會在同一窗格的空白輸入列貼上 `/compact`，確認指令後按一次 Enter。若輸入列有草稿或目前無法確認目標，CrewDesk 會等到輸入列可用。每個 Claude Session ID 和五小時額度週期最多嘗試一次。退出這個 Claude 程序即可停止。若用 `/clear` 或 `/resume` 切換對話，請重新用上面的啟動命令為新對話啟用。

在連到相同 Hub 的另一個終端執行 `crewdesk-hub integration claude-compact status p3`，將 `p3` 換成目標窗格。狀態會分別顯示 Enter 的送達狀態與是否收到 Claude 的手動 `PostCompact` 事件。Claude 只在支援的帳號和 API 回應提供額度資料時才會回報用量。受組織管理的 Claude 設定仍優先。 [Claude status line](https://code.claude.com/docs/en/statusline) · [Claude PostCompact](https://code.claude.com/docs/en/hooks#postcompact)

## LAN connections over TLS

LAN access is off by default. Without `lan enable`, the hub opens no LAN listener and its watcher checks for configuration once a second without creating LAN state files. Local panes and existing local socket commands keep their normal workflow. The installer does not enable LAN or add a firewall rule.

### Set up from the desktop (simplest)

1. On the hub computer, open Settings → **LAN access**, press **Enable**, then **Create connection code** and **Copy**. If other computers cannot connect, press **Open firewall** and approve the Windows prompt.
2. On the other computer, open **Add machine**, paste the code and press **Connect**.

Enable uses this computer's primary private IPv4 address, port 7420, and allows only that address's /24 network. If your network is larger than a /24, or you need a different address, use the commands below. The connection code expires after five minutes, contains the pairing code and grants full access, so send it only to a computer you trust.

### Set up from the command line

Choose the hub's address, port and permitted client subnet. These are example addresses; replace them for your network:

```powershell
crewdesk-hub lan enable --listen 192.168.1.20:7420 --allow-cidr 192.168.1.0/24
crewdesk-hub lan status
crewdesk-hub lan pair
```

`lan enable` updates the hub configuration without restarting an existing daemon. Binding to `0.0.0.0` or `::` exposes all interfaces; supply an explicit `--allow-cidr` for the intended clients.

On Windows, run `lan enable` from a normal, non-elevated shell. An elevated shell may create files owned by Administrators that a later normal shell refuses; CrewDesk does not change their owner automatically.

On the client, add the hub and enter the pairing code through stdin:

```powershell
crewdesk-hub machine add lan://192.168.1.20:7420 --label Lab --code -
crewdesk-hub --machine Lab workspace list
```

The transport requires TLS 1.3 and uses a self-signed certificate. Before confirming the first connection, compare the complete SHA-256 certificate fingerprint shown by the client with the hub's screen. You can take your time: the client disconnects while you compare the fingerprint and type the code, then reconnects and pairs only if the certificate is still the one you were shown. Later connections require the saved fingerprint to match. Noninteractive pairing must pass `--fingerprint sha256:FULL_64_HEX_DIGEST`; a display name alone does not verify a hub. If you confirm a rogue hub's fingerprint, it can try all six-digit codes offline; the network attempt limit cannot protect a code given to the wrong hub.

The six-digit pairing code expires after five minutes. It can succeed on the first four submitted attempts. The fifth submission invalidates it even if the code is correct; generate a new code after that. Capacity or local-connection failures leave the code available for retry.

A paired device has the hub user's full command privileges, including running programs in panes. It can run a pane that reads profile environment values, even though profile listings, snapshots and normal diagnostics hide those values. Pair only devices you trust with that access. Use `crewdesk-hub lan devices` to list devices and `crewdesk-hub lan revoke DEVICE_ID` to revoke one (the desktop devices dialog pages five at a time, with Prev/Next, and every device can be revoked). If several devices share a name, revocation requires the device id. Last-seen time and address are saved at most once per minute for each device, so they may lag a recent connection. `crewdesk-hub lan disable` closes LAN connections while retaining the certificate and device records. These changes do not require restarting the hub. The terminal `machine attach` flow supports SSH; use the desktop for LAN attachment.

The hub stores LAN configuration and credentials under `CREWDESK_HOME/lan/`. On Windows, this directory and its files use protected ACLs granting access only to the current user and SYSTEM. Managed `profiles.toml` receives the same file protection; CrewDesk does not change its parent directory's ACL. An unsafe existing ACL or a failed permission check prevents LAN enablement and serving. On Unix, private directories use mode 0700 and files use 0600. Keep `key.pem` and the client's `client.json` private; do not copy their contents into diagnostics or shared reports.

An unsafe Windows ACL error names the affected path and prints its exact manual PowerShell repair command. Review and run that command from a normal, non-elevated shell; it replaces only that path's access rules, leaves its owner and parent unchanged, and is never run automatically. If another existing file is also unsafe, repair the additional path named by the next error. Secrets may already have been exposed: rotate affected credentials, revoke old devices and re-pair them before resuming LAN use.

Invalid credentials are rejected before the hub reserves an authenticated connection or opens local IPC. Valid pairing proofs are checked again when committed, so another connection consuming the code causes a safe rejection. Unknown or revoked device ids have a separate limit of 30 failures per IP per minute; ordinary incorrect credentials retain the stricter five-failure limit. Both unknown and revoked ids receive the same `Unauthorized` response, and a blocked IP's later connections are closed.

The GUI's local relay does not have a separately verified socket ACL. Linux abstract sockets may be reachable by other local users, and the Windows named pipe's DACL has not been verified. Do not treat this relay as a boundary between mutually untrusted users on one computer.

## Manual Windows Firewall rule

If Windows Firewall blocks the chosen port, an administrator can run this command after replacing the executable path and port. It applies to the Private network profile only:

```powershell
netsh advfirewall firewall add rule name="CrewDesk Hub" dir=in action=allow program="C:\path\crewdesk-hub.exe" profile=private protocol=TCP localport=7420
```

Setup and `lan enable` do not execute this command. The installer completion page directs you to the bundled `README.txt` for this manual step.

## Package validation without an installer

`scripts/package_crewdesk.ps1 -DryRun` validates the same exact input file sets and licensing hashes as normal packaging, then stages a payload and `manifest.json` under the output directory. It returns before creating a ZIP or invoking Inno Setup; `-IsccPath` is required only for normal packaging.

Provide a flat binary directory containing exactly `crewdesk.exe`, `crewdesk-hub.exe`, `crewdesk-cli.exe` and `crew.exe`; a runtime directory containing exactly the licensed `conpty.dll` and `OpenConsole.exe`; and dependency/notice directories matching `notices/crewdesk/inventory.json`. The output root must exist and its versioned release subdirectory must be new. For example:

```powershell
./scripts/package_crewdesk.ps1 -Version 0.7.0 -BinaryDirectory C:/package-input/bin -RuntimeDirectory C:/package-input/runtime -DependencyDirectory C:/package-input/dependencies -NoticeDirectory ./notices/crewdesk -OutputDirectory C:/package-output -DryRun
```

This command writes staging files. It does not install the application, start executables, stop services, change firewall rules or replace a running build.

## W1 validation prerequisites

Runtime acceptance is NOT_RUN until the lead integrates the namespace, guardian and process ownership fixes and obtains the required independent review. Every Windows test command must use the lead-owned guardian, including an after probe when a test fails. No fixture targets an original Crew endpoint.

Build `crewdesk-hub`, the `crewdesk-cli` compatibility alias and the `crew` compatibility guard together before tests. Production only resolves packaged siblings. Unit-test executables in `target/debug/deps` additionally support `CREWDESK_TEST_PACKAGE_BIN` under `cfg(test)` only: it must name an explicit absolute private/prebuilt directory containing the CLI and guard binaries. There is no parent-directory or PATH search fallback. The guardian supplies a private `CREWDESK_HOME`, private socket, and this test package directory. Integration fixtures override their own private HOME/socket rather than relying on APPDATA or Windows KnownFolder redirection.

The synthetic namespace fixture copies only its own compiled test executable to a private `fake-original-bin/crew.exe`. Normal lookup must select the packaged refusal guard; explicit invocation of the fake records the reserved socket and simulated connects/listens with zero real IPC calls. Plugin actions and a private pane exercise the same fixture; process-boundary tests cover env_clear/build sanitizers. These tests do not invoke an installed original Crew binary or real agent.
