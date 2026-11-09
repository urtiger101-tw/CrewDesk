# Fixes for review round 1 (docs/team/pane-select-copy/review-codex-1.md)

1. HIGH clipboard owner — fixed. `set_text` creates a message-only (`HWND_MESSAGE`) STATIC window as the owner for each write and destroys it on every path. Ignored test `clipboard::tests::text_round_trips_through_the_windows_clipboard` verified the round trip locally (run with `--ignored`).
2. HIGH background panes — fixed:
   - `app_clipboard(pane, text)` accepts a write only from `pane_has_user_focus(pane)`: the active pane of the active window in the most recently used session.
   - `osc52 = false` now disables app writes completely: no forward and no system clipboard write.
   - Tests: `only_the_active_pane_of_the_latest_session_has_user_focus`, `background_panes_and_osc52_off_never_reach_the_clipboard`.
3. HIGH thread flood/order — fixed. `clipboard::set_text_latest` uses one lazily started worker thread. Pending work is a single latest-value slot (Mutex + Condvar), so writes are serialized and coalesced, and a spawn failure is returned and logged.
4. HIGH client write under lock — partly mitigated, rest documented:
   - Mitigation: the encoded cap is lowered from 4 MiB to 1 MiB, and only the focused pane can write at all.
   - Not changed: the existing render loop (`src/server.rs`, client output in the dirty loop) already writes every client synchronously while holding the same lock. A bounded per-client writer would be an architecture change outside this task.
5. MEDIUM stale drag — fixed. The press decides the gesture owner. A release goes to the app whenever the app owns the drag, even with Shift held or after the mode changed; a local press or right press clears a stale app drag. Tests: `the_press_owns_the_gesture_through_shift_and_mode_changes`, `a_lost_app_release_does_not_hijack_the_next_local_drag`.
6. LOW hover dedupe — fixed. Press, drag motion and release update `mouse_hover` to the cell the app last saw. Test: `hover_after_a_drag_reports_a_return_to_the_old_cell`.

Verification after the fixes:
- rustfmt 1.96.1: clean.
- clippy `-D warnings`: clean.
- Isolated CI-equivalent full `cargo test`: 972 passed, 0 failed, 5 ignored, and all 25 result groups ok.
