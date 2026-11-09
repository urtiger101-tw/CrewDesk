# Security follow-up plan and evidence

This report records the full-suite-3 candidate. The later N1–N4 re-verification and its current implementation/evidence are in `report-codex-security-reverify.md`; use that follow-up for the current auth ordering, unknown-id throttling and ACL repair guidance.

Authorization: the final security BLOCK section of `lead-codex.md`, responding to `review-sonnet-security.md`.

Plan, in the lead's order:

1. F1: add failing regressions for a fresh disabled hub creating no LAN state, low-rate disabled waits, and unchanged enabled runtime state producing no writes. Fix the watcher and status handling in `src/net/server/mod.rs` / `src/net/cli.rs`.
2. F2: add Windows ACL regressions and implement private LAN-directory/file storage with Win32 APIs. Verify existing ACLs and refuse unsafe state before serving; never modify the CrewDesk parent. Profiles use a separate lock entry point so only their file gets a private ACL. Preserve Unix modes. Any Cargo change is limited to the Win32 feature required for these APIs.
3. F3/F5/F6/F7/F8/S2/S7/S8: add realistic failing regressions, then repair admission-before-pairing, revoked retry accounting, ambiguous revoke names, profile quoting inputs, firewall paths, TLS versions, last_seen writes and lock timeout. Main owns net/server, devices, TLS/client/CLI and docs; the existing profile implementer owns only `src/profile.rs` and `src/profile/tests.rs`.
4. Document F4/S1/S3/S5 in `docs/crewdesk-hub.md`. Run focused regressions, fmt, clippy, then the complete isolated suite and one independent review of the security candidate. Repair confirmed findings and rerun affected checks.

Baseline: the rename-only candidate passed 1286 tests, failed 0, ignored 6 (full-suite-2.log, exit 0). Security fixes are not included in that baseline.

## Delivered changes and regressions

| Finding | Change and regression evidence |
| --- | --- |
| F1 | Disabled watcher does one config metadata poll per second, caches unchanged config and skips device/pairing/runtime storage. No LAN directory is created, including on Drop or `lan status`. Enabled runtime writes only after connected count changes; the content also records the writer PID, which status checks for liveness instead of requiring a rewritten heartbeat. `security_disabled_watcher_creates_no_state_even_on_drop` and `security_unchanged_enabled_runtime_is_not_rewritten` failed before the fix and now pass. The one-second disabled wait is also checked in source by the independent reviewer. |
| F2 | New `net/permissions.rs` uses Win32 security APIs to set protected current-user + SYSTEM DACLs and verify owner/ACL. New LAN directories and atomic temporary files are restricted before secret bytes are written. Existing unsafe directory/file ACLs cause a reasoned refusal; an enabled listener closes its connections if validation fails. `with_profile_lock` never changes its parent ACL, while managed profile creation/replacement applies a private file ACL. Unix retains 0700 directories / 0600 files. `security_lan_storage_has_protected_owner_only_acl` failed on inherited ACL before the fix; Windows integration now proves refusal of unsafe existing ACLs and closure of an existing listener. The profile regression independently checks the actual file ACL and byte-identical parent SDDL on create and replacement. |
| F3 | Capacity is reserved and local IPC is connected before the pairing transaction. All exits release the reservation. Two real TLS regressions prove Busy leaves the exact pairing and device files unchanged, both at capacity and with missing IPC; both failed before this fix. |
| F5 | Internal auth rejection metadata distinguishes a wrong token for an existing device from an unknown/revoked id. Unknown/revoked ids still receive the same wire `Unauthorized` but do not increment the per-IP failure count. Wrong tokens for known devices and failed pairing still count. The five-failure blocking test retains its property using a known device id; the new same-IP revoked-retry regression failed before the fix and passes now. |
| F6 | Exact device id takes precedence. A name matching several devices errors with a request to use the id, without changing the registry. The duplicate-name regression failed before the fix and preserves strict before/after bytes. |
| F7 | Profile schema rejects control characters and U+2018–U+201B in command and args once at the input boundary. ASCII apostrophe quoting remains supported. Three new rejection cases failed before the fix; control characters in commands were already rejected. All five positive/negative cases pass. |
| F8 | Windows firewall output converts both verbatim drive paths and verbatim UNC paths to normal Windows paths. No firewall command is run. The real CLI regression failed on a verbatim path before the fix and passes now. |
| S2 | Both production TLS builders explicitly allow only TLS 1.3. Real handshakes with TLS-1.2-only peers fail in both directions; each regression accepted TLS 1.2 before the fix. Existing TLS 1.3 bridge tests still pass. |
| S7 | Per-device last-seen/IP writes happen at most once per 60 seconds. Auth remains valid between writes. The regression proves repeated valid auth leaves bytes and mtime unchanged, then updates at the interval; it failed before the fix. The original metadata-update test now exercises that interval. |
| S8 | File locking uses `try_lock` with a one-second deadline and a clear timeout. A held lock makes the watcher fail closed instead of stalling revocation indefinitely. The bounded-lock regression failed before the fix; the real TLS regression now proves active connections close while the lock remains held. The existing 8-thread/160-update and cross-process serialization tests remain strict and pass. |

`docs/crewdesk-hub.md` documents F4 (four effective attempts), S1 (wrong fingerprint permits offline code guessing), S3 (local relay ACL remains unverified), and S5 (paired devices can read profile environment values through panes). It also explains TLS 1.3, delayed last-seen metadata and private storage.

Win32 API contract consulted: [Microsoft GetNamedSecurityInfoW](https://learn.microsoft.com/windows/win32/api/aclapi/nf-aclapi-getnamedsecurityinfow). API allocations are released with LocalFree, token handles are owned, and every unsafe boundary includes its lifetime/buffer justification. Production does not run `icacls` or PowerShell; Windows ACL tests use absolute System32 Windows PowerShell and .NET ACL APIs inside isolated fixtures.

## Validation and exact results

The focused runners preserve the lead's private environment setup from `ci_env_test.ps1` and replace only its Cargo command. The final complete run uses the unchanged lead script itself. All tests use private homes/sockets and loopback listeners.

```text
cargo +1.96.1 test --locked --lib net:: -- --nocapture
40 passed; 0 failed; 0 ignored; 1148 filtered out; exit=0
evidence/security-net-green.log

cargo +1.96.1 test --locked --test lan_server -- --nocapture
22 passed; 0 failed; 0 ignored; 0 filtered out; exit=0
evidence/security-server-green.log

cargo +1.96.1 fmt --all --check
exit=0; evidence/security-fmt.log

cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
exit=0; evidence/security-clippy.log

pwsh -NoLogo -NoProfile -File docs/team/codex-round9/ci_env_test.ps1 -Root D:\CrewDesk -Out D:\CrewDesk\docs\team\r11-hub-titlebar\evidence\full-suite-3.log
exit=0
30 result blocks: 1307 passed; 0 failed; 6 ignored; 0 filtered out
main lib: 1183 passed; 0 failed; 5 ignored
LAN server: 22 passed; 0 failed; 0 ignored
sessions lib: 16 passed; 0 failed; 0 ignored
```

The six ignored tests retain their existing dispositions. Zero-test binary/doc-test blocks add zero to the totals. Targeted groups overlap the full suite and are not added to its unique total.

Original failures are retained in `evidence/security-f1-red.log`, `security-acl-red.log`, `security-profile-red.log`, `security-profile-acl-red.log`, `security-net-unit-red.log`, `security-server-red.log`, `security-tls-client-red.log` and `security-tls-firewall-red.log`. Windows ACL test setup first needed a normal drive path and direct .NET ACL APIs because the isolated Windows PowerShell module loader could not load Get-Acl; the retained ACL RED log is the actual inherited-ACL failure. The profile ACL RED after shared ACL integration demonstrates why the profile parent must use a separate lock entry point.

One intermediate complete library run (`security-lib-green.log`, despite its filename) was **FAIL**: 1182 passed / 1 failed / 5 ignored. The initial 250 ms deadline was too short under the existing 160-write contention test. It was increased to one second, then the strict stress/timeout tests and the final full suite passed. That earlier result is not counted as a passing suite. All 11 profile tests passed within that intermediate run and again within the final successful suite.

## Independent review, limits and handoff

Independent review: **APPROVE**, no open scoped findings (`review-codex-security-fixes.md`). The reviewer independently summed the final suite and matched all 17 candidate hashes against disk. The earlier eight-name-literal repair also has a separate **APPROVE** in `review-codex-full-suite-rename.md`. There is no self-approval or additional reviewer chain. Odin supplied permission/profile references; one server hierarchy query was unavailable, so the caller order was checked directly in source.

Current candidate hashes: `evidence/security-candidate-sha256.txt`. The only Cargo.toml change in this follow-up is the authorized `windows-sys` feature `Win32_Security_Authorization`. Cargo.lock is byte-identical to the pre-follow-up baseline:

```text
Cargo.lock SHA256 2D68686508F6811FCDEC12F1463A45582C2184AEA942B416E374AAE08074A2D0
Cargo.toml SHA256 76D8BE221D5CAB832FDFA23BA94B1BBC64B2E8D23242EDE929B5B2DEE151FEB0
full-suite-3.log SHA256 40FEEAC1E76E8D124FACD89C7B15CFFBA4C7CF73E0287768C95D0948524FEE6F
```

Human / Agent / Control: actual CLI tests exercise enable/status/pair/revoke and useful errors; agents use the same isolated CLI paths; LAN enablement, pairing and firewall administration remain explicit operator actions. Only fixture LAN/profile ACLs were changed during tests. No owner data ACL, live daemon, unsent pane draft, firewall setting or git state was mutated by this follow-up.

NOT_RUN: Linux/Armbian runtime and Unix permission tests on a Unix host, real LAN/non-loopback deployment, multi-user token impersonation, local relay Windows DACL acceptance, GUI interaction and hosted CI. The accepted S1/S3/S5 trust limits remain documented; passing these tests does not eliminate them.

```text
Agent Role: Authorized Codex Implementer
Instruction File: agents/implementer/AGENTS.md; brief-codex.md; lead-codex.md security BLOCK
Assigned Task: Seven rename failures, then F1/F2/F3/F5/F6/F7/F8/S2/S7/S8 fixes and F4/S1/S3/S5 documentation
Files Modified: net permissions/devices/pairing/server/CLI/TLS/client modules, profile source/tests, LAN regressions, docs/crewdesk-hub.md, Cargo.toml Win32 feature, follow-up reports
Tests Executed: RED regressions; net40; LAN server22; fmt; all-target Clippy; complete isolated workspace suite
Verification Results: PASS final suite 1307 passed / 0 failed / 6 ignored, Cargo exit0; fmt/Clippy exit0; independent scoped review APPROVE
Unresolved Issues: Documented trust limits and NOT_RUN platforms/UI/deployment/CI remain
Handoff Notes: READY_FOR_LEAD; only authorized Win32 Cargo feature added, Cargo.lock unchanged; no git mutations or live-daemon actions
```
