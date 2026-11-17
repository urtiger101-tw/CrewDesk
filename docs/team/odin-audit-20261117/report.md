# Odin audit round — supervisor report (2026-11-17)

Team: supervisor Claude Opus 5.5; adviser Fable 5.2 (triage plan `plan.md`, final review `review-fable.md`);
auditors 2×Opus + 4×Sonnet (`findings-*.md`, consolidated `findings.md`); implementers WP-1/2/4 Opus, WP-3/5/6/7/8/9b Sonnet, WP-9a + Round c Haiku, Round b Sonnet.

## Outcome
- 54 findings → 5 rejected as intended/tested behaviour, ~30 fixed, the rest deferred (see plan.md §1 and review-fable.md "Carry to next round").
- Fable final review: 8 WPs approved; 1 blocking issue (quadratic `strip_paste_end` under the state lock) fixed in Round c with a 200k-level regression test.
- Supervisor integration: `collab::policy` made `pub(crate)` so `sk_key_like` has one copy.

## Verification (isolated CARGO_TARGET_DIR=target/final-verify, toolchain 1.96.1-msvc)
- `cargo fmt --all --check`: clean
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: clean
- `cargo test --locked --workspace --no-fail-fast`: 1757 passed, 3 failed, 6 ignored.
  The 3 failures (`tests/plugin_pane_path.rs`) fail identically on an untouched HEAD worktree → pre-existing/environmental.

## Build-cache warning
The shared `target/debug/deps` had hard-linked, stale `libcrewdesk_sessions-*.rmeta` files: generic fns (e.g. `parse_jsonl<R>`) were
compiled from old metadata, so tests ran old code even after "Compiling". Several implementers saw this too. Use a clean target dir (or `cargo clean`) before trusting results.

## Diffstat
```
warning: in the working copy of 'crates/crewdesk-proto/src/desktop_protocol/tests.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'crates/crewdesk-sessions/src/lib.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'crates/crewdesk-sessions/tests/sqlite.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'crates/crewdesk-sessions/tests/synthetic.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/agent_detection.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/automation/decision/local.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/automation/orchestrator.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/client.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/desktop_acme/app.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/desktop_sessions.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/net/server/mod.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/net/tls.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/proto.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/server/conn.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/server/input_writer.rs', LF will be replaced by CRLF the next time Git touches it
warning: in the working copy of 'src/server/tests.rs', LF will be replaced by CRLF the next time Git touches it
 AGENTS.md                                          |  48 ---
 crates/crewdesk-proto/src/desktop_protocol.rs      |  18 ++
 .../crewdesk-proto/src/desktop_protocol/tests.rs   |  37 +++
 crates/crewdesk-sessions/src/lib.rs                |   5 +
 crates/crewdesk-sessions/src/sqlite.rs             |  16 +
 crates/crewdesk-sessions/tests/sqlite.rs           |  38 +++
 crates/crewdesk-sessions/tests/synthetic.rs        |  36 +++
 src/agent_detection.rs                             |  85 ++++-
 src/automation/decision/local.rs                   |   2 +-
 src/automation/decision/tests.rs                   |  10 +
 src/automation/orchestrator.rs                     |  11 +-
 src/automation/workflow.rs                         |   1 +
 src/client.rs                                      |  27 +-
 src/collab/mod.rs                                  |   2 +-
 src/collab/policy.rs                               |  60 +++-
 src/collab/store.rs                                |  10 +-
 src/commands.rs                                    |   3 +-
 src/commands/tests.rs                              |   9 +
 src/config.rs                                      |  20 ++
 src/desktop_acme/app.rs                            | 127 +++++++-
 src/desktop_acme/host.rs                           |   3 +
 src/desktop_acme/host/pointer.rs                   |  44 ++-
 src/desktop_acme/host/tests.rs                     |   1 +
 src/desktop_acme/host/tests/keys_rename.rs         |   6 +-
 src/desktop_acme/host/tests/subagent_gestures.rs   |   2 +-
 src/desktop_acme/selection.rs                      |  13 +-
 src/desktop_sessions.rs                            | 350 ++++++++++++++++++++-
 src/input/mod.rs                                   |   4 +-
 src/integrations/subagent.rs                       |   5 +-
 src/net/server/mod.rs                              |  38 ++-
 src/net/tls.rs                                     |  56 +++-
 src/persist/mod.rs                                 |  65 +++-
 src/persist/tests.rs                               |  54 ++++
 src/plugins/store.rs                               |  34 +-
 src/proto.rs                                       |  26 +-
 src/server/conn.rs                                 |  36 ++-
 src/server/desktop.rs                              |  22 +-
 src/server/desktop/attach.rs                       |  23 +-
 src/server/desktop/tests.rs                        |  56 +++-
 src/server/input_writer.rs                         | 199 ++++++++++--
 src/server/pane_io.rs                              |  19 +-
 src/server/teardown.rs                             |  51 +--
 src/server/tests.rs                                |  34 ++
 43 files changed, 1480 insertions(+), 226 deletions(-)```
