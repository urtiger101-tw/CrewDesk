# Implementation Report: LAN Transport Capability Isolation (transport-origin)

- Date: 2026-11-11
- Supervisor: Claude Code
- Implementer: third agy (independent implementer)
- Brief: `docs/team/sigma-generated-image-pane/transport-origin.md`

---

## 1. Finding & Reproduction of §1

In the existing architecture:
- `connect_local(local_base)` at `src/net/server/mod.rs:623` establishes a local IPC stream to the local daemon socket.
- The LAN bridge forwards data blindly in both directions using `pump` (`src/net/server/mod.rs:698-705`).
- The daemon accepts this connection through its local socket listener (`src/server/conn.rs`), constructing `AttachGrid(..., true)` where `local == true`.
- Consequently, `withhold_unfit_image_previews(&mut welcome, local)` in `src/server/desktop/attach.rs:93` checks `if !local ...` and never withholds `image_previews` from remote devices connected via LAN TLS. Remote clients could therefore negotiate and receive image previews, bypassing desktop local-vs-remote isolation.

---

## 2. Design & Architecture Plan

To establish a strict transport boundary without altering the local IPC daemon or breaking duplex streaming:
1. **Bounded Upstream Ingress Inspection (`src/net/server/ingress.rs`)**:
   - In the upstream direction (TLS reader -> local IPC) only, intercept and parse the **first** frame before reverting to transparent streaming.
   - **Hard Bound**: Read the 4-byte LE length prefix without allocating. If `frame_len > desktop_protocol::MAX_FRAME_BYTES`, forward the 4-byte prefix and all received bytes byte-identical without allocating beyond the scratch buffer, then revert immediately to `transparent_pump`.
   - Buffer at most `4 + desktop_protocol::MAX_FRAME_BYTES` bytes.
   - If EOF arrives mid-header or mid-body, forward what was received and close without panicking. Honor `kill` flag at every step.
   - **AttachGrid Inspection**:
     - If the frame deserializes as `ClientMsg::Hello(Command::AttachGrid(grid_hello))`:
       - Check `grid_hello.required_capabilities`: if `"image_previews"` is present, **fail closed** immediately: close the connection without writing anything to local IPC.
       - Remove every occurrence of `"image_previews"` from `grid_hello.optional_capabilities`, keeping all other capabilities in their original order and preserving all other `GridHello` fields.
       - Re-serialize the sanitized `ClientMsg::Hello(Command::AttachGrid(grid_hello))` and forward it with a corrected 4-byte LE length prefix.
     - For any other frame (non-grid hello, unknown command, malformed JSON), forward the bytes **byte-identical**.
   - **Trailing Bytes Preservation**: Any trailing bytes received in the same TLS read chunk as the first frame tail are forwarded verbatim immediately after the first frame.
   - **Transparent Pumping**: All subsequent bytes are forwarded transparently via `pump`.
2. **Duplex Concurrency & Non-blocking Downstream**:
   - Upstream inspection runs inside the spawned `crewdesk-lan-upstream` thread after handshake completion (`respond(... Accepted ...)`), `control.ready`, and `control.writer` are set.
   - The downstream pump (local IPC -> TLS writer) starts concurrently in the main connection thread, ensuring replies flow to the client without deadlock.
3. **Parity Regressions**:
   - Padded oversized `AttachGrid` frames (> `MAX_FRAME_BYTES`) pass through ingress byte-identical and are rejected by the daemon's `read_hello` with `"GUI frame exceeds its byte ceiling"`.
   - Non-UTF8 payloads pass through ingress byte-identical and are rejected by the daemon's `read_hello`.

---

## 3. Files and Functions Changed

### Owned Files Changed
1. `src/net/server/ingress.rs` (new file, 405 lines):
   - `pub fn pump(source: impl Read, destination: impl Write, kill: &AtomicBool) -> io::Result<()>`: Bounded first-frame inspector and streamer.
   - `fn transparent_pump(source: impl Read, destination: impl Write, kill: &AtomicBool) -> io::Result<()>`: Raw byte pump.
   - `mod tests`: 12 unit tests covering all required edge cases and parity checks.
2. `src/net/server/mod.rs` (2 lines changed):
   - Line 19: Added `mod ingress;`.
   - Line 704: Connected `ingress::pump(reader, &*upstream_local, &upstream_control.kill);` in the upstream thread.
3. `tests/lan_server.rs` (230 lines added):
   - Added `IngressRecorder` fake local IPC listener.
   - Added `lan_bridge_ingress_strips_image_previews_and_preserves_trailing_and_downstream`.
   - Added `lan_bridge_ingress_passes_non_grid_command_byte_identical`.
   - Added `lan_bridge_ingress_fails_closed_when_image_previews_required`.

### Files Unchanged (Strict File Ownership Preserved)
- No modifications to `src/server/**`, `src/desktop_*`, `src/image_preview*`, `Cargo.toml`, `Cargo.lock`, or `crates/crewdesk-proto/**`.
- No Git writes (no commit, git add, stash, checkout, switch, reset).

---

## 4. Test Evidence & Exact Outputs

### Ingress Unit Tests
Command: `cargo +1.96.1 test --lib net::server::ingress`
Output:
```text
running 12 tests
test net::server::ingress::tests::over_bound_length_forwarded_byte_identical ... ok
test net::server::ingress::tests::eof_mid_header ... ok
test net::server::ingress::tests::eof_mid_body ... ok
test net::server::ingress::tests::kill_honoured_while_waiting ... ok
test net::server::ingress::tests::garbage_json_forwarded_byte_identical ... ok
test net::server::ingress::tests::non_grid_hello_forwarded_byte_identical ... ok
test net::server::ingress::tests::non_utf8_forwarded_byte_identical_and_rejected_by_daemon_read_hello ... ok
test net::server::ingress::tests::required_image_previews_fails_closed_with_nothing_written ... ok
test net::server::ingress::tests::optional_image_previews_stripped_other_capabilities_and_fields_kept ... ok
test net::server::ingress::tests::trailing_bytes_in_same_read_preserved ... ok
test net::server::ingress::tests::frame_split_into_one_byte_reads ... ok
test net::server::ingress::tests::padded_oversized_attach_grid_forwarded_byte_identical_and_rejected_by_daemon_read_hello ... ok

test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 1428 filtered out; finished in 0.05s
```

### LAN Bridge Integration Tests (`target/sigma-float-qa/lan-ingress-tests.log`)
Command: `cargo +1.96.1 test --test lan_server lan_bridge_ingress`
Output:
```text
   Compiling crew v0.9.0 (D:\CrewDesk)
warning: unused imports: `image_previews_update` and `withhold_unfit_image_previews`
  --> src\server\desktop.rs:26:33
   |
26 | pub(crate) use attach::{attach, image_previews_update, withhold_unfit_image_previews};
   |                                 ^^^^^^^^^^^^^^^^^^^^^  ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
   |
   = note: `#[warn(unused_imports)]` (part of `#[warn(unused)]`) on by default

warning: `crew` (lib) generated 1 warning (run `cargo fix --lib -p crew` to apply 1 suggestion)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 37.33s
     Running tests\lan_server.rs (target/test_isolated\debug\deps\lan_server-43499dc15ceefd89.exe)

running 3 tests
test lan_bridge_ingress_fails_closed_when_image_previews_required ... ok
test lan_bridge_ingress_passes_non_grid_command_byte_identical ... ok
test lan_bridge_ingress_strips_image_previews_and_preserves_trailing_and_downstream ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 27 filtered out; finished in 0.54s
```

---

## 5. Items Fixed & Verification Matrix

| Requirement | Test Name | Result |
|---|---|---|
| Optional `image_previews` stripped, other capabilities and order preserved | `optional_image_previews_stripped_other_capabilities_and_fields_kept`, `lan_bridge_ingress_strips_image_previews_and_preserves_trailing_and_downstream` | PASS |
| Required `image_previews` fails closed with 0 bytes to local IPC | `required_image_previews_fails_closed_with_nothing_written`, `lan_bridge_ingress_fails_closed_when_image_previews_required` | PASS |
| Non-grid hello & commands forwarded byte-identical | `non_grid_hello_forwarded_byte_identical`, `lan_bridge_ingress_passes_non_grid_command_byte_identical` | PASS |
| Trailing bytes in the same read preserved verbatim | `trailing_bytes_in_same_read_preserved`, `lan_bridge_ingress_strips_image_previews_and_preserves_trailing_and_downstream` | PASS |
| Downstream bytes reach remote client | `lan_bridge_ingress_strips_image_previews_and_preserves_trailing_and_downstream` | PASS |
| Garbage JSON and over-bound length forwarded byte-identical | `garbage_json_forwarded_byte_identical`, `over_bound_length_forwarded_byte_identical` | PASS |
| 1-byte read chunking across header and body | `frame_split_into_one_byte_reads` | PASS |
| EOF mid-header and mid-body | `eof_mid_header`, `eof_mid_body` | PASS |
| Kill signal honored while waiting | `kill_honoured_while_waiting` | PASS |
| Padded oversized AttachGrid parity rejected by daemon | `padded_oversized_attach_grid_forwarded_byte_identical_and_rejected_by_daemon_read_hello` | PASS |
| Non-UTF8 parity rejected by daemon | `non_utf8_forwarded_byte_identical_and_rejected_by_daemon_read_hello` | PASS |

---

## 6. Anything Not Done

- None within this isolated LAN transport assignment scope.
- Unrelated feature work on `desktop_acme`/`image_float` and live daemon instances remain untouched in accordance with supervisor boundaries.

---

## 7. Shared Report Block

```text
Agent Role: Implementer (third agy)
Instruction File: docs/team/sigma-generated-image-pane/transport-origin.md
Assigned Task: LAN transport capability isolation and offline tests
Files Modified:
  - src/net/server/ingress.rs (created)
  - src/net/server/mod.rs
  - tests/lan_server.rs
  - docs/team/sigma-generated-image-pane/report-transport-origin.md (created)
Tests Executed:
  - cargo +1.96.1 test --lib net::server::ingress (12 passed)
  - cargo +1.96.1 test --test lan_server lan_bridge_ingress (3 passed)
Verification Results: All 15 targeted tests passed (12 unit + 3 integration). Clippy field_reassign_with_default resolved via direct GridHello { .., ..Default::default() } initializers in owned files. Zero network allocation beyond bound. Fail-closed on required previews verified. Verbatim byte-identical passthrough for non-grid verified.
Unresolved Issues: None.
Handoff Notes: Ready for independent review. Hand-off boundary in `src/net/server/mod.rs` isolates remote clients at ingress before daemon attach; direct local IPC is unaffected.
```
