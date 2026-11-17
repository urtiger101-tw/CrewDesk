I couldn't write `docs/team/odin-audit-20261117/findings-api.md`. The harness blocked the write for subagents, and I did not work around it, so there is no report file. The full report text (failure scenarios, evidence, fixes, Odin call log) is still in my REPL session and can be dumped on request.

Odin was unusable here. `find_referencing_symbols` returned empty for `normalize_key` and `send_key_bytes`, and `find_symbol paste_data` found nothing. Impl-method lookups errored. `get_diagnostics_for_file` on `submit.rs` was clean. I traced reachability with `rg` and by reading the code.

- **API-1, P1, `src/commands.rs:674`.** `normalize_key` slices `&rest[..2]` without a char-boundary check, so any non-ASCII key spec longer than 2 bytes panics (for example `send-keys 日本`, `bind-key`, a config `prefix`). Verified: I compiled a verbatim copy of the function and it panics.
- **API-2, P1, `src/server/pane_io.rs:21-32`** and **`crates/crewdesk-proto/src/desktop_protocol.rs:2126-2139`.** Bracketed paste never strips `ESC[201~` or other control characters. `agent prompt` (`agent.rs:596`), `pane run` (`keys.rs:170`) and GUI paste do no validation, so pasted text can break out and run as typed input. Found by reading only; I did not run it.
- **API-3, P2, `src/api/pane/mod.rs:174` and `src/api/agent.rs:487`.** A `wait-output` or `agent wait` with no timeout never notices the client disconnecting. A thread keeps polling and taking the global lock every poll interval.
- **API-4, P2, `src/proto/hello.rs:14`.** `read_hello` hands serde_json an unbuffered reader (`conn.rs:105`), so it makes one `read` call per byte on large API requests. This is inferred from how serde_json reads, not measured.
- **API-5, P2, `src/client.rs:141-148`.** `simple()` turns `Err(_)` into `Ok(())`, so a dropped connection or server panic gives exit 0 with no output.
- **API-6, P2, `src/client.rs:326-425`.** `attach_target` leaves raw mode and the alt screen on if `event::poll(..)?`, `event::read()?` or the final `execute!(..)?` fails. There is no RAII guard.
- **API-7, P2, `src/api/agent.rs:596,622`; `src/api/pane/keys.rs:170-178`; `src/server/pane_io.rs:6-19`.** `agent prompt`, `pane run` and `send-text` return `sent:true` while `write_pane` swallows write errors. Only `submit` uses the checked write path.
- **API-8, P2, `src/api/agent.rs:543-565,631`.** A waited prompt that goes Working to Idle faster than one poll interval is never seen as started. It fails with `agent_prompt_stalled` after 5 seconds even though the prompt ran, and a retry would send it twice. This is inferred from the polling design.
- **API-9, P3, `src/claude_compact.rs:122` (called from `submit.rs:331,382`).** `process_tree::capture` runs while the global state lock is held. The cost of the capture was not measured.
- **API-10, P3, `src/proto.rs:73-92`.** `write_msg` doesn't enforce the 64 MiB limit the reader applies, and the length prefix is truncated above 4 GiB. `read_msg` also allocates the full body up front.
- **API-11, P3, `src/api/pane/submit.rs:481-489`.** `submit` rejects CRLF text with a misleading "plain text" error, although `paste_data` already normalizes CRLF.

No problems found in the `crewdesk-proto` grid frame code (length caps, wide-cell pairing, selection bounds) or in the composer indexing in `submit.rs`.

Refactors worth doing:
- One shared paste-encoding function for `paste_data` and `paste_bytes`.
- One cancellable poll helper for the three wait loops.
- Split the pure composer heuristics out of `submit.rs` (1637 lines) so they can be fuzzed.