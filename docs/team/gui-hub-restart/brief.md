# Restart the local Hub from the desktop

The titlebar More menu offers Restart CrewDesk Hub on the connected local Hub. Confirm or cancel in the normal desktop modal. Warn that all local pane processes and unsaved terminal input are lost, layouts follow persistence settings, and the window remains open. Reconnect the same GUI, showing progress and a truthful completion/error state. No LAN restart. Do not run this action against the user's current panes.

## Required reading and ownership

Read AGENTS.md, your role file and docs/principles.md. Only edit owned files.

- Desktop UI implementer: src/desktop_acme/canvas.rs, menu.rs, menu_tests.rs, model.rs, chrome.rs, chrome_tests.rs, dialogs.rs, dialogs_tests.rs, app.rs, host.rs, host/actions.rs, host/keyboard.rs, host/layout.rs and host/tests/chrome_menu.rs.
- Lifecycle implementer: src/desktop_model.rs, desktop_hubs.rs, lib.rs (desktop_run integration only), a new src/desktop_hubs/restart.rs, and the matching focused tests under src/desktop_hubs. If a small client/IPC edit is needed, coordinate with the supervisor first.
- Persistence implementer: src/api/mod.rs, server/conn.rs, persist/mod.rs and persist/tests.rs. Keep the existing ServerStop wire format and CLI. Ship a stop failure rather than exiting after a failed enabled snapshot save. Existing persist=false semantics stay supported.
- Supervisor: acceptance, integration docs and local artifacts.

## Rust interface

GuiAction::RestartHub { expected_epoch: String } consumes the epoch from the confirm dialog. GuiState exposes pub hub_restart: HubRestartStatus with variants Idle (default), Restarting, Completed, Failed(String) for display. Connected Local with a frame can open the dialog. An in-flight operation cannot be submitted twice. On completion require a new epoch and a connected frame. Backend worker I/O is off the GUI thread. Peer target and manual Retry behavior must never call stop more than once for one intent.

## Acceptance

Use the same local endpoint and packaged sibling executable selected by regular desktop startup. Use the normal layout-preserving stop path, wait for shutdown before startup, preserve layout/tabs and reopen shells. Service may need to resume agents from existing saved history; no automatic arbitrary commands or drafts. While starting, input from previous daemon lifetime must not be replayed. Preserve other hubs and conversation-index access. Test cancellation, non-local/stale routing, duplicate request, failure and successful native GUI restart with two tabs and split panes. Use private socket/home and test shells rather than real vendor model turns. Build without mixing source work from other tasks, preserving pre-existing working-tree edits. Do not publish Git changes or trigger the live Hub.

Role report in agent reply. Target-local test traces under target/gui-hub-restart-20261114/.
