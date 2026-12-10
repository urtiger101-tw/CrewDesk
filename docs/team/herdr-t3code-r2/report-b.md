PARTIAL — The Copilot prompt change is implemented and tested. Native desktop screen delivery is NO_CHANGE. ANSI screen delivery is BLOCKED on ownership of the shared render loop and client model.

## Approach and environment

Traced both attach paths from registration through rendering, writes, acknowledgement, and teardown. Compared the pinned local herdr diffs and Copilot manifest with CrewDesk's classifier. The plan was to change only demonstrated gaps in owned files, exercise the public pane status through parsed screen fixtures, and run the isolated checks.

Windows worktree `F:/crewdesk-ws/b`, branch `align-stream-b`, HEAD `e6cb7e4`. At entry only the task directory was untracked. The wrapper reported `cargo 1.96.1 (356927216 2026-06-26)`. All Cargo commands used the stream's private state and target. Existing dependencies sufficed.

## Attached clients

| Question | ANSI | Native desktop |
| --- | --- | --- |
| What waits per client? | The attach handler stores the socket writer directly in `Client.sender` at `src/server/conn.rs:233`. There is no application queue of old frames. The serializer synchronously writes and flushes one message at `src/proto.rs:90`. | A capacity-one wake channel at `src/server/desktop/attach.rs:158`, one dirty bit, one acknowledged baseline and at most one transaction awaiting ACK at `src/server/desktop/attach.rs:224`. Transactions must fit negotiated payload and staging budgets at `src/server/desktop/attach.rs:706`. |
| Can a stopped reader delay the hub, PTY, or other clients? | Yes. The render thread acquires the state mutex at `src/server.rs:319` and writes each client's socket in the loop at `src/server.rs:431`. Once a write blocks, the next viewer and PTY parsing also wait. The PTY reader takes the same mutex at `src/server/spawn.rs:300`. | Native socket writes run on the connection worker at `src/server/desktop/attach.rs:384`. Capture takes the hub lock at `src/server/desktop/capture.rs:24` and returns before the write. Invalidation uses `try_send` at `src/server/desktop.rs:220`. A stalled native reader can delay its own worker. |
| What happens to superseded frames and controls? | The render tick drains wake messages at `src/server.rs:305`. There is no per-client latest-screen mailbox. `emit` skips cells equal to its baseline at `src/render/mod.rs:351` and advances that baseline at line 410. Replacing an encoded delta can permanently omit a changed cell. OSC 52 uses the same `Output` wire variant at `src/server/pane_io.rs:102`. Detach and teardown send ordered `Exit` messages at `src/server/exec/client_cmds.rs:32` and `src/server/teardown.rs:111`. | The dirty flag survives a full wake channel. After a valid ACK advances the baseline at `src/server/desktop/attach.rs:434`, the worker checks dirty and captures the current view at line 321. The frame deadline is 10 seconds at `crates/crewdesk-proto/src/desktop_protocol/mod.rs:10`. On expiry the watchdog closes that connection at `src/server/desktop.rs:649`. Client requests use ordered blocking sends on the private reader at `src/server/desktop/attach.rs:576`. The worker writes their replies at line 476. |

**ANSI handoff.** The required ownership extension is `src/server.rs:431` and `src/server/model.rs:406`. Give each ANSI client a writer that owns socket I/O. Have the render loop mark the view dirty while the writer is busy, then render the current view from the last delivered baseline when the writer is ready. Keep reliable controls ordered and bounded, with explicit connection failure if they cannot be retained. A `Write` adapter in `conn.rs` only receives serialized bytes, after the render baseline has already advanced. The supervisor's acceptance test should pause one writer, verify the other viewer receives updates, then resume and compare the slow viewer's reconstructed screen with the newest view, including cells changed only in skipped updates. The ANSI fix and that acceptance test are outstanding.

**Native evidence.** The existing test at `src/server/desktop/tests.rs:1351` posts 1,000 invalidations to an undrained receiver. It observes one wake, the dirty flag, and cleanup after closure. The transaction test at line 1156 checks patch baselines and full fallback. Two private-socket tests in `tests/grid_patch_stream.rs:304` and line 380 exercised actual delivery. Multi-viewer isolation follows from the per-client path above. The socket tests did not measure two simultaneous readers or process memory.

## Copilot attention

Previously every process kind used the same four generic rules. `src/agent_detection.rs:149` already identifies the Copilot executable. `classify_copilot`, `copilot_row`, `copilot_working`, and `copilot_footer` at `src/attention.rs:82` add a Copilot-specific selection rule within the existing six non-empty visible rows. It requires a question, permission heading, or highlighted choice above paired Enter and Esc actions. It accepts reversed keys, bordered rows, and narrow wraps. A newer recognized work banner ends the older prompt. On a quiet working banner alone, normal status policy applies. Fresh output still makes the pane Working.

`refresh` at `src/attention.rs:252` samples the process kind and output generation, classifies outside the lock, and rechecks both before publishing. Existing generic rule IDs and explicit report precedence are preserved. Human and agent checks use the public pane status and the existing attention events. For the control check, the heuristic only publishes a hint. The user still decides whether to grant permission.

| Test in `src/attention/tests.rs` | Evidence |
| --- | --- |
| `copilot_selection_needs_a_visible_prompt_body_and_paired_keys` | Eight positive VT screens become Blocked, including a prompt arriving after a background banner. |
| `copilot_working_banners_footer_help_and_old_scrollback_do_not_block` | Thirteen negative screens stay Idle, including unrelated rows between keys, background and interrupt banners, and a body beyond the six-row limit. |
| `copilot_selection_respects_process_kind_quiet_time_and_output_generation` | Shell, other-agent, and active-output controls stay clear. Two refreshes produce one activation. New output restores Working and produces one clearing edge. |

The initial focused run exposed a false positive when ordinary output separated the two keys. The parser now requires a contiguous footer made of recognized hints. The regression fixture passes. These are synthetic English CLI screen fixtures. A live Copilot session was not exercised.

## Isolated verification

The following PowerShell commands ran from the worktree root. The final checks used `$env:CARGO_NET_OFFLINE = 'true'`. Each final command exited 0.

```powershell
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh fmt --all --check
# No output.

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 51s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib attention::tests
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 1974 filtered out; finished in 0.52s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib server::desktop::tests::notifications_coalesce_without_blocking_and_closed_subscriptions_are_removed
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1984 filtered out; finished in 0.00s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib server::desktop::tests::transactions_patch_the_acknowledged_baseline_and_fall_back_to_a_new_full_stream
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1984 filtered out; finished in 0.01s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --test grid_patch_stream
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.41s
```

Initial iteration, exit 1, before the footer correction:

```text
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib attention::tests::copilot
test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 1982 filtered out; finished in 0.01s

error: test failed, to rerun pass `-p crew --lib`
```

`git diff --check` passed. Independent review and the full workspace test suite were not run by the Implementer. The changes affect status classification and use the existing renderer and wire formats.

```text
Agent Role: Implementer
Instruction File: docs/team/herdr-t3code-r2/brief-b-clients-copilot.md
Assigned Task: Round 2 stream B, slow attached clients and Copilot prompt states.
Files Modified: src/attention.rs, src/attention/tests.rs, docs/team/herdr-t3code-r2/report-b.md.
Tests Executed: Isolated fmt, workspace Clippy, 11 attention tests, 2 native unit tests, 2 private-socket integration tests.
Verification Results: PARTIAL overall. Copilot PASS. Native desktop NO_CHANGE. All final checks PASS.
Unresolved Issues: ANSI socket writes under the hub mutex. Fix and two-viewer acceptance test require a follow-up.
Handoff Notes: Assign the shared ANSI render loop and Client model for the follow-up. Copilot changes are ready for independent review. Git index, branch, and HEAD were not modified.
```

## B2

**PARTIAL.** The four attached ANSI send sites now hand off to a bounded writer per client. A stopped reader no longer holds the hub mutex. The two-viewer repaint, control ordering, and private-socket checks passed on Windows. Two immediate process-exit paths outside B2 ownership still need to call the shutdown helper before complete acceptance.

### Plan and implementation

Trace attach, diff production, OSC 52, detach and teardown. Move socket I/O to the client writer. Check queue capacity before rendering. Replay a stalled and a healthy terminal, then run the isolated server and ANSI integration checks.

- `src/server/conn.rs` registers the writer in `handle_conn`. The reader and writer retain the same accepted socket so cancellation can interrupt both. The detached creation acknowledgement releases the hub lock first. `src/server/model.rs` changes the sender field. Preview clients keep their existing sink without starting a thread.
- `src/server.rs` calls `State::render_ansi_clients` on ordinary render passes and periodic ticks. `src/server/client_outbox.rs` reserves one frame through write completion. A busy client invalidates its baseline and skips rendering. When ready, the renderer emits a full repaint from current state. An I/O failure closes that connection and the next render removes it.
- `src/server/pane_io.rs`, `src/server/exec/client_cmds.rs`, and `src/server/teardown.rs` enqueue clipboard output and exit reasons in the same FIFO. The cap is 16 controls and 4 MiB of control payload per client, including a control in flight. Overflow disconnects the peer. These are implementation choices. The transport still uses the existing wire format.
- Detach removes the input identity immediately. The writer drains earlier output and the final `Exit`. On Windows it flushes the named pipe before disconnecting, so a reading peer can consume the final bytes. A closing client has a two-second grace period. Regular renders and session teardown do not wait for it. The explicit CLI and API daemon-stop paths preserve their existing shutdown lock and wait only up to the absolute drain deadlines. Normal last-session exit also honors pending exits.

### Acceptance evidence

| Check | Result |
|---|---|
| Slow and healthy terminal | `stalled_writer_skips_frames_while_peer_updates_then_repaints_the_latest_screen` parked the writer, applied 1,000 revisions, and observed one frame in flight and zero queued frames. The other viewer received incremental output. The recovered VT state matched the healthy viewer, including a cell changed only during an intermediate revision. |
| Control order | `detach_delivers_frame_then_clipboard_then_exit_and_closes` exercised the real copy and detach commands. Decoding produced the frame, OSC 52, and the exit reason in order, followed by writer closure. |
| Bounded controls and error removal | `count_and_byte_overflow_disconnect_even_with_a_control_in_flight` exercised both limits. `failed_writer_is_removed_on_the_next_render` injected a broken pipe. |
| Private socket lifecycle | `last_session_exit_is_read_before_the_private_socket_closes` read the frame and exit reason through EOF on a test-owned socket. `expired_exit_cancels_a_blocked_socket_and_releases_the_writer` exercises cancellation with a peer that does not drain the frame. |

The queue counts measure retained work. The reported debug timing sample covers the synthetic pane updates and render handoffs. The integration tests exercise real ANSI attach and input against private hubs. Unix execution and independent review are NOT_RUN.

### Shutdown handoff

`src/server/exec/session_cmds.rs:112` (attached `Cmd::KillServer`) and `src/server/desktop/attach.rs:20` (native `QuitAll`) still stop the agent sessions and call `process::exit(0)` immediately. The process can exit before a reading ANSI client's worker delivers the queued reason. Both files are outside the assigned ownership. In the first location replace the final `stop_all` and `exit` calls with `self.finish_shutdown()`. In the second use `state.finish_shutdown()`. The helper already stops the protocol agents. The supervisor should verify both actions with a reading ANSI peer on a private hub.

### Isolated verification

PowerShell ran in `F:\crewdesk-ws\b` on Windows with cached dependencies, Cargo 1.96.1 and the pinned MSVC toolchain. The manifest identifies the package as `crew`. All final commands below exited 0. The three ANSI attach integration files were identified from their raw `Hello/Attach` messages. The CLI contract test also covers detached creation and piped attach.

```powershell
$env:CARGO_NET_OFFLINE = 'true'
& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh fmt --all --check
# No output.

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh clippy --locked --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 18.69s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib server
test result: ok. 154 passed; 0 failed; 1 ignored; 0 measured; 1836 filtered out; finished in 2.03s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --lib server::client_outbox::tests -- --nocapture
1000 stalled render passes (including pane updates): 3.9792ms
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 1985 filtered out; finished in 0.37s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --test pane_autofocus --test pane_reorder --test plugin_pane_path
# pane_autofocus
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 27.06s
# pane_reorder
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.34s
# plugin_pane_path
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 12.77s

& 'C:/Program Files/Git/bin/bash.exe' F:/crewdesk-ws/crewdesk-cargo.sh test --locked -p crew --test cli_contract
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.56s
```

During development the first focused build reported Rust error `E0624` for the private method `exec_client_cmds`. The detach test now calls the normal `State::exec` entry point. The first format check identified test-file formatting. Rustfmt on the owned module resolved it. A final refinement made the cancellation test wait for the peer to read the length prefix before expiring the exit. The six-test rerun above covers that refinement. The ignored server test is an existing opt-in native-grid release benchmark. All seven plugin-path tests passed on this host. Scoped `git diff --check` passed.

```text
Agent Role: Implementer
Instruction File: docs/team/herdr-t3code-r2/brief-b2-ansi-writer.md
Assigned Task: Isolate attached ANSI socket writers, bound queued output, preserve repaint and Exit ordering.
Files Modified: src/server.rs, src/server/model.rs, src/server/conn.rs, src/server/exec/client_cmds.rs, src/server/pane_io.rs, src/server/teardown.rs, src/server/client_outbox.rs, src/server/client_outbox/tests.rs, docs/team/herdr-t3code-r2/report-b.md (B2).
Tests Executed: Isolated fmt, workspace Clippy, server library filter, six focused outbox tests, pane_autofocus, pane_reorder, plugin_pane_path, cli_contract.
Verification Results: PARTIAL overall. All executed checks passed. Server filter 154 passed and one opt-in benchmark ignored. Integration and CLI tests 19 passed.
Unresolved Issues: Two out-of-scope immediate shutdown callers can race delivery of the final ANSI Exit. Unix execution and independent review are NOT_RUN.
Handoff Notes: Wire the attached KillServer and native QuitAll paths to State::finish_shutdown and verify their final Exit on a private hub. Prior Copilot changes are preserved. Branch align-stream-b, HEAD e6cb7e4, empty index diff.
```
