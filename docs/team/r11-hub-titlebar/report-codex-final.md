# Codex r11 integration handoff

Implemented W0, F, C, D and E, then the lead-released real new-tab menu/host badge wiring. Follow-up work corrected eight stale rename literals, the lead's security BLOCK findings and the later N1–N4 re-verification. The lead finalized version 0.7.0 and removed the temporary Cargo patch block. The first security follow-up added only the authorized `windows-sys` ACL feature; Cargo.lock is unchanged from that finalized baseline. N1–N4 change neither Cargo file nor owner logic. No commit, push, branch operation, service swap, firewall change or installer execution was performed.

## Delivered behavior

- `crewdesk-hub` and the compatible `crewdesk-cli` alias; packaged resolver prefers hub and preserves guard/sibling validation and old SSH binary compatibility.
- Default-off, pinned TLS LAN transport with exporter-bound pairing, hash-only device registry, limits, hot enable/disable/revoke, bounded handshake and local IPC bridge. Windows accepted-socket mode and original-handle cancellation defects were reproduced and fixed.
- LAN machine catalog/client/relay and multi-hub desktop backend. Credentials remain private; removing an alias preserves credentials still used by another alias.
- Managed/config profiles, CLI and remote list, quoting and env/cwd priorities, profile-tagged panes and name-based restore. Runtime profile env defaults never enter snapshot env maps; legacy snapshots and None wire bytes remain compatible.
- Real hub/profile new-tab rows, unavailable rows disabled, selected hub/profile routing, remote host badges and opening-only hub/profile refresh. Existing caption, pointer, CloseTab, IME and Enter-cancels behavior is retained.

## Earlier implementation verification

The earlier checks below used toolchain 1.96.1 and `CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex`. Runtime fixtures used separate homes/sockets and loopback listeners; parent test environments were isolated and the Windows OS USERPROFILE retained. The current full-suite follow-up uses the unchanged lead isolation script, whose target directory is `D:/CrewDesk/target`.

| Scope | Result | Evidence under target/r11-codex |
|---|---|---|
| W0/C net and real server bridge | PASS 35 + 12 | c-net-final.log; c-lan-server-final.log |
| Root profile/workspace/API/remote unit groups | PASS 12 / 15 / 40 / 12 | root-lib-*.log; groups overlap, not a unique-test total |
| LAN client and alias removal regression | PASS 9 + 1 | root-lan-client.log; root-alias-removal-fix.log |
| Real profile CLI/PTY/persistence | PASS 2 | root-profiles-final.log |
| Full two-hub CLI acceptance, spec 6.2.1–8 | PASS 6, exit 0, 12.36 s | root-lan-loopback.log stage/stderr evidence; exact captured stdout in report-codex-loopback.md |
| Final desktop host/backend/HubSet | PASS 34 / 12 / 1 | root-lib-desktop_acme__host__tests-final.log; backend/hubs logs |
| `cargo +1.96.1 fmt --all --check` | PASS exit 0 | root-fmt-final.log |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS exit 0, 10.31 s | root-clippy-final.log |
| `cargo +1.96.1 build --locked --bins` | PASS four bins, exit 0, 14.53 s | root-build-desktop-final.log |
| Independent W0 /C /D /E reviews | APPROVE | review-codex-W0/C/D/E.md |
| F source review | APPROVE WITH FIXES | review-codex-F.md; release-only gaps below |
| Native Windows observation | Connected isolated window rendered and captured | gui-observation.png; gui-*.json; details in report-codex-UI.md |

Real new-tab menu interaction remains UNVERIFIED: the custom canvas exposed no actionable accessibility refs, and one strict-headless shortcut delivery was unverified with no observed open menu. It was not retried or replaced by physical input. This is separate from the passing 34 host and backend routing tests. The test GUI process 35180 and private hub 35584 were closed; own control session ended; only pre-existing hub PIDs 3336/33712 remained unchanged. The owner's live panes and unsent p1 draft were preserved.

The first ignored-copy core check and later fixture failures are preserved in per-part reports. Four missing Rust borrows were fixed in E-owned code; doctor JSON and PowerShell fixture assumptions were corrected without weakening behavior/PID assertions. Final authoritative acceptance above used the actual integrated root. Earlier candidate-copy checks do not substitute for these root results.

## Current integrated candidate

The rename-only full suite passed **1286 / 0 failed / 6 ignored**, exit 0 (`evidence/full-suite-2.log`). The first security candidate passed **1307 / 0 failed / 6 ignored**, exit 0 (`evidence/full-suite-3.log`). After the N1–N4 re-verification fixes, the latest full suite passed **1318 / 0 failed / 6 ignored**, exit 0 (`evidence/full-suite-4.log`). Latest `fmt --all --check` and locked workspace/all-target Clippy with `-D warnings` both exit 0. The six existing ignored tests are not claimed as passes.

`report-codex-full-suite-rename.md` records the exact literal changes and daemon/helper naming audit. `report-codex-security.md` records each finding, failing regression, fix, final command result, candidate hash and trust limit. The new ACL/runtime/admission/quoting/TLS/locking changes have a scoped independent review in `review-codex-security-fixes.md`; the earlier rename-only assertions have `review-codex-full-suite-rename.md`.

The current auth ordering, unknown-id limits and actionable ACL errors supersede the first security candidate: see `report-codex-security-reverify.md`, `review-codex-security-reverify.md` and the 10-entry `evidence/security-reverify-candidate-sha256.txt`. Invalid credentials are rejected before capacity/IPC; the locked commit rechecks the current credential/code, preserving correct-pairing Busy behavior and safely rejecting consumed/replaced codes. Windows enablement and ACL repair guidance require a normal non-elevated shell; owner logic remains unchanged.

## Lead handoff and limits

- The lead's integrated version is 0.7.0; release/CHANGELOG decisions remain lead-owned.
- Full package dry-run is BLOCKED on inventory-matching licensed ConPTY runtime inputs. Real four-bin staging/hash checks passed; installer build, swap and publication are NOT_RUN.
- Pairing at capacity or with unavailable local IPC now preserves the pairing code and registry, proven by real TLS regressions. Accepted trust limits are documented in `docs/crewdesk-hub.md`.
- LAN non-text agent clipboard lookup remains a separately documented Local-only UI path outside the released menu/badge change.
- Real second-account Codex login, agy multi-account isolation, Armbian/Linux runtime and hosted CI are NOT_RUN/UNVERIFIED. agy 1.5.3 `--version`/`models` with temporary data-dir override ran without inference but produced no state, so no account-isolation claim is made.

Human /Agent /Control: the documented CLI workflow and agent equivalent passed real two-hub execution/profile/revoke tests; native rendering was observed, native menu interaction remains unverified; all destructive/external boundaries and owned fixture cleanup were preserved.

Per-part implementation details and exact field/action contracts are in report-codex-W0/F/C/D/E/loopback/UI.md and their subsidiary reports. `target/r11-codex/delivery-manifest.json` records critical source/review and four binary hashes. All artifacts are local and uncommitted.

```text
Agent Role: Implementer (Codex main)
Instruction File: agents/implementer/AGENTS.md; brief-codex.md; spec-hub.md; lead-codex.md releases
Assigned Task: W0 -> F -> C -> released D/E and real menu/host integration; rename-suite and lead security follow-ups
Files Modified: authorized W0/F/C/D/E sources/tests/docs and released desktop/shared locations; exact ownership and lists in per-part reports
Tests Executed: earlier scoped/runtime checks above; latest fmt/Clippy and isolated complete suite1318/0/6
Verification Results: PASS executed checks, full suite exit0; rename, security and N1–N4 follow-up reviews APPROVE; release limits explicit
Unresolved Issues: release packaging inputs; native menu interaction; separately scoped LAN clipboard; documented trust limits; real accounts/platforms/CI not run
Handoff Notes: READY_FOR_LEAD; source work complete within authorization, no git mutations or live daemon restart
```
