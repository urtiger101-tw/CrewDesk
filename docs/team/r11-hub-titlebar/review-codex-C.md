# C independent review

- task_id / actor_instance / next owner: `r11-hub-titlebar-C-review` / `/root/independent_review` / `/root` and `/root/w0_contracts`.
- Base: `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; candidate is an uncommitted shared working tree. This reviewer did not author C.
- Scope: `src/net/{server/mod,cli,tls,devices,pairing,limits}.rs`; shared protocol Debug and duplex regression changes only. `tests/lan_server.rs` supplies isolated acceptance evidence. Desktop/titlebar and D/E implementation are excluded.
- Write scope: this report; scratch only in ignored `target/r11-codex/review-c/`. Budget: one C review plus affected fixes; no Git mutation, external model, paid usage, live daemon connection/restart or firewall change.
- Acceptance: default-off listener, bounded pre-authentication, TLS/ALPN, exporter-bound pairing, hash-only token registry, source/admission limits, revocation/disable and both-direction bridge shutdown. Final C integration evidence is available; whole-project/default desktop validation remains a separate main/lead gate.

## Findings and disposition

| ID | Trigger / impact / evidence | Disposition |
| --- | --- | --- |
| C-1 / P1 | `src/net/server/mod.rs:485`: Windows accepted sockets inherited nonblocking mode from the watcher listener. Blocking rustls `complete_io` immediately returned WouldBlock, breaking real LAN handshakes. Author's first real integration run was 3 passed / 8 failed. Independent std-only reproduction: inherited mode returns WSA10035 at 0 ms; explicit `set_nonblocking(false)` receives a delayed byte at 150 ms. | **RESOLVED / PASS.** Explicit blocking mode is present; actual Pair succeeded independently and final real integration suite passes 12/12. |
| C-2 / P2, nonblocking limitation | `src/net/server/mod.rs:530` authenticates/persists a Pair before admission at line 559/local IPC availability. With `max_conns=1` and one held accepted peer, a second correct Pair gets Busy without an issued credential, while registry has two devices and pairing.json is gone. Real fixed-server scratch reproduction completed in 0.34 s. | Known recoverable limitation consistent with the specified auth → IPC → Busy order; no auth bypass or token disclosure. Main explicitly accepted this as nonblocking. No two-phase redesign required for this review. Free capacity, create a fresh code; optionally revoke the unused device record. |
| C-3 / P1 | `src/net/duplex.rs:170` local writer shutdown did not wake its own already-blocked Windows TCP reader while the peer remained open. This stalled the bridge worker and handle Drop. Independent pre-fix probe: shutdown returned 0 ms, reader returned only at its 1 s socket timeout (WSA10060), 855 ms after shutdown; exit 1. Peer stayed open and worker was joined. | **RESOLVED / PASS.** CancelIoEx targets the retained original socket handle; subsequent reads see the closed flag. Same real-module probe now wakes at shutdown with WSA10004, after-shutdown delay 0 ms, exit 0. Server pre-authentication retains its original socket in Arc and cancels that same handle. Independently rerun pre-auth Drop and established re-enable/Drop tests both pass. |

No prior C review report existed. W0's send-lock and serde findings stay resolved; C-3 exposes a distinct cancellation path that the earlier opposite-peer shutdown test did not exercise.

## Independent checks completed

Windows x86_64, Rust 1.96.1, cwd `D:/crewdesk`. Tests used private home/socket/temp beneath the ignored review directory; inherited `CREW*` values were removed. Cargo was not invoked, avoiding author target contention.

| Status | Check / evidence | Exit / result |
| --- | --- | --- |
| PASS | Copied the already-built core test executable to `target/r11-codex/review-c/net-tests.exe`; ran `net-tests.exe net:: --nocapture` | 0; 34 passed, 0 failed, including TLS identity reload, pairing budgets/HMAC binding, hash-only persistence, independent-handle/process locks, CIDRs/admission/time windows, protocol bounds/redaction and saturated/idle duplex. `net-tests.log`. |
| PASS | `rustc +1.96.1 --edition=2024 accepted_mode.rs`; `accepted_mode.exe` | 0; independent negative/positive Windows accepted-mode reproduction. `accepted-mode.log`. |
| FAIL before fix / PASS after fix | Direct `rustc` harness includes actual `src/net/duplex.rs`; `own_reader_shutdown.exe` | Before exit 1, after exit 0; peer retained throughout. New code cancels the blocked original-handle read immediately. `own-reader-shutdown-before.log` / `own-reader-shutdown-after.log`. |
| PASS (reproduction) | Direct-rustc scratch copy of real integration helpers, linked to current headless Crew library; ran only `review_busy_pair_consumes_code_before_returning_busy` | 0; observed Busy/no issued credential, two stored devices and absent pairing file. `busy-pair.log`. The passing harness records the limitation; it does not declare that behavior desirable. |
| PASS | Copied final rebuilt integration executable to `lan-tests-fixed.exe`; independently ran `--exact drop_cancels_raw_and_tls_preauthentication_reads --nocapture` | 0; 1 passed in 0.52 s. Covers raw-TCP and TLS-established pre-authentication handle Drop under 3 s. `preauth-drop-fixed.log`. |
| PASS | Same executable; independently ran `--exact token_authentication_disable_and_drop_close_both_bridge_directions --nocapture` | 0; 1 passed in 2.35 s. Real token auth, disable, re-enable and established handle Drop under 3 s. `reenable-drop-fixed.log`. |
| PASS (inspected author logs) | Final `cargo +1.96.1 test --locked --no-default-features --lib net::`; `cargo +1.96.1 test --locked --no-default-features --test lan_server -- --test-threads=1` | Main crate 35 passed; integration 12 passed, 0 failed, 0 ignored, in 23.52 s. Includes actual transparent IPC echo/revoke, absolute quiet/trickle deadlines, oversized hello, source/flood/IP-failure limits, corrupt-state fail-closed, ALPN, default disabled and real isolated CLI log secrecy. `target/r11-codex/c-net-final.log` / `c-lan-server-final.log`. Sessions crate's 0 filtered tests are not counted as evidence. |
| PASS (static) | Trust and persistence paths | Explicit ring provider/ALPN; 4 KiB length checked before allocation and absolute 5 s watcher deadline; default-disabled listener/CIDRs; token/proof constant-time comparison and dummy unknown-device comparison; single LAN file lock; private Unix-created files; no raw credentials in logs or device CLI output. |
| PASS | Revocation and cancellation paths | Device/config reload checks active controls and closes listener/connections; same-handle Windows cancellation wakes both pre-authentication and post-authentication readers. Real shutdown tests above passed. |
| BLOCKED (author evidence) | Default-feature project test build | 53 unrelated desktop_acme refactor errors; not repaired or claimed passed by this review. |
| NOT_RUN by reviewer | Whole-project Cargo/clippy/default desktop, complete all-12 integration repetition, GUI, Unix permission execution, Linux/aarch64, hosted CI | Final core/integration author logs were inspected distinctly; reviewer independently ran the two changed shutdown paths instead of duplicating all 12 at main's direction. |

Scratch compilation initially selected a different feature-build rustls rlib and omitted dirs. Compiler errors identified both harness inputs; explicit headless rustls rlib plus dirs fixed the harness. These were harness build errors, not product findings.

## Odin call log

Project `crewdesk` was established by W0 `project_analysis`; configured Rust LSP is available and writes are disabled. Every C call so far:

| Call | Result |
| --- | --- |
| `find_symbol`, `src/net/server/mod.rs`, empty query / limit 100 | Actual LSP declarations for configuration/control/start/watch/serve/pump returned. |
| `find_referencing_symbols`, `src/net/devices.rs`, `authenticate_at` | Real server serve call and helper-test references returned. |
| `call_hierarchy`, server zero-based 469:4, incoming | `watch` invokes `serve`; index completeness not proven. |
| `get_diagnostics_for_file`, server | Current; no errors/warnings, one inactive-unix hint. This predates the accepted-mode fix and is not a build proof. |
| `get_diagnostics_for_file`, devices | Current; 0 errors/warnings, 3 hints. |
| `get_diagnostics_for_file`, pairing | Current; 0 errors/warnings, 1 hint. |
| `get_diagnostics_for_file`, limits | Current; 0 diagnostics. |
| `get_diagnostics_for_file`, tls | Current; 0 errors/warnings, 1 hint. |
| `get_diagnostics_for_file`, revised duplex | Current; 0 diagnostics; not a clean-build proof. |
| `get_diagnostics_for_file`, final server | Current hash `691d...8532e`; 0 errors/warnings, one inactive-unix hint; not a clean-build proof. |

Stable helper SHA256 matches the tested author handoff:

```text
01160924846f8298ab7767894e56bb63181f57f2ba69475a93d039fb27ee800d  src/net/tls.rs
3b7e614e8e51f09b21d866fc2c5329f47f853b1fc991cb03f0558f64ef63c20c  src/net/devices.rs
43b6688bb12e4dd8741e52c203a8a656522c8bd12c4d458f23844f12060926fc  src/net/pairing.rs
6b812b05b453ed19e800038b000170f3e869a31b362b5d48099eb87f4cc9b9e3  src/net/limits.rs
691d5835384cc8fd9e6eb2a05bb3870bcc9bbba4daec456b50dbfe4f1188532e  src/net/server/mod.rs
487fb48f57eb48da7928831cb89b2d662defa6dac87be304250856535d2b2cc5  src/net/cli.rs
db67bb8979fe9ee9df264adb5bf6cf47acfe885e739802ee122f027c6762d5b1  src/net/proto.rs
028c205b5d0c0f0f5383fa6d7171d87a78f57d92e8939d0441ff5bf9df98b3a4  src/net/duplex.rs
c9c5a688570db259699f067bd25ca5d2e31b0cb42f2dac71077d9ff9fbb83028  tests/lan_server.rs
11cd13c0c5d3b6d630f79a04b43f4ca4be8c7a6722390e2a4cdacc3ab5b7720f  target/r11-codex/review-c/lan-tests-fixed.exe
```

Cancellation safety/lifetime check: both Shared and pre-authentication Control retain their actual socket owners in Arc throughout CancelIoEx; it does not close or transfer the handle. No pending pre-authentication read exists when the post-authentication socket is duplicated; the duplex writer then cancels the handle actually used by its reader. Closed/kill flags prevent subsequent useful work, and the watcher repeats cancellation until workers finish. The fix adds no polling, thread registration, public API or dependency change. Temporary stage instrumentation is removed. This is Windows source/runtime evidence; Unix execution remains NOT_RUN.

Human/Agent: C primitives and real Windows loopback transport acceptance PASS within the scope above; installed GUI and whole-R11 delivery NOT_RUN. Control: PASS within review scope; isolated loopback and private named pipe only. No open P0/P1 finding remains; C-2 is a recorded nonblocking limitation.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: C TLS/auth/limits/file/bridge review; r11-hub-titlebar-C-review
Files Modified: docs/team/r11-hub-titlebar/review-codex-C.md; ignored target/r11-codex/review-c scratch only
Tests Executed: Independent core net 34/34; accepted-mode probe; Busy pairing observation; own-reader shutdown negative/positive; final preauth Drop and established reenable/Drop tests 2/2; inspected final net35 and integration12 logs
Verification Results: PASS scoped C review and affected Windows behavior; NOT_RUN whole-project/default desktop/GUI/Unix/aarch64/hosted CI by reviewer
Unresolved Issues: C-2 recoverable nonblocking Busy-pairing limitation; whole-project validation remains main/lead-owned
Handoff Notes: C-1 and C-3 resolved with independent evidence. C source scope APPROVE; next owner main/lead integrates D/E and final validation. No production edits, Git mutation, live daemon connection/restart or external model call.
```

APPROVE
