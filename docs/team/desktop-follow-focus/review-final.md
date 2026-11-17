**APPROVE** — no blocking issues. This is from reading `git diff -- src` only; I did not build or run tests.

My round-b blocker is resolved:

- **Stale `followed`** (`src/server/panes.rs:30-34`, `Hub::has_follower` at `src/server/desktop.rs:319`): the tracked id now counts only if the workspace is live and a composition-less viewer still shows it. That covers all the self-move paths and detach centrally.
- **Fallback** (`shown_workspace_id` / `shared_workspace_id`): a single viewer that moved itself to B now yields `previous = B`, so `pane focus <pane in C>` moves it. With no followers at all it falls to global MRU and moves nobody.
- **Reattach**: `native_viewer_attached` runs after the client is inserted, so a stale `followed = A` with no follower is replaced by the attach workspace.
- **`focus_workspace`** (`src/workspace.rs:468-488`): `previous_id` is captured before `switch_session`, so the later `follow_workspace` is a no-op for viewers that already moved. No double-move.
- **`select_workspace`** (`src/server/desktop/action/workspace.rs:28,44`): `followed` is read before the clicking client's workspace is overwritten, so the other followers move with it.
- **Composition viewers**: still filtered in the one place that moves clients, and excluded from `has_follower`, so they neither move nor anchor `followed`.
- **Tests**: the two I asked for are present (`a_viewer_that_moved_itself_still_follows_the_next_explicit_focus`, `a_viewer_reattaching_on_another_workspace_keeps_following`).

One non-blocking behaviour to be aware of: with a TUI client on X and native followers on A, `workspace focus C` now moves the A followers as well. That matches the brief's explicit-focus rule.