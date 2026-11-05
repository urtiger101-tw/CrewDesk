# CrewDesk UX plan — humans first, agents friendly (2026-11-04)

Owner request: the left sidebar is far too wide (long recent-conversation titles
stretch it); show partial names only. Then improve CrewDesk for humans first and
make it friendly for agents, adding the features the lead judges necessary.
Implementation: Haiku 5.5 workers; independent Sonnet review; lead integrates.

## Observed on the running build (e364920, 1600x1000 window, zh-TW)

1. Sidebar grows to ~600 px. `recent_list` renders each row as an unwrapped
   `ui.button(title + details)`; egui grows the SidePanel to fit, ignoring the
   280..480 `width_range`.
2. Recent titles leak agent markup: `<command-name>/clear</command-name>
   <command-message>clear</com…`. Claude meta/command records are used as titles.
3. Generic title is the bilingual literal `Conversation / 對話` in both languages.
4. Activity is a raw ISO timestamp (`2026-11-04T00:02:23.781Z`).
5. The single pane (p1, 111x30) draws its text at x≈1328 while the central area
   starts at x≈600: a ~730 px black gap. Suspected: the content origin comes from
   the oversized sidebar measurement or a stale rect. Must be root-caused.
6. "Some sources are unavailable" is a full-width line on every frame; the
   per-source detail is hidden in a collapsed header.
7. Toolbar has two identical "open external" icons with no visible distinction.

## Human-first changes

- H1 Sidebar width: rows never widen the panel. Titles and details are single-line,
  truncated with an ellipsis to the available width; the full text is the hover
  tooltip (suppressed in privacy mode). Whole row is the resume target; "New tab"
  becomes a compact icon button with tooltip. Panel stays inside its width range.
- H2 Clean titles at the source: skip Claude/Codex meta records
  (`<command-name>`, `<command-message>`, `<command-args>`, `<local-command-stdout>`,
  `<system-reminder>`, caveat blocks) and use the first real user prompt; strip any
  remaining XML-like tags. Generic title becomes localized at display time
  (`Conversation` / `對話`), never the bilingual literal.
- H3 Relative activity time: "3 分鐘前 / 3 min ago", "昨天 / yesterday", date for
  older; full local timestamp as tooltip.
- H4 Pane origin bug (item 5): root-cause and fix; regression test on the computed
  pane rect vs central panel rect.
- H5 Source health as a compact badge on the "Recent conversations" header
  (e.g. `⚠ 1`), tooltip lists unavailable sources and reasons; no full-width line.
- H6 Toolbar: every icon button has a tooltip and accessible label; the two
  external-open buttons get distinct glyphs/labels.

## Agent-friendly changes

- A1 Copy target: pane context menu / pane header gets "Copy pane ID" and
  "Copy CLI read command" (`crewdesk-cli pane read p1 --lines 80`), so a human can
  hand a pane to an agent precisely. Pane IDs (`p1`) shown next to `#1`.
- A2 Attention count: toolbar badge with the number of panes needing attention
  (blocked/done agents); click = existing NextAttention. Tooltip names the panes.
- A3 Agent state in tab titles: tab chip shows the agent state glyph (working /
  blocked / done) for the tab's agent panes, same semantics as the sidebar.
- A4 Skill doc: `skills/crewdesk/SKILL.md` gains a short "Hand-off from the GUI"
  section describing A1 (lead-owned docs).

## Waves and ownership

- Wave 0 (running): prefix nits — server worker (`src/server/desktop.rs`,
  `src/server.rs`, `src/workspace.rs`) and GUI worker (`src/desktop_ui.rs`,
  `src/desktop_backend.rs`).
- Wave 1a (now, independent files): H2+H3 data layer —
  `crates/crewdesk-sessions/src/title.rs`, `src/desktop_sessions.rs` (+ tests).
  Provides `RecentRow` fields: cleaned `title` (empty/generic flag) and
  `activity_at: Option<SystemTime/epoch ms>` for relative rendering.
- Wave 1b (after wave 0 merges): mechanical split of `src/desktop_ui.rs`
  (5000+ lines) into `src/desktop_ui/{sidebar.rs, toolbar.rs}` + rest; acceptance:
  pure moves, all tests unchanged and passing.
- Wave 2 (parallel, one file one owner): sidebar.rs (H1, H5, H3 rendering),
  toolbar.rs (H6, A2, A3), pane/central code (H4, A1).
- Wave 3: independent Sonnet review, fix wave, docs (A4, CHANGELOG), full guarded
  checks, owner visual check on the running GUI.

## Out of scope / not authorized

Push, release, installers, original Crew daemon, real agent prompts.
