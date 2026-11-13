# Desktop version and direct session opening

Base bed58fa. Show the actual CrewDesk application version and make one click on a historical sidebar session resume the corresponding tool in a new, focused pane at that session's original project directory.

## Observed behavior

The sidebar already sends GuiAction::Resume with new_tab=false. The local daemon revalidates the opaque key, source, local working directory and native executable before creating a split pane. The current native Codex installation is 0.168.0, with the same Windows x64 npm alias contract and verified resume syntax as 0.167.1. The old version allowlist rejects it. The active OpenCode CLI is 1.19.5. Assess exact compatibility with the existing session-table profile against its actual schema and CLI. Treat live WAL availability as a separate evidence question.

## Ownership and acceptance

- Version implementer owns src/desktop_acme/chrome.rs and chrome_statusbar_tests.rs. Show a muted v<CARGO_PKG_VERSION> in the status bar, visible in both languages at the supported minimum window width. Keep status notices and hit targets usable. Regression-test the rendered label/geometry if feasible. Record checks in version-implementation.md.
- Sessions implementer owns src/desktop_sessions.rs and tests/crewdesk_native_resume.rs initially. Reproduce and fix the verified current Codex resolver failure. Keep exact native executable identity, architecture, session ID, local cwd and source validation, the separate argv vector and the one-click existing action. Retain supported previous installs and rejection of unknown versions. Use the native process fixture to prove the new pane receives the exact session ID and cwd. Report in session-implementation.md. Coordinate first for additional files or work on OpenCode profile/WAL.
- Supervisor owns the brief, integration, validation, the manifest/lockfile version if changed, commit/PR/merge and Windows release replacement. Independent reviewer owns review.md and verifies the frozen diff, with particular attention to executable resolution and active-session safety.
- Use isolated CrewDesk fixture state and sockets. No vendor inference, remote-account changes, shell fallback, or modifications to vendor session stores. Preserve the currently running Hub and live panes during local replacement. Verify the new daemon in isolation since launch compatibility is daemon-side.
- Checks are cargo +1.96.1 fmt --all --check, locked workspace all-target Clippy with warnings denied, locked bin build and isolated workspace tests. Use actual PR check state and build the merged SHA. Compare all installed binary hashes.
