@echo off
rem Legacy adapter for hooks that older CrewDesk builds installed into ~/.codex/hooks.json.
rem CrewDesk no longer writes that file. When the CrewDesk pane shim injected its own
rem trusted per-session Codex hooks, do nothing so each event is published only once.
if defined CREWDESK_CODEX_HOOKS_ACTIVE exit /b 0
rem Codex runs this hook in every session. Only CrewDesk panes publish events.
if not defined CREWDESK_PANE_ID exit /b 0
if not exist "%LOCALAPPDATA%\Programs\CrewDesk\crewdesk-hub.exe" exit /b 0
"%LOCALAPPDATA%\Programs\CrewDesk\crewdesk-hub.exe" integration subagent-hook codex
exit /b 0
