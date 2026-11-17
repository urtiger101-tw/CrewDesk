**Final review, Odin audit round: one blocking issue (WP-3), everything else approved.** I reviewed by reading the full diff and tracing callers with `rg`; I made no Odin calls and ran no cargo tests (I relied on your fmt/clippy/test results).

## Verdicts

| WP | Verdict |
|---|---|
| WP-1 input writer recovery (SRV-3) | APPROVE WITH NITS |
| WP-2 OSC 52 mailbox (SRV-1) | APPROVE |
| WP-3 server I/O hardening (SRV-4, SRV-5, API-2, API-10) | **REQUEST CHANGES** |
| WP-4 session retention (SESS-1, SESS-4, SESS-8) | APPROVE WITH NITS |
| WP-5 sessions crate | Not reviewed (Round b) |
| WP-6 persistence | APPROVE |
| WP-7 collab / automation / detection | APPROVE (excluding `sk_marker_needs_key_shape`, Round b) |
| WP-8 desktop GUI | APPROVE WITH NITS |
| WP-9 small fixes | APPROVE |

## Blocking issue

**WP-3 / API-2: `strip_paste_end` is quadratic and runs under the global state lock** — `F:\CrewDesk\crates\crewdesk-proto\src\desktop_protocol.rs:2130-2137`.

- **Cause:** the `while out.contains(END) { out = out.replace(END, "") }` loop removes only one marker per pass on nested input, and each pass copies the whole string.
- **Failure scenario:** a payload of `"\x1b[20"` repeated k+1 times followed by `"1~"` repeated k+1 times needs k+1 passes. I confirmed the pass count with a JS replica of the same loop: a 262,143-byte payload (just under the desktop `max_text_bytes` of 256 KiB) took 37,449 passes and about 1 s.
- **Unbounded paths:** `frame_paste` → `State::paste_data` has no size cap below the 64 MiB frame limit, and it runs with the state lock held. It is reached from:
  - TUI paste, `src/input/mod.rs:64`
  - `src/api/agent.rs:596`
  - `src/api/pane/keys.rs:170`
  - `src/api/pane/submit.rs:494`
  - paste-buffer, `src/server/exec/pane_cmds.rs:120`
- **Impact:** cost grows with the square of the size, so by extrapolation a 1 MiB crafted paste freezes the daemon for roughly 16 s and 8 MiB for many minutes. The old code was linear, so this is a new denial of service from exactly the hostile paste content API-2 defends against.
- **Fix:** replace the body with a single pass:
  ```rust
  pub fn strip_paste_end(text: &str) -> String {
      const END: &str = "\x1b[201~";
      let mut out = String::with_capacity(text.len());
      for c in text.chars() {
          out.push(c);
          if c == '~' && out.ends_with(END) {
              out.truncate(out.len() - END.len());
          }
      }
      out
  }
  ```
  `out` never contains a marker after any step, so spliced markers are handled. I hand-traced both existing expectations (`"a\x1b[20\x1b[201~1~b"` → `"ab"`, and the `server/tests.rs` case) and they are unchanged.
- **Test to add** in `desktop_protocol/tests.rs`: a nested payload of about 200k levels yields an empty string and returns promptly.

## Checklist results

- **WP-1, cancel cannot hit a later job's write:** holds. The worker clears `cancelling` under the `pending` lock before it can pop the next job, and the cancel thread checks and calls `CancelSynchronousIo` under that same lock. Job ids are monotonic, so there is no ABA.
- **WP-1, counters balanced:** holds. The timeout path subtracts the drained jobs and the worker subtracts the active one; the test asserts `idle_activity` afterwards.
- **WP-1, callers relying on the latch:** none. `server/desktop/action/input.rs:144` and `api/pane/submit.rs:373/437/499/542` only map the error to uncertain/unconfirmed.
- **WP-2, no lost wake:** holds. The hub stores before ringing, and the worker drains the mailbox at the top of every iteration. `Wake::Clipboard` is gone. The mailbox lock is never taken together with the state lock by the worker.
- **WP-4, retention:** correct. Every walk-level `partial` site also sets `incomplete` (lines 615, 694, 703); `report()` at 858 sets only `partial`. A deleted file is never visited, so it cannot enter `transient` and is pruned.
- **Changed expectations:** limited to the named ones.
  - AUT-4: the `mixed` case.
  - GUI-2: `keys_rename.rs` (three calls, 3.0 → 32.0) and `subagent_gestures.rs:107`.
  - WP-1: the latch test, split in two.
  - WP-2: the clipboard test.
- **Wire/API:** no serde or IPC changes. Additive only: `strip_paste_end` (pub) and `collab::policy` widened to `pub(crate)`. That second edit is in `src/collab/mod.rs`, outside WP-7's file list, but it is needed and harmless.
- **API-2 other builders:** API-2 is not left open.
  - `submit.rs:891` and `:1081` are test expectations, not builders.
  - `api/pane/resume.rs:55` wraps the output of `quote_resume`, which rejects any control character (`persist/resume.rs:19`), so ESC cannot reach it.
  - Every production paste path goes through `paste_data` or `paste_bytes`. Switching `resume.rs` to `frame_paste` would be an optional uniformity change.

## Non-blocking nits

1. **WP-3:** the planned `kill_session_runs_the_same_pane_cleanup_as_pane_exit` test (or its event-parity fallback) was not added. The `remove_pane` refactor is correct, and `kill_tree` is a no-op for healthy panes.
2. **WP-3 / SRV-5:** a real TUI terminal wider than 512 columns or taller than 256 rows is now clamped, so it renders in a sub-area. This follows the plan; add a changelog line.
3. **WP-1:** `crate::log!` for a write failure now runs while holding the `pending` lock (`input_writer.rs:126`). This is brief and it shields the log write from cancellation; a comment saying it is intentional would help.
4. **WP-1:** a cancelled write on Windows may have delivered part of its bytes, for example `ESC[200~` plus part of a paste with no terminator. Later input then lands inside an open bracket. This is still better than the old dead writer.
5. **WP-8 / GUI-2:** `wheel_lines` (`host/pointer.rs`) has no finite check. An infinite or NaN `delta_y` makes `wheel_carry` NaN and kills same-direction scrolling until a reversal. Add `if !delta_y.is_finite() { return 0; }`.
6. **WP-8 / GUI-2:** `wheel_carry` is shared across panes and cards (cosmetic).
7. **WP-8 / GUI-2, mouse-protocol apps:** `App::scroll` sends one wheel event per call whatever the magnitude.
   - A 32 px mouse notch is still one event, so no regression there.
   - Sub-line touchpad deltas now send one event per accumulated line; previously every tiny delta sent one. This is an improvement.
   - Remaining inconsistency: 32 px of touchpad travel sends three events against one for a mouse notch.
8. **WP-8 / GUI-7:** after the synthesized release, the first button's physical release sends a release for the second button, because the release handler does not compare the button with the held name. Events stay balanced, but the second release is early. No release is synthesized when the pointer is outside the pane.
9. **WP-6 / SESS-7:** a state file that can never be removed now logs `remove … failed` on every autosave tick.
10. **WP-4 / SESS-1 behaviour change, accepted:** a row whose file becomes permanently malformed is now pruned instead of lingering as stale.
11. **WP-7 / AUT-2:** more conservative as designed (`src/foo*` conflicts with all of `src/`, comparison is case-insensitive). Worth a changelog line.
12. **Ship note:** `F:\CrewDesk\src\desktop_acme\host\tests\pointer_buttons.rs` is untracked and is required by `mod pointer_buttons;`. It must be in the commit.
13. **`tests/plugin_pane_path.rs` failures:** I found nothing in the diff that obviously touches that path. The attach there is 120x30, `kill_session` cleanup is a no-op for live panes, and the temp-name suffix in `plugins/store.rs` is not parsed anywhere. Confirm against a clean HEAD worktree before merging.

## Carry to next round

- SRV-2 (per-client writer thread), with API-7 `sent:true` semantics.
- PLATFORM-1 (pairing fingerprint confirmation).
- API-3, API-8, API-9, and API-5 (needs an end-of-reply marker).
- Bound paste size on the TUI and API paths; today only the 64 MiB frame cap applies.
- WP-1 follow-up: resync after a cancelled partial bracketed paste; investigate cancellation on non-Windows.
- GUI-7 follow-up: per-button press tracking.
- GUI-2 follow-up: scale wheel events for mouse-protocol panes.
- The missing SRV-4 test.
- Owner decisions still open: SRV-6 nonce cap, PLATFORM-5, GUI-5.
- Unchecked from the plan: the `events.rs` condvar and the `orchestrator.rs:499` sender.