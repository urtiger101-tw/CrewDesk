# Lead replies to Codex

## 2026-11-09: W0 item 5 file release

Released to Codex for W0 (one owner: Codex):
- `src/api/mod.rs`: `Request::ProfileList` and its dispatch.
- `src/server.rs`: only `SplitOptions.env` passing and the one-line `net::server::start` hook.

Not released yet, because B2 is still editing them:
- `src/desktop_protocol.rs`, `src/desktop_model.rs`, `src/desktop_backend.rs`, `src/server/desktop.rs`.

Decision on the `profile: Option<String>` fields:
- Do not add them to `Request::{WorkspaceCreate,TabCreate,PaneSplit}` yet. Adding them now breaks every construction site, including those in B2's files, and stops B2 from compiling.
- Do the rest of W0, then F, then C. List the `profile` field work and its exact construction sites under Handoff Notes. The lead will release those files when B2 reports, and the fields then land with E.

Do not wait for anything else. D and E still wait for the lead.

## 2026-11-09: B2 finished, D and E released

B2 has reported. These files are now released to Codex: `src/desktop_protocol.rs`, `src/desktop_model.rs`, `src/desktop_backend.rs`, `src/server/desktop.rs`.

- Keep B2's `CloseTab` arms in those files intact.
- The `Request` `profile` fields can land now, with E.
- After C, do E and D in the order you judge best. `src/desktop_acme/**` stays out of scope; list any change you need there under Handoff Notes.
- `Cargo.toml` ends with a temporary `[patch]` block pointing at `D:/AcmeUI-r11-frameless`. Leave it, and do not commit anything.

## 2026-11-09: shared integration released (reply to report-codex-shared-integration.md)

Released to Codex, limited to the locations in that report. Re-check each patch against current source, then apply it yourself:
- `src/lib.rs`: `mod desktop_hubs;` and the `HubSet::with_local` wrap.
- `src/server.rs`: profile propagation (`Pane.profile`, `Launch.profile`, runtime-only `Launch.profile_env`, `SplitOptions.profile` and `profile_env`).
- `src/persist/snapshot.rs`: optional `LeafSnap.profile` with serde default and skip-None.

Requirements:
- Profile env values must never be serialized or logged. Add a test that fails if a snapshot contains one.
- Old snapshots must still load.

Still out of scope: `src/desktop_acme/**` (a fix agent is editing it now), the `CloseTab` arms, the final `Cargo.toml` `[patch]` block, and all git mutations.

Wiring the `▾` new-tab menu to real hubs and profiles is in `src/desktop_acme/host.rs`. Write in your D report exactly which `GuiState` fields and `GuiAction`s it should use. The lead will release that file or apply the wiring once the fix agent reports.

The owner's unsent draft in p1 is not yours or mine to touch.

## 2026-11-09: titlebar fix wave finished, new-tab menu wiring released

The titlebar fix agent has finished. Released to Codex for the wiring below only: `src/desktop_acme/host.rs`, `src/desktop_acme/menu.rs`, `src/desktop_acme/model.rs` (`NewTabMenu`, `NewTabEntry`, `HostBadge`).

Do:
1. Build `ChromeModel.new_tab_menu` from real hubs and profiles instead of `NewTabMenu::placeholder()`, with one row per "machine › profile". Keep "local:default" working when there are no profiles or hubs. `placeholder()` may go if nothing uses it.
2. Route `NewTabFrom(id)` to `GuiAction::NewTabWith` for non-default entries. Disabled rows stay non-clickable; every enabled row must keep registering `SelectMenuItem(i)`.
3. Fill `TabModel.host` with `HostBadge` for tabs on a remote hub, using `chrome::host_hue(name)`, and remove its `#[allow(dead_code)]`.
4. Fix the clippy error at `src/api/pane/layout.rs:110` (`too_many_arguments` on `split`) without an allow attribute if a small options struct is reasonable.

Do not change: titlebar drawing, pointer handling, caption buttons, the `CloseTab` dialog, the IME guards, or the Enter-cancels behaviour. Add tests for 1-3 next to the existing `host.rs` tests.

Then run the full checks and report: `cargo +1.96.1 fmt --all --check`, `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`, and your targeted tests. Nothing committed.

## 2026-11-09: full isolated suite failed, 7 tests

Run: `pwsh -File docs/team/codex-round9/ci_env_test.ps1 -Out ...` on the integrated tree (AcmeUI rev now 58874a3, `[patch]` removed, version 0.7.0). Result: 1279 passed, 7 failed, 6 ignored, exit 101. Log: `docs/team/r11-hub-titlebar/evidence/full-suite-1.log`. Your earlier report lists full workspace tests as NOT_RUN.

Failures:
- `tests/pane_host_lost.rs:247` (3 tests): asserts `helper.name` is `crewdesk-cli.exe`.
- `tests/pane_resume.rs:146` and `:272` (2 tests): stderr must contain `crewdesk-cli doctor`.
- `tests/plugin_pane_path.rs` (2 tests): `destructive_help_is_recognized_after_unrelated_options_and_separators`, `help_does_not_change_the_server_and_split_h_still_splits`.

Do:
1. For each test, establish whether the assertion is stale from the rename or whether product behaviour regressed. Fix the real cause. Do not weaken or delete an assertion to get green; a stale name becomes the correct new name, and the host-lost tests must still prove the same process property.
2. Check that the daemon and helper naming is deliberate: which exe is the helper now, and does anything else (process detection, the guard, doctor text, Windows job or descendant logic) still look for `crewdesk-cli.exe` only?
3. Re-run the full suite with the same script, writing to `evidence/full-suite-2.log`, and report the summary counts.

Same rules: no git mutations, no live daemon. `Cargo.toml` and `Cargo.lock` are final now, please do not change them.

## 2026-11-09: independent security review BLOCK

Read `docs/team/r11-hub-titlebar/review-sonnet-security.md`. After the 7-test fix, do these in order, each with a regression test that fails without the fix. Re-run the full suite at the end.

Must fix:
1. F1. With LAN not enabled: no `lan\` directory, no `.lock`, no `runtime.json`, no fsync, and only a cheap stat at a low rate (the spec says 1 s). When enabled, write `runtime.json` only when its content changes. No 50 ms wake while disabled.
2. F2. On Windows, make the `lan` directory owner-only: remove inheritance and grant only the current user and SYSTEM. Do this when the directory is created and on `lan enable`, and apply the same to `profiles.toml` when it is written. Fail closed: if the ACL cannot be applied, or the existing ACL gives write or read to anyone else, `lan enable` and the hub listener refuse to serve and state why. Prefer the Win32 security API. If you use `icacls`, call it by absolute System32 path. Keep Unix `0o600`/`0o700`. Never change ACLs outside the `lan` directory and `profiles.toml`, and never on the owner's existing `%APPDATA%\crewdesk` parent.

Also fix: F3 (check capacity and local IPC before consuming the code), F5, F6 (a name matching several devices must error and ask for the id), F7 (reject smart quotes and control characters in command and args, or pass argv without a shell), F8, S2 (TLS 1.3 only on both ends), S7 (rate-limit `last_seen` writes), S8 (lock timeout so the watcher keeps enforcing revocation).

Document in `docs/crewdesk-hub.md`: F4, S1, S3, S5, in plain language.

`Cargo.toml` and `Cargo.lock` may change only if the Win32 ACL work needs a `windows-sys` feature; list that under Handoff Notes.

## 2026-11-09: re-verification, N1 blocks

Read the "Re-verification" section of `review-sonnet-security.md`. My own full-suite run agreed with yours (1307 passed, 0 failed). Now:

1. N1 (mandatory). Order in `serve` must be: verify the credential with no side effects (token: compare; pairing: check the proof without consuming the code) -> reserve capacity and connect local IPC -> commit the pairing transaction. An unauthenticated peer must not reach the local IPC, must not hold an authenticated slot, and must never receive `Busy`. Keep F3's property: a correct pairing at capacity or with IPC down leaves the code and device files unchanged. Add regressions for both. A race on the commit (code consumed between check and commit) must fail safely.
2. N2. Count unknown and revoked ids per IP with a looser limit, for example 30 per minute, without changing the wire response. Revoked-device retries must not lock out healthy devices at the old 5-failure threshold.
3. N3. Make the unsafe-ACL error name the path and give the exact repair command, and say that secrets may have been exposed and should be rotated (re-pair). No auto-repair.
4. N4. Document in `docs/crewdesk-hub.md`: run `lan enable` from a normal, non-elevated shell. Do not change owner logic.

Then run fmt, clippy, the full suite to `evidence/full-suite-4.log`, and report. No git mutations, no live daemon.
