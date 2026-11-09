# r11 loopback acceptance automation

Task: `r11-loopback`; actor: `loopback_acceptance`; receiver: root integration lead.
Base/head SHA: `e9def560c43eac0738d21d6de1911dd59b4e9f2f` (shared uncommitted candidate).
Write scope: `tests/lan_loopback.rs`, `scripts/lan_loopback_smoke.py`, this report.
Dependencies: C/D/E integration ready; root released the Cargo slot and authorized isolated acceptance. Final run observed at `2026-11-09T14:31:03+08:00` on Windows.
Budget: local native tooling; no external models, paid usage, real accounts, or non-loopback network.

The native Rust integration suite uses the built shipping `crewdesk-hub`, independent homes and sockets, explicit owned daemon children, a child-only environment whitelist, and server-stop/child cleanup in Drop. Four acceptance tests cover spec 6.2 pairing with exact pins and stdin, two-hub routing and actually executed HELLO output, federation/status, profile env separation and titles, sanitized ProfileList, existing/new connection revocation, pairing negatives, exhausted attempts on a separate hub, and disabled-daemon TCP listener inventory. Importing the existing unique-temp module also includes its two fixture-isolation regression tests (six expected tests total). The optional Python entry point invokes exactly the native suite and contains no duplicate acceptance implementation.

Artifact SHA256:

- `tests/lan_loopback.rs`: `ae9e4841b6c8ae28104bc5586ae89a8fcc3e18ac87dc5d1585ed2774aa771f4a`
- `scripts/lan_loopback_smoke.py`: `1aaccca995c9f364d229a2145adfedfa0c341c9115d8f918a4fa8737b3e388a7`
- `target/r11-codex/root-lan-loopback.log`: `7351f1890032edb1e4cf29f65a0b4aefbe22789769052488605b3f10131ce59f`

Executed command (Windows, cwd `D:/CrewDesk`; Cargo child environment removes inherited `CREW*`/`TMUXLIKE*`, sets the fixed target and `CARGO_NET_OFFLINE=true`):

```text
CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex cargo +1.96.1 test --locked --no-default-features --test lan_loopback -- --nocapture --test-threads=1
```

Final output and acceptance mapping:

```text
running 6 tests
test disabled_daemon_without_lan_config_owns_no_tcp_listener ... ok
test five_wrong_codes_exhaust_pairing_and_correct_code_still_fails ... ok
test pairing_requires_pin_and_rejects_wrong_code_and_expired_record ... ok
test two_loopback_hubs_execute_profiles_federate_and_revoke_independently ... ok
test unique_temp::tests::same_clock_tick_keeps_parallel_fixtures_and_cleanup_independent ... ok
test unique_temp::tests::stale_candidate_is_not_reused_or_removed ... ok
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 12.36s
```

The main test's stage output confirms spec 6.2.1–2 and 4–7: A/B enabled with distinct fingerprints, exact pins and stdin codes, actual `HELLO_A`/`HELLO_B` execution and isolation, reachable federation/status, distinct cx1/cx2 `CODEX_HOME` output and profile titles, list values omitted, existing A request closed within three seconds, fresh A `Unauthorized`, B unaffected. Dedicated negatives confirm 6.2.3 (missing/changed fingerprint, wrong proof, expiry and five exhausted attempts); disabled PID listener inventory confirms 6.2.8. Final log contains no pairing codes or tokens.

| Check | Result | Exit code / evidence |
|---|---|---|
| Native Windows suite execution/compilation | PASS | Exit 0; 6 passed, 0 failed, 0 ignored; 12.36 s; `target/r11-codex/root-lan-loopback.log` |
| Owned Rust source formatting | PASS | Final `rustfmt +1.96.1 --edition 2024 --check tests/lan_loopback.rs`; exit 0, no output |
| Wrapper syntax | PASS | `python -X utf8 -c` with `ast.parse(Path("scripts/lan_loopback_smoke.py").read_text(encoding="utf-8"))`; exit 0, `Python wrapper AST: PASS` |
| Required default Clippy after final fixture changes | NOT_RUN | Root owns final recheck; root reported prior default Clippy PASS before the doctor/shell fixture corrections |
| Fixture cleanup | PASS | Before/after only pre-existing hub PIDs 3336/33712, both start time 13:44:54; no owned daemon left, zero `crewdesk-loopback-*` roots; inventory exit 0 |
| Python wrapper execution | NOT_RUN | Optional duplicate entry point; native suite ran directly and does not require Python |
| Real dual-account Codex acceptance | NOT_RUN | Requires owner's real account execution |
| Armbian 192.168.80.207 | NOT_RUN | No real-device/network authorization in this slice |
| Linux runtime | NOT_RUN | Current host is Windows |
| Hosted CI | NOT_RUN | Local handoff only |

Initial failures were fixture defects, with original logs retained: attempt 1 exit 101 (2 passed/4 failed) decoded doctor JSON without its `result` envelope; changing only the fixture decoder preserved strict owned PID/socket checks. Attempt 2 exit 101 (5 passed/1 failed) used a shell already containing `-Command`, which the profile startup guard correctly rejects; using plain `powershell.exe -NoLogo -NoProfile` fixed the fixture. Attempt 3 above passed. Logs: `root-lan-loopback-attempt1.log` SHA256 `b57311982adea18e7616735aab6e0515739b7378d33c12e98c0cfa4f39470b85`; `root-lan-loopback-attempt2.log` SHA256 `a768769980fb47a7b327c456503c59b58d977aa3af2a8d78c56ecf0bfd3dcde8`.

Human/Agent/Control: PASS for the scoped loopback CLI workflow (same documented shipping CLI, native automation actually executed, only owned homes/sockets/daemon children and loopback listeners). Manual GUI usability, actual account login and device acceptance are outside this result. No production source changes, Git mutations, live daemon connections, firewall changes, or external side effects were performed. The fixed headless build emitted five existing desktop-only dead-code warnings; it compiled and ran successfully.

Agent Role: Tester / acceptance automation author (production read-only)
Instruction File: agents/tester/AGENTS.md
Assigned Task: Native spec 6.2 isolated loopback acceptance and optional entry point
Files Modified: tests/lan_loopback.rs; scripts/lan_loopback_smoke.py; docs/team/r11-hub-titlebar/report-codex-loopback.md
Tests Executed: Native lan_loopback 6/6 PASS (exit 0, 12.36 s); final Rustfmt --check PASS; Python AST PASS; final PID/temp-root inventory PASS
Verification Results: Spec 6.2.1–8 loopback PASS; real-account/Armbian/Linux/hosted CI NOT_RUN
Unresolved Issues: Root final default Clippy after the last fixture-only corrections; independent review disposition belongs to root; manual actual-account/device scopes remain NOT_RUN
Handoff Notes: Root's initial Clippy unnecessary_unwrap fixed with if let Some(mut child) = self.daemon.take(), preserving server stop and owned-child cleanup. Runtime fixture corrections described above. Cargo slot released to root immediately after 6/6 PASS; no further Cargo process running here. Next owners: root integration lead, existing independent reviewer and CI owner. This author has not reviewed or approved its own changes.
