# CD-NEXT lead verification (Claude Opus 5.5, 2026-11-05)

Outer lead's record. It supersedes the NOT_RUN entries in `report.md` and `report-fix1.md` only where stated.
Raw logs and hash manifests those reports link to are not committed. They stay in the worktree's
`docs/team/crewdesk/next/`, and guardian evidence stays under `target/guardian-evidence/`.

## Changes the lead made after Sol's fix wave

- `src/api/pane/submit.rs`: replaced whitespace-stripped comparison with `rows_spell_text`. Rows must match verbatim and
  in order, and whitespace may be skipped only between rows. This removes limitation 1 in `report-fix1.md`: `rm` + `-rf`
  no longer matches `rm -r f`.
- Corrected the 280-character fixture in `bracketed_wrapped_prompt_gets_one_enter_and_reports_submitted`. The string was
  281 characters, so the test failed before reaching its body the first time it ran.
- `scripts/crewdesk_guarded_checks.ps1`: allowed the per-user install path for the protected `crew.exe`, because the live
  daemon no longer runs from `D:\Crew\target\releases`. The hash pin and doctor identity comparison are unchanged.

Two independent read-only Claude reviews covered the candidate and these edits. Their one HIGH was a wrong test case the
lead had just written, and it was removed before the final run.

## Runtime evidence on the committed source

Guardian, protected daemon PID 3840 unchanged throughout, exe SHA-256 `79B1C40A...F754CF`:

| Run | Commands | Result |
|---|---|---|
| `next-gates-003` | guardian selftest; `fmt --all --check`; `clippy --workspace --all-targets -D warnings`; `build --workspace --bins` | PASS |
| `next-test-003` | `test --locked --workspace` with `PackageBin` | PASS: 902 passed, 0 failed, 5 ignored, 22 suites |

The packaged-CLI PTY tests ran there, including the new wrapped prompt fixture. Earlier run `next-test-002` failed on the
two test defects above; it is kept as evidence.

Native GUI against a private daemon (private `CREWDESK_*`, `crewdesk-gui-acceptance.sock`), debug build, one 1600x1000-class
window, zh-TW:
- Observed: four panes aligned with no black offset; headers with agent, state and pane ID; blocked pane framed with
  "前往窗格" and its no-approval statement; status bar with connection, workspace, 4 panes and 1 needing attention; tab state
  glyph; no CPU value.
- `crewdesk-cli pane list` reported the same agent and status values.

## Three checks

- Human: PASS for the main view, on one native screenshot.
- Agent: PASS for attention reading through the private CLI and for submit through the PTY fixture.
- Control: PASS by review and headless test. No Approve/Deny and no key injection path exists.

## Still NOT_RUN

- A native click on "前往窗格": the click tool's risk model was offline and it required human confirmation, so the click did
  not happen. Headless tests cover it.
- Real agent hand-off using `pane submit` in a real Codex or Claude pane. Only fixtures have exercised the new code.
- Dark/light matrix, en, DPI, narrow window, IME, clipboard, hover, four-pane idle CPU.
- Hosted CI (it needs explicit authorization for hosted minutes), Linux/WSL, packaging and installer.

## Accepted limits

- A draft whose text exactly equals a known Codex hint, with the cursor at input start, reads as cleared. `submitted` is a
  display heuristic, not proof of acceptance.
- A row boundary cannot distinguish a dropped space from a split word: `rm -r` + `f` matches both `rm -r f` and `rm -rf`.
- Low findings left open: a multi-line text starting with extra whitespace, or containing a line that starts with a composer
  marker, is refused (the safe direction); `executable_tree` in the guardian receipt still names the releases root when the
  installed path is protected.
- A generic shell pane keeps the existing single-Enter contract and returns `unconfirmed`.
