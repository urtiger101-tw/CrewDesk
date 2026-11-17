**REQUEST CHANGES** (one blocker). Review was by reading the diff and call sites only; I did not build or run tests.

Both of my earlier blockers are resolved: `Hub.followed` replaces the MRU computation, and `headless_attention` now uses `focus_pane_following`.

## Blocker: `followed` goes stale-but-live when a viewer moves itself

**Where:** `F:\CrewDesk\src\server\panes.rs:28` (`followed_workspace_id`) and `:37` (`shared_workspace_id`).

**Cause:** `followed` is only written by `shared_workspace_changed`, `set_followed` (from `select_workspace` and `follow_workspace`) and `native_viewer_attached`. Six paths set `client.workspace` directly and leave it alone:
- `src/server/desktop.rs:469` — desktop autofocus jump
- `src/server/desktop/action/view.rs:27` and `:61` — `select_pane`, `select_tab`
- `src/server/desktop/action/control/focus.rs:46` and `:105` — LastPane, NextAttention (SwitchClient just below does the same)

**Scenario (single viewer, no TUI):**
1. Viewer attaches on A, so `followed = A`.
2. Autofocus (or a click on a tab in B, or last-pane, or switch-client) moves the viewer to B. `followed` is still A, and A is still live.
3. `crew pane focus <pane in C>` runs `shared_workspace_changed(A, C)`. Nobody is on A, so the viewer stays on B.

That is the brief's headline case failing after any self-move. `set_followed(C)` then leaves it broken for every later focus.

**Same root cause on reattach:** the viewer detaches, `followed = A` stays live, and it reattaches with `hello.workspace_id = B`. `native_viewer_attached` sees a live followed workspace and does nothing.

**Exact fix (centralised, no call-site edits):**
- In `followed_workspace_id`, treat the tracked id as valid only if it is live and still has a follower:
  ```rust
  self.desktop.followed().filter(|&id| {
      self.sessions.iter().any(|s| s.id == id) && self.desktop.has_follower(id)
  })
  ```
- Add `Hub::has_follower(ws)` as `self.clients.values().any(|c| c.workspace == ws && c.composition.is_none())`.
- In `shared_workspace_id`, before the `target_session(None)` fallback, prefer the most recent workspace (by `(last_used, id)`) that a composition-less native client is showing. Keep global MRU only for when there are no such clients. Switch-client does not bump `last_used`, so global MRU alone would still miss it.
- `native_viewer_attached` and `focus_workspace` already go through `followed_workspace_id`, so they pick this up, including the reattach case.

**Tests to add:**
- Single follower, set `clients[1].workspace = 3` directly (as autofocus or `select_tab` do), then `PaneFocus { pane: 7 }` moves it to workspace 2.
- Detach, then attach on a different workspace, and following still works.

## Checked and fine
- **`shared_workspace_changed` rule:** updating `followed` only when it is `None` or equals `previous` is correct. A TUI client switching between unrelated workspaces does not hijack it.
- **`focus_workspace`:** `previous_id` is captured before `switch_session`, so there is no double-move; the second call is a no-op for clients that already moved. TUI behaviour is unchanged.
- **Closed followed workspace:** it falls back to MRU, which matches what `retarget_after_close` and `kill.rs:66` pick.
- **Composition viewers:** they never move; the filter is intact in the single place that moves clients.
- **Split:** `previous` is read before `split_pane` and gated on `focus`. `new -d` and `--no-focus` never reach `follow_workspace`.
- **Desktop `select_workspace`:** TUI re-pointing still uses MRU `previous`, unchanged. Native followers now key off `followed` instead of MRU; this is the intended change and is equivalent whenever the two agree.

## Nits
- **`src/server/desktop/action/workspace.rs:44-47`:** `select_workspace` now runs `shared_workspace_changed` and then `set_followed` unconditionally. Calling `state.follow_workspace(followed, si)` after setting the client's workspace does the same thing with less duplication.
- **Two-viewer semantics:** with v1 on followed A and v2 self-moved to B, an API focus moves v1 only. That is defensible, but add a one-line comment in `follow_workspace` saying a self-moved viewer becomes independent while another follower remains.
- **Negative test:** `plain_focus_pane_and_focus_inside…` does not exercise `split --no-focus` (it needs a real spawn). A small test that `follow_workspace` is unreachable when `focus == false` would pin it, or accept the documented gap.
- **`workspace_json` (`src/workspace.rs`):** `"focused"` is still MRU-based, so after `new -d` it can disagree with what the desktop shows. Pre-existing and out of scope.