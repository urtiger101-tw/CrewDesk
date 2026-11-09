# Independent security review (Sonnet), 2026-11-09: BLOCK

Read-only review of the integrated hub, on top of e9def56. Auth core PASS: TLS pinning, pairing, tokens, handshake limits, bridge gating, secret hygiene, alias resolution.

## Must fix
- F1 MEDIUM: LAN never enabled, yet `watch` (`src/net/server/mod.rs:227-441`) wakes every 50 ms and every 1 s runs `devices::list_at`, `pairing::expire_at`, `write_runtime` with fsync. Reproduced: fresh home, no `lan.toml`, `lan\.lock` and `runtime.json` created, mtime advancing each second, 10 write ops in 10 s.
- F2 MEDIUM, HIGH on this machine: `write_atomic` (`src/net/devices.rs:74-97`) sets `0o600` only on Unix. Observed: `%APPDATA%\crewdesk` inherits `CodexSandboxUsers:(M,DC)`; `D:\` grants `Authenticated Users:(M)` to children. A principal with Modify on `lan\` can append its own `token_sha256` to `devices.json` and connect as a paired device, and can read `pairing.json`, `key.pem`, `client.json`. Consequence traced, not executed.

## Recommended
- F3 LOW: `authenticate_at` consumes the code before the capacity and local IPC checks (`mod.rs:530`, `:556`, `:569`), so a correct pairing can be lost and an orphan device left.
- F5 LOW: revoked-device retries count toward the per-IP block (`mod.rs:532-537`, `limits.rs:136-153`).
- F6 LOW: `lan revoke NAME` removes every device with that client-chosen name (`devices.rs:181`).
- F7 LOW: PowerShell quoting doubles only ASCII `'` (`profile.rs:124-137`); U+2018 to U+201B also quote (reproduced injection). Control characters in POSIX args (`profile.rs:80-85`).
- F8 LOW: firewall hint prints a `\?\` verbatim path (`cli.rs:76-79`).
- S2: TLS 1.2 still enabled (`tls.rs:80`, `client/mod.rs:146`).
- S7: `devices.json` fsync on every token auth (`devices.rs:235-238`).
- S8: `with_lan_lock` has no timeout; a hung CLI stalls the watcher and revocation.

## Accepted limits, to document
- F4: 4 effective pairing attempts, stricter than the spec.
- S1: if a user confirms a wrong fingerprint at first pairing, a rogue hub can brute-force the 6-digit code offline.
- S3: relay local socket has no explicit ACL; Linux abstract socket reachable by local users; Windows DACL unverified.
- S5: a paired device can read profile env values by running a pane.

Not verified by the reviewer: live revocation latency, Linux/Armbian paths, non-loopback bind, Windows pipe DACL of the relay, GUI menu interaction, full workspace tests.

# Re-verification, 2026-11-09: BLOCK (narrow)

F1, F2, F6, F7, F8, S2, S7, S8 verified at runtime or by trace. New findings:
- N1 MEDIUM (blocking, from the F3 fix): `src/net/server/mod.rs` `serve` now runs `limits.authenticate()` and `connect_local` before verifying credentials. A peer with a bogus token or proof reaches the local IPC, takes an authenticated slot, and can see `Busy`. Traced, not load-tested.
- N2 LOW: unknown or revoked ids are never counted per IP (8 of 8 attempts unthrottled).
- N3 LOW: an unsafe `lan` directory from a pre-fix build blocks every command; the message names neither the path nor the fix.
- N4 unverified: an elevated process may create objects owned by `BUILTIN\Administrators`, which owner verification would then refuse from a normal shell.
- Observation: a lock stall over 1 s drops live LAN sessions until the next tick (fail-closed).

# Final re-check, 2026-11-09: APPROVE

N1 fixed (credential check precedes capacity and local IPC; commit race safe; F3 preserved), N2, N3, N4 doc verified.

Follow-ups, LOW, affecting only `lan` directories from pre-release builds:
- U1: repairs are reported one object at a time.
- U2: `lan enable` can report success while the daemon refuses to listen on a leftover unsafe file; it should verify all state files first.
- U3: `lan status` fails on an old-format `runtime.json`.
- U4: the message says "rotate" but no rotate command exists; document the manual steps.

Still unverified: elevated-token owner behaviour (N4), Unix permissions, flood behaviour, relay socket DACL (S3).
