# C hub management and integration

Plan: finish TLS/device/pairing/limit primitives, add the hot-reloading loopback-testable listener and local byte bridge, connect local management CLI, then validate actual transport before starting D/E.

Ownership: c_primitives owns tls.rs/devices.rs/pairing.rs/limits.rs; w0_contracts owns server/mod.rs and tests/lan_server.rs; main owns cli.rs, shared protocol/duplex and lib help wiring. Each author preserves others' changes. Separate evidence: report-codex-C-auth.md, report-codex-C-server.md, review-codex-C.md.

Management behavior: enable validates options and identity then starts an absent daemon without restart; disable preserves identity/devices; status/devices sanitize secrets; pair explicitly discloses only its six-digit code and full fingerprint to the operator; revoke removes devices for the watcher to disconnect. Wildcard listeners require an explicit CIDR. Firewall command is printed for manual execution only. Status reads fresh runtime.json count without a new IPC API.

Executed main command:

```text
CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex
cargo +1.96.1 build --locked --no-default-features --bins
Finished dev profile in 28.28s; exit 0 (existing clipboard dead-code warnings in headless mode).
Python subprocess CLI test: private temporary CREWDESK_HOME, unique CREWDESK_SOCKET and private log; loopback only.
PASS initial disabled, invalid port preserves files, enable/status/pair/devices/revoke error/disable, loopback closes, secret-free log
isolated CLI test daemon stopped
exit 0.
```

Core tests: `cargo +1.96.1 test --locked --no-default-features --lib net::` passed 34/34. The sessions secondary filter matched zero and is not counted. Default-feature test build at that time was BLOCKED by concurrent titlebar split errors, not a core pass.

First real transport integration uncovered Windows accepted sockets inheriting the listener's nonblocking mode: 8/11 cases failed immediately before TLS completion. A std-only loopback probe observed WouldBlock at 0ms despite a 150ms read timeout; the independent reviewer reproduced it. Explicit `tcp.set_nonblocking(false)` at the accepted connection boundary fixes the mode before TLS. Affected integration recheck and final review are recorded by their owners; this initial management smoke alone is not evidence of working TLS transport.

The remaining shutdown failure was a production duplex cancellation defect, not a fixture-only hang. A zero runtime count did not prove watcher termination. On Windows, shutdown through a duplicate socket does not cancel an already pending receive on the original handle; CancelSynchronousIo also failed the bounded probe. CancelIoEx on the exact original socket handle woke that receive. Duplex now cancels its retained original handle and rejects later reads; server preauth controls likewise retain the original accepted socket. This adds no idle polling or dependency. Independent before/after actual-duplex reproduction changed from socket-timeout failure to immediate cancellation.

Final C commands, with inherited CREW*/TMUXLIKE* removed and target fixed:

```text
cargo +1.96.1 test --locked --no-default-features --lib net::
35 passed; 0 failed; 1.16s; exit 0.
cargo +1.96.1 test --locked --no-default-features --test lan_server -- --test-threads=1
12 passed; 0 failed; 23.52s; exit 0.
```

Logs: target/r11-codex/c-net-final.log and c-lan-server-final.log. Integration covers actual paired TLS-to-private-IPC byte flow, token auth, existing-connection revoke, disable/re-enable, raw/TLS preauth and established Drop under three seconds, absolute quiet/trickle deadlines, CIDR rejection, 17th unauthenticated rejection, version/name/size/ALPN errors, malformed-state fail-closed and emitted token/code/proof absent from private logs.

Known recoverable limitation: a correct pairing attempt while capacity is full returns Busy after device issuance, consuming its code without delivering the credential. Free capacity and issue a fresh `lan pair`; optionally revoke the orphan device. Independent review classifies this P2, consistent with the specified auth-before-IPC ordering, rather than an auth bypass. No unapproved two-phase redesign was added.

Full workspace tests, real two-account login, Armbian, GUI and firewall/installer/swap actions NOT_RUN. D/E implementation starts after these C core/transport checks.

```text
Agent Role: Implementer (Codex)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: C local hub CLI and integration coordination
Files Modified: src/net/cli.rs; src/net/proto.rs secret Debug redaction; src/net/duplex.rs saturation and two-peer idle regressions; src/lib.rs LAN help; this report. Other C files have assigned authors and separate reports.
Tests Executed: headless bins; isolated CLI lifecycle; core35; TLS/IPC integration12; independent mode and cancellation reproductions
Verification Results: PASS C core/management/transport checks; independent disposition in review-codex-C.md
Unresolved Issues: default-feature titlebar build was blocked during C; recoverable Busy pairing limitation; remaining platforms and real accounts NOT_RUN
Handoff Notes: D/E released to implement after C validation; no live daemon tests, git mutations or firewall changes
```
