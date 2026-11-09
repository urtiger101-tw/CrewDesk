# Codex brief: Round 11 hub implementation

Read in this order: `AGENTS.md`, `agents/implementer/AGENTS.md`, this brief, then `docs/team/r11-hub-titlebar/spec-hub.md`. The spec is binding. The owner approved Codex for this implementation work on 2026-11-09. Use `$team-orchestrate` with `team_*` subagents, and have an agent that did not write the code review each part.

## Goal

Implement `crewdesk-hub`: the rename, LAN transport over TLS, LAN machines in the client, and agent profiles (spec parts C, D, E, F).

## Order

1. Confirm the W0 contracts exist: `src/net/{mod,paths,proto,duplex}.rs`, `src/profile.rs`, `src/cli_alias.rs`, and the `crewdesk-hub` bin in `Cargo.toml`. If they are missing or incomplete, finish spec section 5.1 items 1, 2, 3, 5 and 6 first.
2. F (rename strings) goes first, because E builds on it.
3. C (hub server).
4. E and D start only after the lead says B2 is finished.
5. Spec section 5.1 item 4 (`desktop_model.rs` hub contracts) is part of D.

## Files you must not edit until the lead releases them

- `src/desktop_acme/**` (a separate team owns the titlebar, permanently out of scope for you except where the lead says so)
- `src/desktop_model.rs`, `src/desktop_backend.rs`, `src/desktop_protocol.rs`, `src/server/desktop.rs` (B2 is editing these)

Lead-only files: `Cargo.toml`, `Cargo.lock`, `src/lib.rs`, `src/server.rs`, `src/api/mod.rs`, `CHANGELOG.md`, `agents/**`. W0 may already have edited some of these. Put any further change you need under Handoff Notes.

## Hard rules

- Do not run `git add`, commit, stash, checkout, switch, reset, rebase, clean, restore, push, or merge.
- The live CrewDesk daemon hosts the owner's working panes. Do not stop, restart, or connect tests to it. Every test hub uses its own `CREWDESK_SOCKET` and its own home directory, and shuts down when the test ends.
- Do not open LAN listeners on anything except loopback in tests. Do not change firewall rules.
- Use `CARGO_TARGET_DIR=D:\CrewDesk\target\r11-codex`.
- A plain full `cargo test` fails about 35 tests on missing environment. Run targeted tests.
- Do not claim agy multi-account support. It is unverified; record the result of the spec section 4.5 experiment as verified or not.
- Never log tokens, pairing codes, or `key.pem`.

## Checks

```text
cargo +1.96.1 fmt --all --check
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
```

Plus the tests the spec section 6.1 requires. Run the section 6.2 acceptance test on loopback only. Mark anything you did not run as NOT_RUN.

## Report

Write `docs/team/r11-hub-titlebar/report-codex-<part>.md` for each part, ending with the report block from `AGENTS.md`.
