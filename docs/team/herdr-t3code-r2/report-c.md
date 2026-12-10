# PARTIAL — CrewDesk alignment round 2, stream C

Three of the four checks pass in the protocol crate. All 129 crate tests pass. Workspace formatting and Clippy pass. Per-question answers require an atomic change across the public decision type, the hub and its CLI. Item 3 is stopped at the ownership boundary in the brief.

## Plan and environment

Trace each reference behavior from provider input to caller output. Reproduce gaps before editing. Add regressions for pending replies, item identity and text boundaries. Run the three required checks with the private Cargo wrapper.

Worktree `F:/crewdesk-ws/c`, branch `align-stream-c`, HEAD `e6cb7e4`. Discovery found a clean index and tracked tree plus four untracked round-2 instruction files. The wrapper supplied Cargo 1.96.1 for Windows MSVC. Existing tools and dependencies sufficed. The four pinned t3code diffs informed behavior. All provider traffic in the checks was synthetic or replayed from local fixtures.

## Findings and tests

Source and test filenames below are relative to `crates/crewdesk-agent-protocol/src/` unless a repository path is given.

| Brief item | Baseline and change | Acceptance evidence |
| --- | --- | --- |
| 1. Stray stdout | Plain banners were already recoverable. An ACP object carrying only a pending ID, a Codex null error, and a Claude control reply missing its subtype could consume the pending handshake. The codecs now check the reply envelope before changing state. Claude also checks the result subtype before ending a turn. See `lib.rs:17`, `acp.rs:533`, `codex.rs:673`, `claude.rs:132` and `claude.rs:424`. | **PASS.** A valid provider message follows the noise and completes the original handshake in `acp_tests.rs:1080`, `codex_tests.rs:754` and `claude_tests.rs:618`. Genuine provider errors still pass the existing failure tests. |
| 1. Transport | Invalid UTF-8 already produced a recoverable diagnostic. An overlong line produced a fatal event. An interrupted read could also lose the beginning of a frame and present its suffix as a fresh line. `Session::step` now reports the skipped frame, and `read_bounded_line` resumes at the same byte count. See `transport.rs:319` and `transport.rs:474`. | **PASS.** `session_recovers_after_overlong_and_invalid_stdout` at `transport.rs:571` checks the event sequence through EOF with a 4 MiB + 1 byte frame, invalid UTF-8, a blank line and a valid assistant message. `interrupted_read_keeps_the_overlong_line_boundary` at `transport.rs:543` checks that a JSON-looking suffix stays inside the discarded frame. |
| 2. Assistant identity | Already correct. Codex reads the delta's `itemId` and the completed item's `id`, independently of phase (`codex.rs:503`, `codex.rs:558`). Claude uses the provider message ID (`claude.rs:322`). The hub matches partial entries by kind and ID in `src/agent_session/store.rs:466`. | **PASS.** `phaseless_repeated_text_streams_by_item_id` at `codex_tests.rs:780` checks both deltas and completions for identical text on two IDs in one turn. `repeated_assistant_text_keeps_both_message_ids` at `claude_tests.rs:646` checks both full messages and the running turn. |
| 3. Per-question answers | `Decision` at `event.rs:118` carries one option, a denial or a cancellation. Codex sends an unsupported-method reply (`codex.rs:284`). Claude offers ordinary tool permissions and returns the original input on allow (`claude.rs:164`, `claude.rs:712`). This ACP adapter exposes one permission selection per request (`acp.rs:360`, `acp_tests.rs:499`). | **BLOCKED.** A temporary two-question codec test, `probe_two_question_request`, confirmed both provider responses below. The supported input model cannot carry two distinct answers. The temporary probe was removed after recording the result. |
| 4. Grapheme boundaries | `one_line` previously counted scalars and could detach an accent. The diagnostic stderr tail could start inside a character or emoji. `event.rs:334` preserves the existing scalar budget plus ellipsis. `grapheme.rs:3` and `transport.rs:348` find safe prefix and suffix cuts. The byte buffer stays within 64 KiB after each append. A source scan found no separate error-message truncator in the three codecs. | **PASS for the requested clusters.** `one_line_keeps_whole_clusters_at_every_cut` at `event.rs:363` checks every interior cut and exact fit for accents, Hebrew and Indic marks, a ZWJ family, flags, keycaps, modifiers and variation selectors. `stderr_tail_skips_partial_clusters_across_pipe_reads` and `stderr_cuts_respect_lossy_utf8_units` at `transport.rs:647` and `transport.rs:637` cover byte cuts, split reads and malformed UTF-8. |

The display heuristic uses Unicode 17.0 Extend and SpacingMark ranges, joiners and regional-indicator parity. A local comparison against Python 3.15.2's Unicode database checked all 1,114,112 code points and matched all 2,618 extenders. Full Unicode grapheme-break conformance is outside this heuristic.

## Cross-file handoff

- Add a question-ID-to-answers decision alongside the existing choices in `event.rs:118` and the wire-facing `src/agent_session/mod.rs:62`. Adding a crate enum variant alone breaks the exhaustive matches in `src/agent_session/pump.rs:531` and `src/agent_session/pump_tests.rs:81`.
- Expose a keyed answer map in `src/agent_session/cli.rs:333` and translate and validate it in `src/agent_session/handlers.rs:412`. The current handler checks any selected ID against the finite list of advertised permission options. Keep pending question IDs visible in the stored request (`src/agent_session/store.rs:412` and `crates/crewdesk-proto/src/agent_session.rs:102`). Retain the guard at `src/agent_session/pump.rs:421` and use an answer-specific journal label.
- Codex should preserve each native question ID in the reply's `answers` object. Claude should preserve the tool's `questions` and add an `updatedInput.answers` entry for each question using the provider's question key. Validate all keys before consuming the pending request so a caller can correct a missing or unknown key. The probe's explicit denial path is at `src/agent_protocol_cli.rs:318`.
- Update the former fatal-overflow description in `docs/design/agent-protocol-adapters.md:73`. A provider waiting for a genuine request larger than 4 MiB can still require interruption. The diagnostic includes the dropped size. The hub also applies separate scalar and byte display limits in `src/agent_session/text.rs:29`, `:59` and `:75`. Those limits need their own change if the same guarantee is wanted in snapshots.

## Verification

Exact PowerShell commands from the worktree root and final output follow. All final commands exited 0.

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh fmt --all --check
```

The formatter produced no output.

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
```

```text
    Checking crewdesk-agent-protocol v0.1.0 (F:\crewdesk-ws\c\crates\crewdesk-agent-protocol)
    Checking crew v0.19.0 (F:\crewdesk-ws\c)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 27.84s
```

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crewdesk-agent-protocol
```

```text
test result: ok. 129 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s

   Doc-tests crewdesk_agent_protocol

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

The initial run of the new regressions used the following command and exited 101. The six failures reproduced the bugs before the fixes. The temporary question probe passed and printed the observed replies.

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crewdesk-agent-protocol --no-fail-fast -- --nocapture
```

```text
test result: FAILED. 120 passed; 6 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.08s
Codex: {"error":{"code":-32601,"message":"crewdesk does not support item/tool/requestUserInput"},"id":17}
Claude options: ["allow_once", "allow_always", "deny"]
Claude updatedInput: {"questions":[{"question":"Color?"},{"question":"Size?"}]}
```

A temporary release-mode probe compared the old byte-tail operation with grapheme-aware retention. Each workload fed approximately 8 MiB in 8 KiB writes and retained 64 KiB. The table gives median microseconds over nine runs on an AMD Ryzen 9 3900X. It measures in-memory retention only. An initial implementation walked every discarded scalar. The final implementation inspects the cut and the trailing run of indicators.

| Workload | Initial implementation | Final implementation | Old byte-tail operation in final run |
| --- | ---: | ---: | ---: |
| ASCII log lines | 399408 | 1134 | 1024 |
| CJK text and emoji | 116653 | 1256 | 1045 |

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked --release -p crewdesk-agent-protocol transport::tests -- --nocapture
```

```text
ascii: median raw=1024 us, grapheme=1134 us
unicode: median raw=1045 us, grapheme=1256 us
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 120 filtered out; finished in 0.07s
```

The probe was removed before final checks. `git diff --check` passed. Live provider sessions and the owner's hub were outside this test run. Independent integration review is pending with the supervisor.

```text
Agent Role: Implementer
Instruction File: docs/team/herdr-t3code-r2/brief-c-agent-protocol.md
Assigned Task: Stream C, four agent-session protocol robustness checks.
Files Modified: crates/crewdesk-agent-protocol/src/{acp,acp_tests,claude,claude_tests,codex,codex_tests,event,grapheme,lib,transport}.rs and docs/team/herdr-t3code-r2/report-c.md
Tests Executed: Isolated workspace fmt and Clippy, all crate tests, two-question and stderr performance probes.
Verification Results: PARTIAL. Items 1, 2 and 4 pass in the crate. All required Cargo checks pass. 129 tests passed.
Unresolved Issues: Item 3 requires coordinated changes to the codec decision, CLI and hub.
Handoff Notes: Integration points and reproduction output are above. The branch and index were left as found.
```
