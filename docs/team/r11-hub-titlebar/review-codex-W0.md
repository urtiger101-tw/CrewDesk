# W0 independent review

- task_id / actor_instance / next owner: `r11-hub-titlebar-W0-review` / `/root/independent_review` / `/root` (implementer), then lead.
- Base: `e9def560c43eac0738d21d6de1911dd59b4e9f2f`. Head: uncommitted shared working tree; no invented head SHA. Reviewer did not author production changes.
- Write scope: this report only; reproduction files/builds are under ignored `target/r11-codex/review-w0/`. No Git mutation, daemon connection, service restart, external write or paid model call.
- Acceptance: spec §5.1 W0 shared contracts, released API/server wiring, bounded handshake frames, blocking TLS duplex, machine serde compatibility. Budget: one scoped review and affected-fix verification. Dependencies: lead owns remaining integration/build gates; C/D/E/F remain separate slices.

## Findings and disposition

| ID | Initial issue and concrete trigger | Evidence | Final disposition |
| --- | --- | --- | --- |
| W0-1 | `src/net/duplex.rs:42`: send mutex remained locked during blocking TCP send, while reader acquired it before receiving. Simultaneous saturated peer writers could prevent both readers from draining data. | A reconstructed copy of the original `flush` and its original call sites failed with 16 MiB per direction, Windows loopback, 4096-byte requested send/receive buffers, writers started 200 ms before readers. Both writers/readers returned WSA10060; exit 1, `baseline-16m.log`. The 1 MiB baseline passed, demonstrating why that size alone missed this case. | **RESOLVED / PASS.** Reader uses nonblocking lock acquisition; send owner drains queued records before release. Exact revised module passed 1 MiB and 16 MiB bidirectional byte checks. |
| W0-2 | `src/remote/store.rs:42`: writing a pure SSH catalog added `kind:"ssh"` while retaining version 1. Old `Machine` has `deny_unknown_fields`, so normal machine edits made the resulting v1 unreadable by the previous binary. | Actual current and HEAD `store.rs` modules in one scratch executable: both loaded original v1; new serialization then failed HEAD deserialization with `unknown field kind`; exit 1, `serde-compat.log`. | **RESOLVED / PASS.** Default SSH kind is omitted; revised output remains version 1 and HEAD deserialization succeeds, exit 0, `serde-compat-fixed.log`. LAN still serializes `kind:"lan"`. |
| W0-3 | After W0-2's fix, `legacy_catalog_defaults_to_ssh_without_lan_endpoint` still expected the removed `kind` field. | Actual current store tests: 4 passed, 1 failed, exit 101. | **RESOLVED / PASS.** Assertion now checks absence; independently recompiled affected suite passes 5/5, exit 0. |

No previous-round report exists for this W0 slice. No unresolved correctness finding remains in the reviewed W0 scope. The `pub(crate)` visibility of State-accepting profile functions is consistent with internal consumers; Odin confirms `api::handle` calls `summaries`.

## Independent verification

Environment: Windows; Rust 1.96.1; cwd `D:/crewdesk`; loopback only. Direct `rustc` used already built dependencies from `target/r11-codex/debug/deps`, avoiding contention with the main agent's Cargo build. These are component harness results, not a whole-project Cargo/CI claim.

| Status | Command/check | Exit / result |
| --- | --- | --- |
| PASS | `rustc +1.96.1 --edition=2024 --test target/r11-codex/review-w0/w0_tests.rs ...`; `w0_tests.exe --nocapture` | 0; actual protocol and revised duplex modules, 10 tests. Includes over-limit header rejection before body read, malformed JSON, unknown fields, fingerprint, simultaneous 1 MiB, peer EOF and idle read-count stability. The harness provides only the existing generic JSON frame-writer boundary. |
| PASS | `duplex_candidate.exe 16777216` | 0; 16 MiB each direction, exact byte comparisons, constrained buffers. `candidate-16m-fixed.log`. |
| PASS | `duplex_candidate.exe 16777216 shutdown` | 0; cancellation returned in 0 ms and woke a blocked writer within 2 s with WSA10053. `candidate-forced-shutdown-fixed.log`. |
| PASS | `serde_compat.exe` against current and HEAD store modules | 0 after fix; old-shape pure SSH output loads in previous type. |
| PASS | `rustc +1.96.1 --edition=2024 --test target/r11-codex/review-w0/serde_compat.rs ...`; `store_tests.exe current::tests:: --nocapture` | 0; 5 passed, 0 failed. Other crate boundaries are unused stubs; no catalog file or IPC is touched. |
| PASS | `git diff --check -- src/net src/profile.rs src/profile/cli.rs src/remote/store.rs src/api/mod.rs src/api/pane/layout.rs src/server.rs src/lib.rs Cargo.toml Cargo.lock` | 0; only LF/CRLF notices. |
| PASS (static) | W0 wiring and source contracts | Both bin entry files call `crew::run`; dependencies/lock use requested ring backend; final lead-owned Cargo patch block retained. `ProfileList` dispatch, split-env override and post-listen LAN hook match the spec. Frame length is checked before body allocation; Auth/Issued Debug redact token/proof. |
| NOT_RUN by reviewer | Whole-project fmt/clippy/Cargo build, hosted CI, packaged binaries, actual profiles, LAN auth server and GUI | Main reports local fmt/clippy/build success; this review does not substitute those reports for independent execution or claim complete R11 acceptance. |

Reproduction sources and logs: `target/r11-codex/review-w0/`. `run-w0-review.ps1` compiles the harnesses with explicit existing dependency rlibs and reruns their positive checks. The baseline copy reconstructs the original flush implementation; it is labeled as such rather than claimed to be an immutable former commit. Initial negative results are retained separately. The stale-assertion failure was followed by only the affected store-suite recheck.

Reviewed/tested SHA256:

| File | SHA256 |
| --- | --- |
| `src/net/duplex.rs` (equals tested snapshot) | `2f0a6042eaa95e3423727d0cf2cadc80def66171e26929e0b75bbd70cd5c641f` |
| `src/net/proto.rs` | `fe042dbeef5ece2a4980c76eec6201147c01eabcb9df904d216c684cc5ceed79` |
| `src/remote/store.rs` (final affected-suite run) | `34daf4ec746f5112196a23ef19724b0dcbd4624365fc44e5f247ed30ae27c37e` |
| `src/profile.rs` | `5fd66fff9c4be90f3d557583ab93fa5d14bd946a96c1c6806d51d6db46141424` |
| `Cargo.toml` | `2d7c9c51f7a6bffe2ab4643039ea70fe499d51b237963fd2d6b6e9cd9d31b452` |
| `Cargo.lock` | `8ff96c14bc627a343b88cf26a1227733c625563a0781bd1543059b3442dd4f3b` |

## Odin call log

All calls used configured project `crewdesk`. Its root resolved to `D:/CrewDesk`; write/inspection/shell permissions were false. No missing backend was observed. Diagnostic results are LSP evidence and explicitly do not prove a clean build.

| Call | Arguments / result |
| --- | --- |
| `project_analysis` | Live Rust project and configured rust backend identified; backend probe/build/tests NOT_RUN. |
| `get_schemas` | `tool=find_symbol`; contract returned. |
| `find_symbol` | `src/net/duplex.rs`, query `TlsReader`; actual LSP struct, impls and methods returned. |
| `get_schemas` | `tool=find_referencing_symbols`; contract returned. |
| `get_schemas` | `tool=call_hierarchy`; contract returned. |
| `get_schemas` | `tool=get_diagnostics_for_file`; contract returned. |
| `find_referencing_symbols` | `src/net/duplex.rs`, `impl Shared/flush`; five calls found: reader pre-read/error/post-packet, writer write/flush. |
| `call_hierarchy` | `src/profile.rs`, zero-based 87:8 incoming; BACKEND_ERROR `Column outside document` as source changed. |
| `get_diagnostics_for_file` | Initial `src/net/duplex.rs`; current, 0 diagnostics; clean-build proof false. |
| `get_diagnostics_for_file` | Revised `src/profile.rs`; current, 0 diagnostics; clean-build proof false. |
| `find_symbol` | `src/profile.rs`, query `summaries`; actual updated definition located at zero-based line 88. |
| `call_hierarchy` | `src/profile.rs`, zero-based 88:15 incoming; `api::handle` found; index-completeness not proven. |
| `get_diagnostics_for_file` | Revised `src/net/duplex.rs`; current, 0 diagnostics; clean-build proof false. |
| `get_diagnostics_for_file` | Revised `src/remote/store.rs`; 0 errors/warnings, 2 inactive-unix hints on Windows. |
| `find_symbol` | Revised `src/net/duplex.rs`, query `flush`; Shared/Write definitions returned. |

## Scope and handoff

- W0 `net` server/client/auth/CLI placeholders and profile loading/validation/CLI remain intentionally unimplemented. They fail explicitly or return no listener; this is not a claim that C/D/E runtime works.
- `Request` profile fields and desktop contracts were intentionally deferred by the lead. B2 is now released, and those additions belong to E/D; preserved B2 CloseTab code was not reviewed here.
- Cargo version is still 0.6.0 at this W0 boundary; final 0.7.0/version rename, F packaging and C LAN operation require their own scoped acceptance. The temporary AcmeUI patch block remains lead-owned.
- Retain a saturated duplex regression in production tests: the scratch Windows socket-buffer setup and 16 MiB test source are available in `duplex_harness.rs`; 1 MiB alone passed the faulty baseline. This is a regression recommendation, not an additional open blocker after the verified fix.
- Human/Agent: PASS for the reviewed protocol/compatibility primitives; user-facing R11 workflow NOT_RUN. Control: PASS within this review; no live services or external side effects.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: W0 shared contracts and released wiring; r11-hub-titlebar-W0-review
Files Modified: docs/team/r11-hub-titlebar/review-codex-W0.md; ignored target/r11-codex/review-w0 scratch artifacts only
Tests Executed: Independent protocol/duplex component tests 10/10; real store tests 5/5; 16 MiB bidirectional saturation; forced writer cancellation; current-to-HEAD serde compatibility; diff whitespace check
Verification Results: PASS scoped source review and affected fixes; NOT_RUN whole-project Cargo/hosted CI/GUI/actual LAN auth/profile runtime
Unresolved Issues: No open W0 correctness finding; C/D/E/F and final project validation remain separate
Handoff Notes: W0-1/2/3 resolved with independent evidence. Next owner main/lead; no Git mutation, live-daemon connection or restart. Scope approval does not authorize commit/release.
```

APPROVE
