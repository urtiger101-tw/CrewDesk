# Fix brief: LAN bridge strips `image_previews` at ingress (transport origin)

- Date: 2026-11-11 · Supervisor: Claude Code · Implementer: third agy (independent of the
  primary and the `spawn.rs` agy) · Reviewer: arranged by owner (not the author)
- Report: `docs/team/sigma-generated-image-pane/report-transport-origin.md`
- Read first: root `AGENTS.md`, `agents/implementer/AGENTS.md`, `docs/principles.md`, then this.

## 1. Finding (independent review, reproduce before fixing)

The authenticated LAN bridge opens a plain local IPC connection with
`connect_local(local_base)` (`src/net/server/mod.rs:623`) and then copies bytes blindly with
`pump` (`src/net/server/mod.rs:698-705`, `fn pump` at `:711`). The daemon therefore sees every
LAN request as a local client: `handle_conn` builds `AttachGrid(..., true)`, so
`withhold_unfit_image_previews(&mut welcome, local)` (`src/server/desktop/attach.rs:93`) never
withholds `image_previews` from remote devices. The desktop local-vs-remote gate is bypassed.

## 2. Goal

A real, tested **transport boundary in the LAN bridge**: remote clients can never be granted
`image_previews`, while direct local clients keep it unchanged.

Required approach: in the upstream direction (TLS reader → local IPC) only, parse the **first**
CrewDesk frame (u32 little-endian length + JSON `ClientMsg::Hello(Command)`, see
`src/proto/hello.rs`) with a hard bound, and if it is `Hello(AttachGrid(GridHello))`:

- remove every `"image_previews"` from `optional_capabilities`;
- if `"image_previews"` is in `required_capabilities`, fail closed: close the bridge without
  forwarding anything to local IPC (a remote may not demand it);
- re-serialize with the same wire encoding and a corrected length prefix, then forward.

Anything else (non-`AttachGrid` command, unknown tag, unparsable JSON, length over the bound)
is forwarded **byte-identical**; the daemon keeps rejecting what it rejects today. After the
first frame, revert to the existing transparent `pump` for the rest of the connection.

An equally sound alternative is acceptable only if it is minimal, isolated to your owned files,
and makes the daemon see the bridge connection as remote. Argue it in the report before
building it; if it needs any file in §4 "Not yours", stop and report instead.

## 3. Hard requirements

- Bound: never buffer more than `desktop_protocol::MAX_FRAME_BYTES` (+4 header bytes) for the
  inspection; never allocate from an untrusted length before checking it.
- Preserve every byte after the first frame, including bytes that arrive in the same TLS read
  as the frame tail. No reordering, no dropped or duplicated bytes, framing unchanged.
- Partial input: the header and body may arrive split across many reads; EOF mid-frame forwards
  what was received (or closes) without panicking; `kill` is honoured while waiting.
- Both directions keep working; the downstream pump (local IPC → TLS writer) is started exactly
  as today and is never blocked by the upstream inspection.
- No deadlock on authentication handover: do the inspection inside the upstream thread, after
  `respond(... Accepted ...)`, `control.ready` and `writer` are set as now. Do not read client
  frames before the `Accepted` reply is written. Timeouts and `shutdown()` behaviour unchanged.
- Local direct IPC clients are untouched (no change to `src/server/**`).
- No new crates. No `unwrap()` on network data in production code.

## 4. Owned files

Yours:

- `src/net/server/mod.rs` (only the bridge hand-off around `:690-707`)
- new `src/net/server/ingress.rs` (+ `mod ingress;`) holding the bounded first-frame
  inspector as a pure, unit-tested function over `Read`/`Write`
- `tests/lan_server.rs` (new tests only, reuse its existing fixture: `start_at`, the fake
  `local_name` IPC listener, `free_address`, `until`)
- `src/proto/hello.rs` only if a small shared parse/encode helper is indispensable; say why

Not yours (owned by the primary agy, `brief.md` §5, or the `spawn.rs` agy): `src/server/**`
including `conn.rs`, `desktop.rs`, `desktop/attach.rs`, `spawn.rs`;
`crates/crewdesk-proto/**`; `src/image_preview*.rs`; `src/desktop_*`; `src/lib.rs`;
`Cargo.toml`/`Cargo.lock`; all docs except your report; `AGENTS.md` files; CI; Sigma; AcmeUI.

## 5. Required tests

Unit (`ingress.rs`): optional `image_previews` stripped and other capabilities, order and all
other fields kept; required `image_previews` fails closed with nothing written; non-grid hello,
garbage JSON and over-bound length forwarded byte-identical; frame split into 1-byte reads;
trailing bytes in the same read preserved; EOF mid-header and mid-body.

Bridge ingress (`tests/lan_server.rs`, real `start_at` bridge on loopback with the fake local
IPC, as the existing tests do): a paired remote sends `AttachGrid` with optional
`image_previews` plus extra trailing bytes; the fake local IPC receives a valid frame without
`image_previews` followed by the trailing bytes verbatim; downstream bytes reach the client; a
non-grid command passes byte-identical. Local direct: a direct IPC client is not routed through
the inspector and the existing `withhold_unfit_image_previews(..., true)` test still passes.

## 6. Checks

`cargo +1.96.1 fmt --all --check`; `cargo +1.96.1 clippy --locked --workspace --all-targets --
-D warnings`; `cargo test --test lan_server` and `cargo test net::server` (targeted; full
`cargo test` only isolated). Paste exact commands and pass/fail counts. No Git of any kind.

## 7. Note for the first author (primary agy; supervisor relays, do not fix it yourself)

In `src/image_preview_tests.rs`: `make_png` must write a complete pixel buffer
(`width * height * channels` bytes) so the encoder does not fail; and `PreparedPreview` needs
`#[derive(Debug)]` (in `src/image_preview.rs`) for the tests' `unwrap_err()` to compile.

## 8. Report

Write `report-transport-origin.md`: reproduction of §1 before the fix, design, diff summary,
test evidence, and the standard block from root `AGENTS.md`.
