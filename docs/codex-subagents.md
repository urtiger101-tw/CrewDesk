# Codex subagent floats

Install the local Codex lifecycle hooks once from the CrewDesk source directory:

```powershell
python -X utf8 -B scripts/install_codex_subagent_hook.py
```

The installer preserves other entries in `~/.codex/hooks.json`. Start a new
Codex session in a CrewDesk pane and review the hook trust prompt. Existing
Codex sessions must be restarted to load new hooks. Outside CrewDesk panes the
hook exits without publishing events. The installed CrewDesk Hub must be at
`%LOCALAPPDATA%\Programs\CrewDesk\crewdesk-hub.exe`.

When a child stops, its float remains visible with an unconfirmed status so its
last activity can be reviewed. Close that card with ×; later child activity shows
it again. If no float appears, check that Codex trusts the three installed hooks
in `/hooks` and that the session was started after installation.
