# Test safety and verification plan

Discovery by crewdesk_tests (GPT-6.1 Sol xhigh), consolidated by supervisor. Rust/Cargo 1.96.1, rustfmt/clippy and locked offline/no-deps metadata were checked successfully; these do not constitute a test baseline.

## Isolation
Keep the user's installed GUI/hub/wrappers intact. Use separate task build directories, private HOME/APPDATA/LOCALAPPDATA/TEMP/XDG/Codex/Claude/OpenCode/config/state/log paths and unique CrewDesk sockets. Preserve real USERPROFILE and Cargo/Rustup homes for Windows identities/toolchains. Clear inherited CREW*/CREWDESK*/TMUXLIKE controls, default session roots/native npm bins to [], use serial tests. Build all workspace bins before native integration tests; CREWDESK_TEST_PACKAGE_BIN and PATH must point at the same private target/debug.
The task-local runner is ignored at target/refactor-kit-20261112/run_checks.py; it propagates Cargo exit and records command/log/count evidence. It is separately reviewed. Existing codex-round9 runner hardcodes shared target/debug and only prints its exit; do not use unchanged. Existing original-Crew guardian cannot run unchanged because its required D:/Crew/target/releases does not exist. Hosted-only CI helper must not be used by spoofing hosted-runner environment.

## Targeted checks
- desktop_acme::host::tests::clicking_a_recent_session_opens_that_session_in_a_pane: actual in-process pointer/action dispatch, fake backend only.
- desktop_backend::tests: request routing, startup cwd and pending/uncertain resume behavior.
- desktop_sessions::tests: supported versions, identity/architecture/package verification, source/cwd checks and lossless native argv.
- crewdesk_native_resume integration: actual private ConPTY probe, argv/cwd/nonce; no external model call.
- autofocus policy/desktop tests and pane_autofocus integration: green baseline before approved extraction; tests frozen during refactor.

## Full candidate gate
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
cargo +1.96.1 build --locked --workspace --bins
cargo +1.96.1 test --locked --workspace --no-fail-fast -- --test-threads=1
Save verbose logs under target/refactor-kit-20261112. Count passed/failed/ignored per suite, not just wrapper exit. Independently review current Rust diff after validation. GUI startup can be inspected with a unique socket because desktop instance identity includes socket. Physical GUI clicks and real paid vendor model sessions are not equivalent to probe tests and must be reported separately if unrun.

## Evidence boundaries
Discovery found six ignored tests (clipboard, PTY fixtures, actual index measurement and known host-lost boundary); ignored is not PASS. Remote CI is separately reported; PR gate may be conditional/manual. No numerical code coverage claim.

Agent Role: Test safety analyst
Instruction File: agents/tester/AGENTS.md
Assigned Task: safe current baseline/targeted/final test plan
Files Modified: none by analyst; supervisor wrote consolidation
Tests Executed: no Cargo test baseline during discovery
Verification Results: toolchain/metadata checks passed; exact runner limitations established
Unresolved Issues: integrated full gate and GUI acceptance pending
Handoff Notes: implementation owners collect RED/GREEN or frozen-baseline evidence, root integrates and final-tests
