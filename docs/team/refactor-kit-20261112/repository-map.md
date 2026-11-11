# CrewDesk repository map

Base 8ae8a243df93df70f47b0fd38ea9d65c505a3a11. Read-only discovery by crewdesk_map (GPT-6.1 Sol xhigh); consolidated by supervisor. Source evidence, not runtime acceptance.

| Area | Entry and responsibilities |
|---|---|
| Workspace | Cargo.toml:2-21: Rust 2024 root crew plus crewdesk-proto and crewdesk-sessions; default desktop feature |
| Desktop binary | src/desktop_main.rs:3-39: no args opens GUI, args delegate shared CLI; Windows single instance keyed by user/socket |
| CLI/hub | src/lib.rs:232-302; src/main.rs; src/cli_alias.rs: typed CLI/API -> IPC/server |
| GUI | src/lib.rs:83-97 -> desktop_acme Host/App -> DesktopBackend/HubSet -> framed grid protocol |
| Daemon | src/server.rs:230-283,435; server/spawn.rs:129-185: workspace/tab/pane, PTY and VT state |
| Session index | desktop_index_worker.rs:22-78 -> desktop_sessions.rs:466 -> crewdesk-sessions parser/discovery |
| Wire | crates/crewdesk-proto/src/lib.rs:1-6: shared DTO and bounded frames |
| Dependencies | Cargo.toml:16,47-71: pinned AcmeUI Git revision, portable-pty, patched vt100, rustls; session crate optional SQLite |

## Fix path: session activation
sidebar.rs:818-823 -> host/actions.rs:104 -> desktop_backend/send.rs:374-385 -> server/desktop/action.rs:22-30 -> resume.rs:107-152 -> desktop_sessions.rs:797-819 -> native executable argv and split pane.
The wiring already exists. Local Codex npm metadata is 0.167.1; desktop_sessions.rs:1507 permits 0.166.0/0.167.0 and resolve_npm:1539 rejects the installed patch. This explains a reproducible resolver condition; live vendor session acceptance is separate.
Claude argv is --resume ID, Codex resume ID -C cwd, OpenCode --session ID (crewdesk-sessions/src/lib.rs:696-700). Existing CrewDesk live-tab rows switch to that tab. Missing/unapproved cwd disables history-row activation (desktop_sessions.rs:1216-1221; desktop_acme/tree.rs:105; sidebar.rs:818).

## Fix path: startup cwd
Desktop Backend startup lists sessions, then sends WorkspaceCreate cwd=None only for an empty workspace set (desktop_backend.rs:309-325). workspace.rs:500 and server/create.rs:74-83,145-154 propagate it; server/spawn.rs:100-119 substitutes home then cmd.cwd. The GUI process cwd is therefore lost. Existing workspaces must stay intact; LAN startup must not receive an arbitrary local-client path.

## Refactor path
Approved: three identical config-to-autofocus Policy conversions, server/autofocus.rs:230,331 and server/desktop.rs:343. One internal shared conversion at existing call points; no behavioral changes.

## Limits and handoff
Odin project_analysis(crewdesk) returned unknown configured project; no semantic/LSP result claimed. Root baseline fmt passed; mapper executed no builds/tests. Live processes and installed package selection require independent runtime verification.
Agent Role: Repository mapper
Instruction File: agents/reviewer/AGENTS.md
Assigned Task: architecture and two bug paths
Files Modified: none by mapper; supervisor wrote this consolidation
Tests Executed: NOT_RUN by mapper
Verification Results: source/path evidence and base SHA checked
Unresolved Issues: live behavior not proven by discovery
Handoff Notes: exact source/test ownership in implementation briefs
