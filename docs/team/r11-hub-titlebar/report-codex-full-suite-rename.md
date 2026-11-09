# Full isolated suite after the hub rename

Plan: compare all seven failures with the actual executable/help paths, correct stale name literals without relaxing behavior checks, audit executable-name consumers, and rerun the lead's isolated harness.

The failures were stale assertions, not product regressions. This follow-up changes eight literals in three files: two helper/daemon names in `tests/pane_host_lost.rs`, three doctor/client-executable strings in `tests/pane_resume.rs`, and three help prefixes in `tests/plugin_pane_path.rs`. The `CARGO_BIN_EXE_crewdesk-hub` fixture changes predate this follow-up.

The host-lost tests still require the helper to be the shell's parent, the daemon to be the helper's parent and the fixture's owned PID, exactly one console host, the retained child, creation ordering, descendant ownership and survivor cleanup. The plugin tests still compare before/after server state, require help to leave panes/plugins unchanged, and require `split-window -h` to split.

Naming audit: `brand::cli_executable_in` deliberately prefers the packaged `crewdesk-hub` sibling and retains a `crewdesk-cli` compatibility fallback. Daemon spawning (`client.rs`), Windows UTF-8 helpers (`server.rs`) and pane shell resolution (`pane_utf8.rs`) use that resolver. Doctor uses the hub usage string and reports `current_exe`. Process detection, Windows job/host ownership and descendant logic use PIDs, parent relationships, creation times and executable identities; no old-name-only CLI test was found there. Remaining old names in the compatibility guard, SSH default, compatibility dialog and historical terminal fixtures are deliberate compatibility/input cases.

Executed:

```text
pwsh -NoLogo -NoProfile -File docs/team/codex-round9/ci_env_test.ps1 -Root D:\CrewDesk -Out D:\CrewDesk\docs\team\r11-hub-titlebar\evidence\full-suite-2.log
exit=0
30 result blocks: 1286 passed; 0 failed; 6 ignored; 0 filtered out
```

Evidence: `evidence/full-suite-2.log`. Zero-test binary/doc-test blocks contribute zero to the totals. All seven previously failing tests pass. The harness uses private HOME/config/socket roots; no live daemon or git mutation was used.

The later security BLOCK in `lead-codex.md` is a separate follow-up in progress. This passing run precedes those production changes; its result does not clear that BLOCK. Final format/lint and another complete suite will be recorded with the security candidate.

```text
Agent Role: Authorized Codex Implementer
Instruction File: agents/implementer/AGENTS.md
Assigned Task: Repair seven full-suite rename failures and audit naming
Files Modified: tests/pane_host_lost.rs; tests/pane_resume.rs; tests/plugin_pane_path.rs; this report
Tests Executed: lead's full isolated workspace harness, full-suite-2.log
Verification Results: PASS, 1286 passed / 0 failed / 6 ignored, Cargo exit 0
Unresolved Issues: Later security BLOCK is pending separately; final candidate checks follow it
Handoff Notes: No Cargo manifest/lock changes, git mutations or live-daemon actions in this follow-up
```
