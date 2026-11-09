# W0 plan and evidence

Plan: finish existing Cargo/alias and net paths/protocol; implement blocking TLS duplex with real loopback tests; establish profile and machine serde contracts; wire LAN/profile entry points. Add ProfileList and server hook in released files. Defer Request profile fields and B2 construction sites until lead releases them. Then F rename, then C hub; D/E wait for lead.

Ownership: main owns Cargo.toml/Cargo.lock/lib.rs, net shared contracts and released api/mod.rs/server.rs. team_rust_engineer owns W0 profile and remote/store.rs contracts. Existing titlebar/B2 edits and final Cargo patch block are preserved. No git mutations or live daemon tests.

Validation: isolated CARGO_TARGET_DIR=D:/CrewDesk/target/r11-codex; scoped tests, required fmt/clippy. Full test suite only in an isolated home/socket; all unrun checks explicitly NOT_RUN. Independent reviewer will inspect each completed part.

## Implemented and validated

- Finished original partial Cargo/alias/proto/paths work and resolved Cargo.lock with rustls 0.23.45 + ring 0.17.14, rcgen 0.14.10, HMAC/subtle/getrandom. The final temporary AcmeUI patch block was left intact; lockfile reflects that existing local patch.
- Added blocking TLS duplex, exporter/fingerprint access and cancellation. Review reproduced original saturation deadlock (16 MiB / constrained socket buffers), then independently verified the fix and forced cancellation. Reader flush uses a nonblocking send lock; send owner drains pending TLS records before releasing it. No I/O polling in idle TLS reads.
- Protocol tests bound allocation before reading input and redact token/proof Debug output. Machine serde defaults missing kind to SSH and omits SSH kind when writing, preserving old deny_unknown_fields readers. Profile types/signatures remain deliberate W0 stubs pending E.
- Added LAN/profile lib dispatch, ProfileList API dispatch, server start hook and split env overlay. One mechanical api/pane/layout.rs constructor supplies default env to compile the new SplitOptions field.

Exact commands/results (target D:/CrewDesk/target/r11-codex):

```text
cargo +1.96.1 test --locked --lib net:: --no-default-features
11 passed; 0 failed; 854 filtered out; exit 0 (initial W0 candidate).
cargo +1.96.1 test --locked --lib remote::store::tests:: --no-default-features
5 passed; 0 failed; 861 filtered out; exit 0.
cargo +1.96.1 build --locked --bins
Finished dev profile in 1m 20s; exit 0.
cargo +1.96.1 fmt --all --check
exit 0.
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings
Finished dev profile in 1m 03s; exit 0 (W0/F candidate before C).
```

Independent component rechecks after saturation/serde fixes: review-codex-W0.md APPROVE; scratch logs in target/r11-codex/review-w0. Later 16 MiB/two-peer idle and secret-redaction additions are covered by the subsequent net suite. Zero matching crewdesk-sessions tests do not count as passing tests. Full workspace tests and cross-platform/Armbian builds NOT_RUN.

Handoff: lead first deferred profile fields to E while B2 was active, then released B2's four files and D/E after C (lead-codex.md). Exact pending contract families: api::Request::PaneSplit plus all CLI/layout constructors; workspace::Request::{WorkspaceCreate,TabCreate} plus CLI/handler/test constructors; desktop_protocol::GridAction::{NewPane,NewTab} plus backend/server/tests. D owns desktop_model hub contracts. Preserve B2 CloseTab. Version 0.7.0 stays lead integration.

```text
Agent Role: Implementer (Codex)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: finish W0 section 5.1 items 1, 2, 3, 5, 6 as released by lead
Files Modified: Cargo.lock; src/lib.rs; src/cli_alias.rs (existing partial); src/net shared contracts/stubs; src/profile.rs and cli stub; src/remote/store.rs and Machine constructor; src/api/mod.rs; src/server.rs; src/api/pane/layout.rs; this report. Cargo.toml partial inherited unchanged by this agent.
Tests Executed: net 11; machine store 5; four-bin build; fmt; full all-target workspace Clippy; independent saturation/cancellation/old-reader reproduction
Verification Results: PASS executed W0 checks; independent W0 APPROVE; full workspace tests and other platforms NOT_RUN
Unresolved Issues: profile request fields and desktop hub contracts intentionally deferred to E/D; lead version bump
Handoff Notes: no live daemon tests or git mutations; C/D/E own subsequent implementations and validations
```
