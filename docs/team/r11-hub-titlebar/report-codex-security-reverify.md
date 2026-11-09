# Security re-verification follow-up

Authorization: `lead-codex.md` final "re-verification, N1 blocks" section and `review-sonnet-security.md` Re-verification. Main owns implementation; a separate reviewer will check this bounded candidate once.

Plan:

1. N1: reproduce invalid credentials receiving Busy/reaching local IPC. Add side-effect-free token/proof verification before capacity and IPC, followed by a locked recheck/commit. Retain failed-proof budgets, F3 unchanged-file assertions and safe stale-credential rejection.
2. N2: separately count unknown/revoked ids per IP with a 30-per-minute threshold; retain the existing credential-failure threshold and wire rejection shape.
3. N3: include the exact path and an explicit, narrowly scoped manual repair command in ACL errors, with exposure/rotation/re-pair guidance. Do not execute repairs automatically or change owner logic.
4. N4: document normal non-elevated `lan enable`. Run focused regressions, fmt, Clippy, then the unchanged isolated suite harness to `evidence/full-suite-4.log`; obtain one scoped independent review.

Owned source: `src/net/{devices,pairing,limits,permissions,cli}.rs`, `src/net/server/mod.rs`, `tests/lan_server.rs`, `docs/crewdesk-hub.md` and follow-up reports. No Cargo manifest/lock, desktop, live daemon, firewall or git mutation is needed.

## Changes and regression evidence

| Item | Implementation and verification |
| --- | --- |
| N1 | `devices::verify_at` compares tokens or checks the current proof without changing credential data. `serve` returns on rejection before `limits.authenticate` or `connect_local`. Only a verified credential can reserve capacity and open IPC. `authenticate_for_server_at` then rechecks the token/current proof under the LAN lock and commits the device/code transaction. A consumed or replacement code causes a read-only rejection; a revoked token cannot be resurrected. Failed preflight proofs spend their existing persisted attempt budget in a separate rejection-only path that cannot issue credentials. |
| N1 / F3 | Real TLS regressions count IPC accepts and show bogus token/proof requests produce no local IPC accepts and never return Busy at authenticated capacity. Existing correct-pairing Busy regressions still compare the exact pairing/device bytes for full capacity and unavailable IPC. Pure tests prove token/proof preflight leaves bytes/mtime unchanged, a competing pairing commit succeeds only once, and a stale request neither changes the replacement code's attempts nor creates a device. A real TLS test proves three rejected proofs spend attempts without touching IPC, then the fourth valid attempt succeeds. |
| N2 | Unknown/revoked ids have their own per-IP 30-attempt/60-second queue and one-minute block. Known incorrect tokens and rejected proofs retain the five-attempt/five-minute policy. Both token rejection cases remain `Unauthorized`; blocked later TCP connections close as before. Eight revoked retries still allow another device on that IP to pair. Block expiry uses `max(existing, proposed)` so an already accepted unknown request cannot shorten a stronger existing block. |
| N3 | ACL failures now name the exact path and print a manual System32 Windows PowerShell command plus exposure/rotate/re-pair guidance. The script sets only that file/directory DACL; it does not set an owner, change a parent or run automatically. Path characters are emitted as decimal UTF-16 data, not interpolated shell syntax. The actual printed command is exercised on a fixture whose path includes ASCII/smart quotes and semicolon text. The test checks no injected marker executes, both exact file/directory ACLs become private, the owner remains accepted, parent SDDL is unchanged and file bytes are preserved. The empty-unsafe-LAN enable path also preserves the full actionable error instead of replacing it with a generic context. |
| N4 | `docs/crewdesk-hub.md` now explicitly requires a normal, non-elevated Windows shell for `lan enable`, explains Administrators-owned files may be refused later, and states that the owner is not changed automatically. Existing ownership logic is unchanged. |

Before fixes, `evidence/reverify-red.log` records **0 passed / 3 failed**, Cargo exit 101: bogus credentials reached IPC twice, an invalid token received Busy at capacity, and 30 unknown-id retries were unthrottled. `reverify-acl-red.log` records the actual CLI error missing its path (**0/1**, exit 101).

One intermediate LAN run (`reverify-server.log`) was **FAIL**, 25 passed / 1 failed: moving credential rejection earlier omitted the existing sanitized authentication-event log. The marker was restored in the preflight rejection path; no log/secrecy assertion was weakened. The next server run passed 26/26, and the final server run with the empty-directory error regression passed 27/27.

The independent reviewer found two concrete issues in the first N2/N3 implementation. Both were reproduced before correction: `reverify-limit-red.log` fails when an in-flight unknown request shortens a 300-second block to 60 seconds; `reverify-repair-red.log` fails because a smart quote in a path executes the fixture's output marker. Monotonic block expiry and numeric UTF-16 path data fix those cases. `reverify-enable-red.log` separately proves the empty-directory CLI context used to suppress the error detail. All original failure logs remain local evidence.

## Current checks

Focused test runners reuse the lead's isolated environment setup, replacing only its Cargo invocation. The complete suite uses the unchanged script itself. All listeners are loopback and each daemon fixture has its own HOME/socket.

```text
cargo +1.96.1 test --locked --lib net:: -- --nocapture
46 passed; 0 failed; 0 ignored; 1148 filtered out; exit=0
evidence/reverify-net-complete.log

cargo +1.96.1 test --locked --test lan_server -- --nocapture
27 passed; 0 failed; 0 ignored; 0 filtered out; exit=0
evidence/reverify-server-complete.log

cargo +1.96.1 fmt --all --check
exit=0; evidence/reverify-fmt.log

cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
exit=0; evidence/reverify-clippy.log
```

Final complete suite:

```text
pwsh -NoLogo -NoProfile -File docs/team/codex-round9/ci_env_test.ps1 -Root D:\CrewDesk -Out D:\CrewDesk\docs\team\r11-hub-titlebar\evidence\full-suite-4.log
exit=0 (directly observed runner output and outer process exit)
30 completed result blocks: 1318 passed; 0 failed; 6 ignored; 0 filtered out
main lib: 1189 passed; 0 failed; 5 ignored; 28.82s
LAN server: 27 passed; 0 failed; 0 ignored; 10.51s
sessions lib: 16 passed; 0 failed
full-suite-4.log SHA256 1E94CC3DD409D280178DF08D9C14DF5DF9C31FC9B89EC57668E799AB42AEA017
```

Zero-match secondary test groups and zero-test binaries/doc tests are not counted as passes. The six existing ignored tests remain ignored. Focused groups overlap the full suite rather than adding to its total. The final complete suite covers the latest monotonic-limit, UTF-16 repair and CLI error propagation changes.

Independent review: **APPROVE**, no open scoped findings (`review-codex-security-reverify.md`). The reviewer independently matched all 10 candidate hashes and summed the completed full suite. Both concrete N2/N3 findings and the additional CLI error propagation case were rechecked within this one review. Main does not self-approve.

Candidate source hashes: `evidence/security-reverify-candidate-sha256.txt` (10 entries). Cargo.toml SHA256 remains `76D8BE221D5CAB832FDFA23BA94B1BBC64B2E8D23242EDE929B5B2DEE151FEB0`; Cargo.lock remains `2D68686508F6811FCDEC12F1463A45582C2184AEA942B416E374AAE08074A2D0`. No dependency, desktop, owner logic, live-daemon, firewall or git mutation was made in this follow-up.

NOT_RUN: real non-loopback deployment, a hostile second OS user, Linux/Armbian runtime, GUI interaction, real account sessions and hosted CI. Earlier documented trust limits remain in `docs/crewdesk-hub.md`.

Human / Agent / Control: actual CLI tests preserve actionable errors and explicit enable/pair/revoke workflows; agents exercise the same isolated entry points; repair remains a reviewed manual command, failed auth stays outside IPC/admission, and no owner/live-daemon/firewall/git boundary was changed.

```text
Agent Role: Authorized Codex Implementer
Instruction File: agents/implementer/AGENTS.md; brief-codex.md; lead-codex.md re-verification section
Assigned Task: N1 mandatory auth ordering and N2/N3/N4 follow-up
Files Modified: net devices/pairing/limits/permissions/CLI/server; LAN tests; docs/crewdesk-hub.md; follow-up/current handoff reports
Tests Executed: failing regressions retained; net46; real LAN/CLI27; fmt; locked workspace/all-target Clippy; full isolated workspace suite
Verification Results: PASS full suite1318/0failed/6ignored, Cargo exit0; fmt/Clippy exit0; scoped independent review APPROVE
Unresolved Issues: Existing ignored tests and documented NOT_RUN platforms/deployment/UI/accounts/CI remain
Handoff Notes: READY_FOR_LEAD; Cargo.toml/lock unchanged; no owner logic, git, live-daemon or firewall mutation
```
