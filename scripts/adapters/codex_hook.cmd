@echo off
rem Codex runs this hook in every session. Only CrewDesk panes publish events.
if not defined CREWDESK_PANE_ID exit /b 0
if not exist "%LOCALAPPDATA%\Programs\CrewDesk\crewdesk-hub.exe" exit /b 0
"%LOCALAPPDATA%\Programs\CrewDesk\crewdesk-hub.exe" integration subagent-hook codex
exit /b 0
