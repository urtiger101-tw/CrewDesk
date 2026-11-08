# Wave 2 — sidebar tree, close pane, move pane (AcmeUI shell)

Lead: Claude (Opus). Read `BRIEF.md` in this folder first; its hard rules still apply.

## Contract (already committed by the lead — read, do not change)

- `src/desktop_acme/model.rs`: `NodeKey`, `PaneNode`, `TabNode`, `WorkspaceNode`,
  `RecentGroup`; `ChromeModel::tree` and `ChromeModel::recent_groups`;
  `Dialog::ClosePane`.
- `src/desktop_acme/canvas.rs`: `UiAction::ToggleNode(NodeKey)`, `UiAction::ClosePane(u64)`
  (opens the confirmation), `UiAction::ConfirmClosePane(u64)`.
- `src/desktop_acme/view.rs`: `PaneView::drag: PaneDrag { None, Source, Target }`.
- `src/desktop_acme/tree.rs` builds the tree and groups; `drag.rs` is the drag state
  machine; `host.rs` wires everything. Hit rules the host relies on:
  - a press on `UiAction::FocusPane(id)` starts a header drag;
  - the pane under the pointer is found from `FocusPane(id)` / `PaneBody(id)` hits;
  - `UiAction::ClosePane(id)` must be registered **after** (on top of) the pane's
    `FocusPane` hit so the topmost hit wins.

## Task A — `sidebar.rs` (owner: Haiku A)

Files: `src/desktop_acme/sidebar.rs`, `src/desktop_acme/sidebar_tests.rs` only.

Replace the flat WORKSPACES and AGENTS sections with one tree drawn from `model.tree`, and
the flat recent list with `model.recent_groups`. Keep the LAYOUT section and the recent
refresh button.

1. Section header "SESSIONS" / "工作階段". Rows are indented by depth (14 px per level).
   - Workspace row: chevron (`▾` expanded, `▸` collapsed, drawn with `ButtonKind::Icon`
     text through `canvas.label` with the symbol face is fine), name, tab count on the
     right in muted text. Active workspace uses `c.secondary` fill + ring edge (as today).
     Whole row hit: `UiAction::ToggleNode(NodeKey::Workspace(id))`.
   - Tab row (depth 1): chevron only when `panes` is non-empty; the chevron's own hit is
     `ToggleNode(NodeKey::Tab(id))`; the rest of the row is `UiAction::SwitchTab(id)`.
     A small state dot (`state_color`) when `state` is `Some`. Active tab highlighted.
   - Pane row (depth 2, only when the tab is expanded): title, state chip on the right as
     the old agent row did, and a small `×` button left of the chip whose hit is
     `UiAction::ClosePane(pane_id)` (registered after the row hit). Row hit:
     `UiAction::FocusAgent { tab_id, pane_id }`. Focused pane gets a ring edge.
   - Children of a collapsed node are not drawn and register no hits.
   - Empty tree: muted "No sessions yet" / "尚無工作階段".
2. RECENT SESSIONS: keep header + `↻`. Inside the scrolled clip draw, per group, a group
   header row (chevron, project label, item count) with hit
   `ToggleNode(NodeKey::RecentGroup(key))`, then — if expanded — its items indented one
   level using the existing recent row look (title + `detail`) and `Resume(id)` hits;
   pending items stay dimmed and unclickable. Row pitch must stay `RECENT_H + ROW_GAP`
   for items; group headers may be shorter but the host's scroll limit counts every row
   at `RECENT_ROW = 46`, so keep header height ≤ `RECENT_H`.
3. Never hardcode colours: only `canvas.theme.colors.*`. All labels via `canvas.t`.
4. Rows outside the clip register no hits (use `visible`).
5. Remove the now-unused flat helpers. Do not delete `ChromeModel` fields (the lead does).

Tests in `sidebar_tests.rs` (rewrite the two old ones): tree hits for workspace toggle,
tab switch vs tab chevron toggle, pane focus and pane close; collapsed workspace hides
its tabs; recent group toggle and hidden items when collapsed; pending item not
clickable; scrolled-out rows register nothing; `scene.validate()` ok.

## Task B — `terminal.rs` (owner: Haiku B)

File: `src/desktop_acme/terminal.rs` only (its tests live in the same file).

1. Pane header: draw a small `×` close button at the right end of the header band
   (inside the frame, header height as today), hit `UiAction::ClosePane(pane_id)`
   registered after `FocusPane` and before/independent of `PaneBody` (it must not
   overlap the grid body). Hover feedback via `canvas.hovered`; title text must be
   elided so it never runs under the button.
2. Drag visuals from `view.drag`:
   - `PaneDrag::Source`: dim the pane (draw a translucent `c.background` overlay over
     the frame, alpha ~0.45) and a dashed-look or `c.ring` edge.
   - `PaneDrag::Target`: a 2 px `c.accent` outline and a translucent `c.accent` fill
     (alpha ~0.12) over the frame, plus a centred label "Move here" / "移到這裡".
   - `PaneDrag::None`: unchanged drawing.
3. Keep `body_rect`, `cell_at`, `caret_rect` behaviour identical (existing tests must
   pass unchanged except the hit-count test, which you update for the new close hit).

Tests: close hit exists, sits inside the header, is above `FocusPane` (later in hits),
does not intersect the body rect; Source/Target draw extra quads vs None; scene
validates.

## Rules for both

- Only edit your own files. No git add/commit/stash/checkout. No `cargo clean`.
- Build with your own target dir: A uses `CARGO_TARGET_DIR=D:/crewdesk-wt-target`,
  B uses `CARGO_TARGET_DIR=D:/crewdesk-wt-target-b`.
- Run only: `cargo test --features desktop --lib desktop_acme::<your module>` and
  `cargo clippy --features desktop --lib --tests -- -D warnings` (warnings in the other
  owner's file may appear while they work; ignore those, fix yours).
  If the crate fails to compile because of the other owner's half-edited file, wait a
  minute and retry; never edit their file.
- `cargo fmt -- <your files>` before reporting.
- Report as your final message: files changed, what was done, test/clippy output
  summary, anything not done.
