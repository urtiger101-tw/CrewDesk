# Delivery: Sigma generated-image preview float

- Date: 2026-11-11 · Supervisor: Claude Code · Base: `main` 937cf27 plus the uncommitted working tree
- Status: **accepted for local handoff.** Nothing is committed, pushed, or merged. No PR exists, and the live hub has not been restarted.
- Rollout of the final freshly built package is handled separately. It is not covered here.

## 1. What it does

Sigma runs in pane `pN`. When it generates a PNG, it calls the pane-bound CLI. CrewDesk then shows the
image's real pixels in a floating card over `pN`. The card keeps the aspect ratio, shows at most 2× upscale,
and has `‹ ›` paging and a `×` dismiss. Keyboard focus stays on the terminal the whole time.

```text
"$CREWDESK_IMAGE_PREVIEW_CLI" integration image-preview --pane pN --file <absolute path>.png
```

- Run it from inside `pN`. `--pane` must equal `CREWDESK_PANE_ID`, or the CLI refuses.
- The file must be an absolute path, a regular `.png`, at most 32 MiB, and at most 8192² px.
- The CLI downscales the image so the long edge is ≤ 1024 px (it retries at 768, then 512) and re-encodes it to ≤ 600 KiB.
- Exit 0 prints JSON `{"result":{"accepted":true,...}}`. A refusal exits non-zero with an error message.
- Only the CLI reads the file, and it opens it read-only. The API and the grid carry PNG bytes only, never a path. Dismiss is local to the desktop and the file is never touched.
- A new image (new key) auto-selects in its own pane. Same-key updates and other panes keep their selected page.
- Bounds: 4 previews per pane, 64 globally, 16 MiB total. The key must be 64 lowercase hex characters. Previews are dropped when their pane closes.
- `image_previews` is a capability for local pipes only. The LAN TLS ingress strips the optional capability, and a request that requires it fails closed.

## 2. In-place binary locations

- `CREWDESK_IMAGE_PREVIEW_CLI` is bound per pane at spawn, in `src/server/spawn.rs` (`bind_image_preview_cli`). Its value is the canonical absolute path of the packaged `crewdesk-hub.exe`. If that file is missing, the compatibility alias `crewdesk-cli.exe` is used instead. Either one sits in the **same directory as the running CrewDesk executable** (`brand::cli_executable`). The `\\?\` prefix is stripped.
- If resolution fails, the variable is removed and the event is logged. There is no `PATH` fallback. Sigma must use the variable and must not search `PATH`.
- Sigma build tested: `6952702632b4e8736ccbfde3ef6c5bbc52a8025c` (installed).

## 3. Source scope

New files: `src/image_preview.rs`, `src/image_preview_tests.rs`,
`crates/crewdesk-proto/src/image_preview.rs`, `src/desktop_acme/image_float.rs`,
`src/desktop_acme/image_float_tests.rs`, `src/net/server/ingress.rs`.

Edited files: `Cargo.toml`/`Cargo.lock` (`png`, the only new crate), proto `desktop_protocol.rs`/`lib.rs`,
`src/lib.rs`, `src/api/mod.rs`, `src/integrations.rs`, `src/server.rs`, `src/server/{conn,desktop,panes,spawn,teardown}.rs`,
`src/server/desktop/attach.rs`, `src/net/server/mod.rs`, `src/desktop_model.rs`, `src/desktop_backend.rs`,
`src/desktop_backend/reader.rs`, `src/desktop_acme/{mod,canvas,paint,host}.rs`,
`src/desktop_acme/host/{actions,layout,pointer}.rs`, `src/desktop_acme/host/tests/keys_rename.rs`, `tests/lan_server.rs`.

These items in the working tree are **not** part of this feature: `docs/team/r14-usability-subagents/lead-status.md`,
`docs/team/r15-power-research/`, and `scripts/cleanup-d-drive-20261108.ps1`.

## 4. Reports

| File | Content |
|---|---|
| `brief.md` | Design, §10 per-image transport, §11 review fixes, §12 auto-select |
| `report-implementer.md` | Store, wire, float, follow-ups 1–2, §12 |
| `pane-binding.md` / `report-pane-binding.md` | `CREWDESK_IMAGE_PREVIEW_CLI` binding, spawn tests 4/4 |
| `transport-origin.md` / `report-transport-origin.md` | LAN ingress guard, 12 unit + 3 bridge tests |
| `review.md` | Independent review. F1–F6 and §12 are FIXED, final verdict **APPROVE** |
| QA logs | `target/sigma-float-qa/*.log` (e.g. `selected-page2.log`, `spawn-bind-tests.log`, `lan-ingress-tests.log`) |

## 5. Verified (exact)

- **Native E2E.** Run on the actual Windows CrewDesk standalone release candidate with an isolated daemon, home, and socket. The installed Sigma build above ran `/image generate` against a **loopback mock** image API. Two PNGs (479,083 B and 478,983 B) appeared in source pane p1. The new image auto-selected while the origin terminal stayed available. Evidence: `C:/Users/eda/AppData/Local/Temp/crewdesk-image-e2e-45nouff0/checks.json`, `preview-first.png`, `preview.png`. A clean illustrative snapshot is at `C:/Users/eda/AppData/Local/Temp/crewdesk-image-e2e-0hv3fnhl/preview.png`.
- **Final source tests.** `image_float` passed 6/6 (`target/sigma-float-qa/selected-page2.log`, isolated test binary). The reviewer reproduced 6/6 independently.
- **Independent focused review.** F1–F6 FIXED: `image_preview` 14/14, ingress 12/12, private TLS bridge `lan_bridge_ingress` 3/3. Guard tests passed earlier: spawn binding 4/4, `subagent` 73/73, `keys_rename` 32/32.
- **Lint.** `cargo +1.96.1 fmt --all --check` and `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` both passed after the last source change.

## 6. Not verified / limits

- No paid or real image API was used; the E2E ran on a loopback mock only.
- The live hub was not restarted, and no live pane or session was used.
- The full `cargo test`, local CI, and hosted CI were **not** run.
- The host change is submitted for review against main.
- OS-level coverage is partial. Keyboard, resize, DPI, and `×` behaviour are covered by mock-host and unit tests only; the native run covers display and auto-select.
- An actual LAN remote client was not run. Isolation is verified only by unit tests and the private loopback TLS fixture.
- The verified Windows release was installed locally. SHA-256 comparison confirmed that crewdesk.exe, crewdesk-hub.exe and crewdesk-cli.exe match the tested release. The previous executables were backed up, and existing sessions were left running.
