# Brief: LAN setup inside CrewDesk settings

Read `AGENTS.md`, then `agents/implementer/AGENTS.md`, then this file. You are the implementer (Sigma with `gpt-6.1-sol` xhigh). Branch `feat/lan-settings-ui` in `D:\CrewDesk`.

In this run you have file tools only. Shell commands are unavailable, so do not try to build. The supervisor runs fmt, clippy and tests and sends you any errors. Write code that compiles under Rust 2024, toolchain 1.96.1, with no new crates.

## Goal

The simplest possible LAN setup, done entirely in the CrewDesk GUI, without weakening security.

### Hub machine

Settings dialog gets a button `LAN access…` / `區網連線…` that opens a new LAN dialog.

- Off state: one line warning that a paired computer can run commands as this user, and an Enable button.
- Enable detects everything automatically:
  - the primary private IPv4, using the UDP connect method (no packets sent). It must be RFC 1918. Otherwise show a clear error and change nothing.
  - port 7420
  - allow-list: that address's /24
  - never bind `0.0.0.0`
- On state: the address, connected count, `Create connection code`, Disable, and up to 5 paired devices, each with Revoke.
- `Create connection code` produces one string: `lan://HOST:PORT#CODE#sha256:64HEX` (address, 6-digit code, full certificate fingerprint). Show it with a Copy button and a line saying it expires in 5 minutes and grants full access.
- Windows only: `Open firewall` runs netsh with the same rule as `src/net/cli.rs`, elevated with ShellExecuteExW verb `runas`, so the user sees the normal UAC prompt. Use the absolute System32 netsh path. Report failure or cancel as a status line. Add one `windows-sys` feature only if needed. No button on other platforms.

### Client machine

The existing Machines dialog gets one text field for pasting the connection string and a Connect button. Keep at most one short line about SSH, and change the stale `crewdesk-cli` text there to `crewdesk-hub`.

- Connect parses the string, pins the embedded fingerprint (no TOFU prompt), runs the existing pairing, and saves the machine and credentials exactly as `machine add lan://` does (same catalog edit path, see `src/remote.rs`). Then send the existing `GuiAction` that refreshes hubs.
- Label defaults to the hub's name, made unique if taken, and must pass `validate_label`.
- Show success or a friendly error in the dialog. Clear the field after success.

## Requirements

1. Shared non-GUI logic goes in new `src/net/setup.rs`, reused by `src/net/cli.rs` and `src/net/client/pair.rs` instead of duplicating: enable, disable, status, create_invite, list devices, revoke, parse_invite, join. Keep every existing CLI behaviour and message. The GUI path must never read stdin or write stderr.
2. The GUI thread must never block. Enable, invite, join, revoke, firewall and status run on a background thread, with results over a channel and a repaint wake through the existing `Remote` wake in `host.rs`. Show a busy state, ignore repeated clicks while busy, drop late results if the dialog closed.
3. New GUI code goes in new `src/desktop_acme/lan.rs` where practical. Keep edits to `host.rs` small. `dialogs.rs` must stay under 800 lines. Use `RenameField`-style editing for the paste field, including Ctrl+V and IME, reusing existing helpers. Bilingual strings through `pick(zh, en, zh)`.
4. Security, mandatory:
   - The connection string contains a live secret. Never log it, never put it in error text, and do not keep it after the dialog closes or after success.
   - Copy to the clipboard only on explicit Copy.
   - Reject malformed strings without echoing them.
   - The fingerprint must parse via `verifier::parse_fingerprint` and be passed as the pin.
   - Enable must run the same `ensure_lan_dir`, `restrict_private` and validate steps as the CLI, and show permission errors.
   - Do not change server, TLS, pairing or device-storage security behaviour.
5. Unit tests:
   - `parse_invite` accepts valid input and rejects malformed input without echoing the code
   - private-address check and /24 derivation (10.x, 172.16-31.x, 192.168.x accepted; public and loopback rejected)
   - dialog parts for off and on states and the paste field
   - busy state ignores repeated clicks
   - a late result after close is dropped
   - the field is cleared after success
6. No `unwrap` in production paths. Must pass `cargo +1.96.1 fmt --check` and clippy `-D warnings`.

## Files you own

`src/net/setup.rs` (new), `src/net/mod.rs`, `src/net/cli.rs`, `src/net/client/pair.rs`, `src/remote.rs` (only to reuse the catalog edit path), `src/desktop_acme/lan.rs` (new), `src/desktop_acme/mod.rs`, `src/desktop_acme/canvas.rs`, `src/desktop_acme/model.rs`, `src/desktop_acme/dialogs.rs`, `src/desktop_acme/dialogs_tests.rs`, `src/desktop_acme/host.rs`, and `Cargo.toml` for one `windows-sys` feature if required. Nothing else. No git commands.

## Report

End with the report block from `AGENTS.md`, and list anything you could not determine.
