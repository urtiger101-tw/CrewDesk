# F source rename and acceptance

Plan: prefer the packaged hub executable with the CLI alias as a fallback; update owned CLI/help strings and binary test lookups; preserve SSH's old remote binary default and all desktop_acme ownership. Complete documents/package in the separately owned F-docs slice.

Changed: brand::cli_executable delegates the package boundary to cli_executable_in; prefers hub, falls back only when hub is absent, preserves regular-file/same-directory/name/guard restrictions. Guard message, owned usage strings, tests' CARGO_BIN_EXE names now use crewdesk-hub. SSH remote.rs binary and its help default remain crewdesk-cli. workspace.rs strings await E per ownership table; desktop_acme strings remain with titlebar lead.

Executed evidence:

```text
CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex
cargo +1.96.1 build --locked --bins
Finished dev profile in 1m 20s; exit 0; all four real executables built.
cargo +1.96.1 test --locked --lib packaged_cli_prefers_hub
1 passed; 0 failed; 1116 filtered out; exit 0.
cargo +1.96.1 fmt --all --check
exit 0.
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
Finished dev profile in 1m 03s; exit 0 (W0/F candidate before C integration).
Python subprocess acceptance: separate temporary CREWDESK_HOME and crewdesk-r11-alias-<pid>.sock
{"version":"crewdesk-hub 0.6.0","alias_stderr":"empty","isolated_pane_list_equal":true,"home":"temporary","socket":"isolated"}
isolated daemon stopped; exit 0.
```

The root workspace filters also execute crewdesk-sessions with zero matched tests; those zero-test runs are not additional passing tests. Four-bin staged hashes and docs/package checks: report-codex-F-docs.md. Independent review: review-codex-F.md.

Human: hub help and compatible alias work. Agent: both names return identical pane-list data on the same isolated daemon, no alias warning contaminates stderr. Control: no live daemon test/restart, firewall change, swap, install, commit, or push.

Handoff: package version remains 0.6.0; spec's exact 0.7.0 acceptance waits for lead's version bump. Full package dry-run BLOCKED on licensed runtime inputs; installer execution NOT_RUN. Titlebar-owned usage strings require lead integration.

```text
Agent Role: Implementer (Codex)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: r11 F source rename and isolated alias acceptance
Files Modified: src/brand.rs; src/legacy_guard.rs; src/lib.rs; src/api/cli/**; src/automation/**; src/collab/**; src/bridge.rs; src/doctor.rs; src/i18n/catalog/cli.rs; src/inbox/cli.rs; src/integrations.rs; src/metadata.rs; src/plugins/mod.rs; src/remote.rs; src/worktree.rs; eight integration-test files; this report
Tests Executed: real four-bin build; packaged resolver regression; isolated alias version/pane-list workflow; fmt; workspace all-target Clippy
Verification Results: PASS local checks listed above; exact 0.7 version acceptance pending lead
Unresolved Issues: package runtime inputs; version bump; titlebar-owned strings
Handoff Notes: F documentation and package scope has its own report; D/E released after C; no git mutations
```
