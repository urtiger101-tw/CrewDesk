# D independent review

- task_id / actor_instance / next owner: `r11-hub-titlebar-D-review` / `/root/independent_review` / `/root`, then lead.
- Base: `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; candidate is the actual uncommitted `D:/crewdesk` root, not the earlier ignored integration copy. Reviewer did not author D, its shared integration or the late UI wiring.
- Write scope: this report and ignored `target/r11-codex/review-d/` scratch. Budget: one bounded D pass, with only affected-fix rechecks. No production edit, Git mutation, live-daemon action, external model, paid use or account/device login.
- Inputs: brief/spec/lead replies, `report-codex-D.md`, approved shared integration, actual root source and fresh local evidence. The later lead release of host/model/menu new-tab wiring and host badges is included; unrelated B/titlebar/CloseTab/IME/pointer/caption implementation is not taken over.
- Acceptance: pinned TLS signatures/TOFU, private credentials, bounded/cancellable remote API, independent relay clients, catalog compatibility, all-hub polling/active routing, local index preservation and actual hub/profile menu data/actions.

## Findings and disposition

| ID | Trigger / concrete evidence | Final disposition |
| --- | --- | --- |
| D-1 / P2 | `src/remote.rs` removed client credentials unconditionally after removing one LAN catalog row. Two allowed aliases sharing hub_id left the surviving alias without its credential. Independent actual-root CLI reproduction: remove m1 exited 0; m2 remained; its hub credential was gone. `review-d/duplicate-hub-before.log`, assertion exit 1. | **RESOLVED / PASS.** Cleanup now occurs only after the last LAN reference, including disabled references, is removed. Independent updated CLI reproduction preserves exact credential bytes for a disabled alias, then removes them on last removal and returns catalog to v1. `duplicate-hub-after.log`, exit 0. Author's actual TLS/CLI regression also passes 1/1. |
| D-2 / P2 | New-tab UI initially emitted no RefreshHubs action. HubSet refreshed only at construction or that action, so a GUI opened before machine/profile add could not discover new rows without restart. Static call-path evidence: full desktop_acme search had zero RefreshHubs emitters; ToggleNewTabMenu only toggled the menu. | **RESOLVED / PASS.** Opening the menu, including switching from overflow, emits RefreshHubs; closing does not. Independently ran the final actual-root host regression: 1 passed, exit 0. Existing input/menu guards remain in place. |

No open D correctness finding remains. A separate early-disconnect relay hypothesis was investigated with 200 rapid real IPC connect/drop clients and did not reproduce; no speculative defect or hardening requirement is raised from it.

## Reviewed behavior and exact GUI scope

| Boundary | Result / behavior |
| --- | --- |
| TLS identity | PASS. Pin SHA256 uses constant-time comparison; mismatches fail without pin update. TLS1.2/1.3 CertificateVerify verification delegates to rustls/ring algorithms, rather than returning unconditional signature success. ALPN and expected hub ID are checked. |
| Pairing / credentials | PASS. Noninteractive pairing requires an explicit fingerprint; interactive unpinned pairing asks for full-fingerprint confirmation. Code can be read from stdin; proof binds code, TLS exporter and device name. Issued token lives in private client.json, separate from catalog; parse/Debug/errors redact token material. Shared atomic/private writer is used. |
| Request budget / cancellation | PASS. LAN dispatch parses requests with no inherited local pane ID and preserves response/error shape and size caps. RemoteControl tracks independent children; pre-TLS cancellation targets the original Arc socket, post-split cancellation uses its actual TLS writer handle. Timeout/cancel do not retry mutations. Connected relay copy threads block in I/O; cancellation retries are confined to teardown. |
| Relay / compatibility | PASS. Each IPC client opens its own authenticated TLS session. One closing client does not close its sibling; offline target closes the local client. Explicit relay connection never starts or falls back to Local. Old SSH catalogs load as default SSH and omit default kind when saved; LAN catalogs write v2 and return to v1 after last LAN removal. |
| HubSet state | PASS. `GuiState.hubs` exposes `HubInfo { id, label, lan, connection, profiles }`; `active_hub` selects the projected cached frame/state. HubSet polls all backends and forwards ordinary actions only to the active backend. SwitchHub validates IDs; RefreshHubs reloads catalog/profile requests. Only enabled LAN machines become remote entries. |
| Local index | PASS. Existing Local Backend/IndexWorker setup remains before `HubSet::with_local`; the Local backend retains its refresh callback/source. LAN backends do not receive the Local session source, and their recent list stays empty. |
| New-tab entry point | PASS. `NewTabMenu::from_hubs` uses real hub/profile names, connected-state enablement, default-shell rows and an empty-state Local fallback. Production does not use the test-only placeholder. Row IDs are `local:default` or `hub_id` + unit separator + optional profile name. |
| UI actions / badges | PASS. Host resolves only enabled current rows. Remote/profile selection emits SwitchHub when needed, then NewTabWith with the name; empty profile means ordinary shell. Local default preserves NewTab. Unknown/offline rows produce no backend action. Active remote tabs receive the existing HostBadge with label-derived hue; Local has no badge. Opening-only RefreshHubs makes new catalog/profile data reachable. Existing selection-hit drawing/registration is reused. |
| Profile forwarding | PASS. Backend supports NewPaneWith/NewTabWith, checks the `profile` capability and forwards names only; legacy actions send None. GridAction None bytes are covered by E's actual-root check. B2 CloseTab code remains present. |

The source review covers the late data/action wiring and model tests; it is not an actual native-window interaction or screenshot approval. Agent-specific non-text clipboard lookup remains Local-only as the D author documented; LAN image/file paste is not accepted by this review. Armbian/Linux/real account execution remains outside this result.

## Evidence

Windows x86_64, Rust 1.96.1; actual root cwd. Reviewer ran scratch/CLI checks in private ignored directories with inherited CREW controls removed; no live endpoint or external network was used. Copies of existing compiled root test executables avoided Cargo contention.

| Status | Check | Exit / result |
| --- | --- | --- |
| PASS (independent affected check) | Actual built root `crewdesk-hub.exe machine remove` on private alias catalog/credential files | Before failure and after success as D-1; disabled alias retains exact bytes; last removal deletes credential and catalog version is 1. |
| PASS (independent affected check) | Copied final default-feature unit executable; exact `desktop_acme::host::tests::opening_new_tab_menu_refreshes_hubs_but_closing_it_does_not` | 0; 1 passed in 0.08 s. `review-d/open-menu-refresh-after.log`. |
| PASS (independent) | Same actual-root executable; exact `desktop_hubs::tests::polls_all_hubs_preserves_cached_frames_and_routes_only_to_active` | 0; 1 passed. `review-d/hubset-after.log`. |
| PASS (bounded probe) | Public actual-root relay API, 200 rapid IPC connect/drop clients | 0; all 200 survived. `review-d/relay-early-disconnect-before.log`; no defect is inferred from the investigated hypothesis. |
| PASS (inspected main logs) | `root-lan-client.log` and `root-alias-removal-fix.log` | Initial client suite 9/9 passed; added actual alias/TLS regression 1/1 passed in 0.76 s. Covers good/bad pin, real mismatched signing key under TLS1.2/1.3, TOFU/stdin, token redaction, timeouts/shared cancel/quiet pre-TLS peer, relay independence/offline close and LAN TUI refusal. |
| PASS (inspected main logs) | Final host / backend / HubSet unit groups | Host 34/34 in 0.75 s; backend 12/12; HubSet 1/1. Headless/model evidence, not native GUI operation. |
| PASS (reported tool output + inspected stages) | Native two-hub `lan_loopback` | Tester observed exit 0, 6/6 in 12.36 s; stdout summary is preserved in `report-codex-loopback.md`. `root-lan-loopback.log` retains stderr/stages, confirming actual A/B output/federation, distinct profile CODEX_HOME/title values, sanitized lists and revoke-A/B-unaffected behavior. The raw stage log is not claimed to contain test counts. Two prior failures were fixture decoder/shell-configuration defects retained separately, with no production change. |
| PASS (main execution; logs inspected) | Exact global fmt; `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`; all-four-bin build | Main reports exit 0 for each. Final Clippy 10.31 s and build 14.53 s; `root-fmt-final.log`, `root-clippy-final.log`, `root-build-desktop-final.log`. |
| NOT_RUN by reviewer | Full suite repetition, physical/native GUI interaction, installed package, Armbian/Linux/aarch64, real Codex/agy logins, hosted CI | No results are inferred from source, model tests or successful build. |

## Odin call log

Registered read-only project `crewdesk`; LSP results are not build proof. Every D call:

| Call | Result |
| --- | --- |
| `project_analysis` (shared D/E startup) | Live root/configuration returned; Rust backend configured. Trace `0a27e489-1eb0-4449-b321-9b4696068dce`. |
| `find_symbol`, client/mod query RemoteControl | Successful actual LSP query; trace `9ed3e4df-ee3b-408f-9069-7990685125ed`. |
| `call_hierarchy`, client zero-based 34:12 incoming | Query returned metadata, trace `252de719-6c10-4361-9a17-3d252bfc0756`; no completeness/caller claim is based on that query. |
| `get_diagnostics_for_file`, client/mod | 0 diagnostics. |
| `get_diagnostics_for_file`, desktop_hubs | 0 diagnostics. |
| `get_diagnostics_for_file`, desktop_backend | 0 errors/warnings; 1 hint. |
| `find_referencing_symbols`, RemoteControl/cancel | Nine calls returned across client control/worker, pair, relay and cancellation tests; index completeness not proven. Budget and handle phase transfer were also traced statically. |
| `get_diagnostics_for_file`, verifier | 0 diagnostics. |
| `get_diagnostics_for_file`, host | 0 diagnostics. Final changed entry point is independently tested above. |
| `get_diagnostics_for_file`, remote.rs | 0 diagnostics. |

Final reviewed SHA256:

```text
eea57c4f3f2376ca2cd6b157e7728cdfd84c753423f936cfbe4290bd81edd06a  src/net/client/mod.rs
39fc2b623e5a0c3f2c03482efcb8d3f73a98e6506a1a90ae77191efcf9ddfd48  src/net/client/verifier.rs
4b015fbb01500059bdad06815bcf38e52959006d21792feaf5c315db214cce9e  src/net/client/store.rs
e7e39a1b4d7dcafd9302239c19da0e45f1657d89f71c17f5f1960c7f6c30c256  src/net/client/pair.rs
fef9fceec45b2e77f48836cb77fe70fd383d94b2a8d3998d30d1c9f0f395b5e2  src/net/client/relay.rs
135178f597ab4c7735fdf268b4c8dd82c647f8895a0239b360df1081b3e6f68b  src/remote/store.rs
9d857219c9e839616ff21de6deccb9931b35ec286df51934b15f8272cfee1808  src/remote.rs
66652bafe68f3199a2968591e68ee88316d1d478434b79576c5ceed96340eb4d  src/remote/transport.rs
dea7a77b9c4ca3d973197efb73db69b67c00139b2f673c5b799fff7448a305b3  src/desktop_hubs.rs
4da26c062f2b30ea009615d8aff0f0675b6b31e75f76e437cb087874fcf0d53b  src/desktop_backend.rs
2260ce9fd3249e9b42349869ca60169b8ea004087da153e3be64ed3d9398272b  src/desktop_model.rs
54c6aa4c0eb51d18bbbd029083f0e301f4c7e8b616af0a7a93fe01d67f93d2cd  src/client.rs
0fc5fb5520cc86633d0bdf16ea19e2c7af20fc594b7a948fd2689e57abf41fbf  src/lib.rs
b24a05b4c52abf9e8bc70e0e7f96477bfa499100f18367320393d7960d0a882a  src/desktop_acme/host.rs
ca077ce4fbfcbc86c8be03c56f5272bb69e41dcc2a677a2af84ea723474ce959  src/desktop_acme/model.rs
f91543a5dd8784cddf9f54f68122d1c2b876106c02732eb1dc3ed7867e261a4b  src/desktop_acme/menu.rs
d80f3add4213677fb90461c7496c13bc9f320f0e7f73f3c5491270691340781d  src/desktop_acme/chrome.rs
a0af60009356d3a293e6d41abf296608f456a0952fdad35e8261c4375b18d74e  tests/lan_client.rs
```

Human/Agent: scoped LAN CLI and model/action acceptance PASS; native-window interaction/account/device acceptance NOT_RUN by reviewer. Control: PASS; intended target remains explicit, pins fail closed, and no retry/fallback silently changes a remote mutation's destination.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: D LAN client/relay/catalog/HubSet plus released real hub/profile UI wiring
Files Modified: docs/team/r11-hub-titlebar/review-codex-D.md; ignored review-d scratch only
Tests Executed: Independent actual alias CLI negative/positive; menu refresh regression1/1; HubSet1/1; relay rapid-connect probe200; inspected current client9+alias1, host34/backend12/HubSet1 and loopback6 evidence
Verification Results: PASS D review; both confirmed findings resolved; main final fmt/default Clippy/four-bin build PASS; native GUI/device/account/hosted CI NOT_RUN by reviewer
Unresolved Issues: No open D correctness finding; LAN non-text paste and actual GUI/device/account acceptance remain separately scoped
Handoff Notes: D-1/D-2 resolved without review restart. Actual integrated root and late released UI slices reviewed. Next owner main/lead; no production edits, Git mutation, live-daemon action or external model use.
```

APPROVE
