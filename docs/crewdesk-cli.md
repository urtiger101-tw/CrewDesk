# CrewDesk CLI and isolation

CrewDesk's CLI and daemon executable is `crewdesk-cli.exe` (`crewdesk-cli` on portable Unix builds). The planned native GUI is `crewdesk.exe`. The packaged `crew.exe` is a refusal-only compatibility guard: it prints the new CLI name and exits with code 2, without loading the library, using IPC or starting a daemon.

Use `crewdesk-cli --help`, `crewdesk-cli pane --help`, and [the CrewDesk pane skill](../skills/crewdesk/SKILL.md). Original Crew release/install material remains historical. CrewDesk does not upgrade, discover, migrate or control that installation.

The default endpoint is `crewdesk-<user>.sock`. `CREWDESK_SOCKET` accepts a single `crewdesk-*.sock` filename; original `crew-*`, `tmuxlike-*`, full pipe paths and the reserved `crewdesk-guard-*` namespace are refused. Local and SSH request boundaries enforce the same rule.

Data defaults to the roaming application configuration directory's `crewdesk` child (Windows `%APPDATA%\crewdesk`). An absolute `CREWDESK_HOME` selects a private portable/test root. Defaults below that root are `config.toml`, `state-<socket>.json`, `plugins/`, `machines.json`, `inbox/<socket>.json` and `clipboard/`. Explicit `CREWDESK_CONFIG`, `CREWDESK_STATE`, `CREWDESK_PLUGIN_HOME`, `CREWDESK_MACHINES`, `CREWDESK_INBOX_STORE` and `CREWDESK_LOG` paths must be absolute. Existing ancestors are resolved once so symlink/junction aliases into original Crew data or its release executable tree are also refused. Invalid settings produce `invalid_argument`; there is no original-product fallback.

Children receive the verified sibling CLI/guard package directory first in PATH. Inherited and supplied `CREW*`/`TMUXLIKE*` control variables are removed. The intentional exception is `CREW_SOCKET=crewdesk-guard-<user>.sock`; the guard is reinstalled after environment clearing and caller overrides. Active pane controls use `CREWDESK`, `CREWDESK_PANE_ID`, `CREWDESK_SOCKET`, `CREWDESK_SERVER_PID` and `CREWDESK_HOME`. A deliberately invoked old executable is arbitrary same-user code; this boundary does not claim to sandbox it.

## W1 validation prerequisites

Runtime acceptance is NOT_RUN until the lead integrates the namespace, guardian and process ownership fixes and obtains the required independent review. Every Windows test command must use the lead-owned guardian, including an after probe when a test fails. No fixture targets an original Crew endpoint.

Build `crewdesk-cli` and the `crew` compatibility guard together before tests. Production only resolves packaged siblings. Unit-test executables in `target/debug/deps` additionally support `CREWDESK_TEST_PACKAGE_BIN` under `cfg(test)` only: it must name an explicit absolute private/prebuilt directory containing both binaries. There is no parent-directory or PATH search fallback. The guardian supplies a private `CREWDESK_HOME`, private socket, and this test package directory. Integration fixtures override their own private HOME/socket rather than relying on APPDATA or Windows KnownFolder redirection.

The synthetic namespace fixture copies only its own compiled test executable to a private `fake-original-bin/crew.exe`. Normal lookup must select the packaged refusal guard; explicit invocation of the fake records the reserved socket and simulated connects/listens with zero real IPC calls. Plugin actions and a private pane exercise the same fixture; process-boundary tests cover env_clear/build sanitizers. These tests do not invoke an installed original Crew binary or real agent.
