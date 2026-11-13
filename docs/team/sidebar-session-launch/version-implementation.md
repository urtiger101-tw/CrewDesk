# Version status bar implementation

## Plan

Render the GUI package's compile-time version at the right edge, reserve its measured width before allocating status dots, hints and notices, and omit it when even the minimum remaining notice space would not fit. Check the rendered version, notices and hit geometry at the 720-pixel minimum in both languages, plus existing narrow-bar regressions.

## Changes

- `src/desktop_acme/chrome.rs`, `statusbar`: paints muted `v<CARGO_PKG_VERSION>` and reserves space for it; the existing notice/hint allocator receives the remaining area. On extreme widths the version is omitted to retain existing controls and notice space.
- `src/desktop_acme/chrome_statusbar_tests.rs`, `version_is_rendered_without_colliding_at_minimum_window_width`: compares the rendered version glyph geometry with an independently rendered version label, checks text and hit bounds, and checks a warning remains visible in both languages with 100 agents and a non-default font size. Existing tests cover status dots and narrow scene validity.

## Checks and results

Executed on Windows with Rust 1.96.1; package version during the test was 0.10.0. The supervisor will update the manifest and rerun integration checks against the final version.

```text
python target/refactor-kit-20261112/run_checks.py --project D:/CrewDesk --target D:/CrewDesk/target/refactor-kit-20261112/build-cwd --label version-status -- test --locked --lib desktop_acme::chrome::tests::chrome_statusbar_tests
exit_code: 0
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 1446 filtered out
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 27 filtered out
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 20 filtered out
log: D:/CrewDesk/target/refactor-kit-20261112/runs/version-status-5b242bd5/command.log

rustfmt +1.96.1 --edition 2024 --check src/desktop_acme/chrome.rs src/desktop_acme/chrome_statusbar_tests.rs
exit_code: 0

git diff --check -- src/desktop_acme/chrome.rs src/desktop_acme/chrome_statusbar_tests.rs
exit_code: 0 (Git emitted line-ending warnings only)

cargo +1.96.1 fmt --all --check
exit_code: 1: concurrent changes in src/desktop_sessions.rs and tests/crewdesk_native_resume.rs were not yet formatted.
```

Workspace Clippy, build, isolated full tests, final-version rerun, independent review and native GUI observation: NOT_RUN in this implementation slice; supervisor owns integration checks and review. No running GUI or hub was changed.

## Handoff

Agent Role: Implementer
Instruction File: `agents/implementer/AGENTS.md`
Assigned Task: Display the application version in the status bar.
Files Modified: `src/desktop_acme/chrome.rs`, `src/desktop_acme/chrome_statusbar_tests.rs`, `docs/team/sidebar-session-launch/version-implementation.md`.
Tests Executed: Eight status-bar tests via the isolated runner; file-scoped rustfmt and diff checks; workspace fmt check.
Verification Results: Scoped tests and file-scoped checks PASS; workspace fmt failed on concurrently edited files outside this scope.
Unresolved Issues: Final manifest version, integrated checks, independent review and human GUI verification remain pending.
Handoff Notes: Version derives from `env!("CARGO_PKG_VERSION")` at compilation. No Git mutations, native GUI actions or remote activity.
