# Behavior contract

Authorized fixes: sidebar session activation launches its corresponding native agent in a pane; fresh desktop startup uses the GUI launch directory rather than defaulting to home. No wholesale replacement or restart of existing live sessions.

Protected behavior: native executable identity/architecture and supported-version validation; opaque session key mapping to its original agent/profile; approved local existing cwd; independent argv/cwd (no shell interpolation); Claude/Codex/OpenCode resume arguments; epoch and capabilities; nonce deduplication and uncertain-delivery handling. Existing CrewDesk live-tab entries continue to switch tabs.
Preserve API/JSON/error types, protocol framing/version negotiation, persisted schemas, LAN authentication, logs, dependencies, terminal key/input/render/scroll behavior and shared daemon lifecycle. No GUI redesign.

Evidence: desktop_backend.rs:309-325 drops initial cwd; server/spawn.rs:100-119 falls back to home and applies cwd. sidebar.rs:818-823 and host/actions.rs:104 route history to Resume(new_tab=false); server/desktop/resume.rs:13-81 validates/deduplicates and :107-152 executes the verified plan. desktop_sessions.rs:783-820 maps opaque key to entry; crewdesk-sessions/src/lib.rs:626-703 validates source/cwd and builds agent argv.
Existing tests: desktop_acme/host/tests.rs:40-70 checks click-to-action only; desktop_backend/tests.rs:600 checks duplicate resume queuing; tests/crewdesk_native_resume.rs:259-352 exercises native probe argv/cwd/nonce. These are not proof of actual interactive vendor agent operation.

Pure refactoring must preserve corrected behavior and use a green targeted baseline; tests frozen during the implementation slice. Human/Agent/Control acceptance follows docs/principles.md.
