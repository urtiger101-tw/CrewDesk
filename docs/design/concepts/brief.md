# Concept image brief — CrewDesk main window

Owner: Codex (p2). Output folder: `docs/design/concepts/` (only write files here).

Generate 2 concept images (PNG, 16:9, ~1920x1080) of the CrewDesk native Windows desktop app main window:
- `crewdesk-concept-dark.png` — dark "studio" theme
- `crewdesk-concept-light.png` — light theme

Follow `docs/principles.md`: human first; status and outcome of agent actions must be obvious at a glance; human can intervene.

Layout (from README.md / docs/team/crewdesk/w3):
- Top chrome row (thin, ~36 DIP): tabs with active tab accent underline; toolbar buttons labelled with keys in brackets e.g. `[F2] Split`, `[F6] Sidebar`; language toggle `繁中 | EN`; theme toggle.
- Left sidebar (expanded mode), split vertically with a draggable divider:
  - Top "Agents": rows like `◐ claude  #p1  working`, `○ codex  #p2  idle`, `⚠ agy  #p3  blocked — needs approval`, `✓ sigma  #p4  done`; AutoFocus toggle.
  - Bottom "Recent Conversations": search box, list of past sessions (title, project, agent), "Resume in pane" / "New tab" actions.
- Main area: 2x2 terminal pane grid, monospace text, each pane with a thin header (agent name, state glyph, pane id). One pane shows a clear "Blocked: approve `git push`? [Approve] [Deny]" human-authorization prompt — illustrating Control principle.
- Bottom status bar: connection state, workspace name, 4 panes, idle CPU.
- Traditional Chinese (zh-TW) UI labels mixed with English technical terms; Restrained, precise, professional tool aesthetic; no gradient blobs, no marketing hero.

Text in images may be imperfect; that is acceptable for a concept. Also write `docs/design/concepts/README.md` (5-10 lines) listing the files, the prompt used, and that these are concepts, not screenshots of the implemented app.

Rules: do not modify any other file; no git add/commit/push. Report the output paths when done.
