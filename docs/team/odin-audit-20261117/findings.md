# Consolidated audit findings (6 auditors, 2026-11-17). Subagents couldn't write files; supervisor saved these.
Odin note: find_symbol/get_symbols_overview/get_diagnostics_for_file worked; find_referencing_symbols/call_hierarchy returned empty (index not warm per one-shot CLI call) so callers were traced with rg.

## api (Sonnet)
- API-1 P1 src/commands.rs:674 normalize_key slices &rest[..2] w/o char boundary -> panic on non-ASCII key spec (send-keys 日本, bind-key, config prefix). VERIFIED (copied fn panics).
- API-2 P1 src/server/pane_io.rs:21-32, crates/crewdesk-proto/src/desktop_protocol.rs:2126-2139 bracketed paste never strips ESC[201~ from payload -> pasted text can break out of paste mode. inferred.
- API-3 P2 src/api/pane/mod.rs:174, src/api/agent.rs:487 wait-output / agent wait w/o timeout never notice client disconnect; thread polls global lock forever.
- API-4 P2 src/proto/hello.rs:14 read_hello uses unbuffered reader (conn.rs:105) -> per-byte reads. inferred.
- API-5 P2 src/client.rs:141-148 simple() maps Err(_) to Ok(()) -> dropped connection exits 0 silently.
- API-6 P2 src/client.rs:326-425 attach_target leaves raw mode/alt screen on error paths (no RAII guard).
- API-7 P2 agent prompt / pane run / send-text report sent:true while write_pane swallows write errors (agent.rs:596,622; api/pane/keys.rs:170-178; server/pane_io.rs:6-19).
- API-8 P2 src/api/agent.rs:543-565,631 fast Working->Idle between polls -> agent_prompt_stalled false failure; retry double-sends.
- API-9 P3 claude_compact.rs:122 process_tree::capture under global lock (from submit.rs:331,382).
- API-10 P3 src/proto.rs:73-92 write_msg doesn't enforce 64MiB limit; u32 len prefix truncates >4GiB; read_msg preallocates full body.
- API-11 P3 src/api/pane/submit.rs:481-489 submit rejects CRLF text with misleading error though paste_data normalizes CRLF.

## server (Opus)
- SRV-1 P1 src/server/spawn.rs:310-312 + desktop.rs:209/290 + desktop/attach.rs:153: wake channel sync_channel(1); pane_changed try_send(Dirty) fills slot so app_clipboard try_send(Clipboard) fails -> OSC52 copies to desktop clients almost always dropped. VERIFIED by scratch test with real capacity (existing test desktop/tests.rs:2945 uses capacity 4, hiding it). Fix: pending_clipboard mailbox on Subscription, channel as doorbell.
- SRV-2 P1 src/server.rs:414-427 render tick does blocking write_msg to ANSI clients while holding global State lock (also pane_io.rs:94-96, teardown.rs:97) -> one stalled terminal freezes hub. inferred. Fix: per-client writer queue.
- SRV-3 P1 src/server/input_writer.rs:267-273 one 2s timeout on active write latches pending.closed=true permanently; pane input dead forever; TUI path swallows. VERIFIED by existing test active_timeout_closes_queue_and_shutdown_does_not_replay (asserts the behavior!).
- SRV-4 P1 src/server/teardown.rs:113-121 kill_session skips host::kill_tree that pane_exited (teardown.rs:14-22) does -> survivors of host_lost/root_exited panes orphaned on kill-session/server stop/QuitAll. inferred. Fix: shared teardown_pane helper.
- SRV-5 P2 src/server/conn.rs:204-205, src/input/mod.rs:51-52 ANSI attach/resize size unbounded (u16 65535x65535) -> vt100 eager alloc OOM abort; LAN ingress forwards. Native path clamps to GridLimits (desktop.rs:473-478). Fix: clamp.
- SRV-6 P2 src/server/desktop/resume.rs:51-53,68 resume receipts never evicted, cap 256 incl. failures -> Resume LimitExceeded until restart.
- SRV-7 P2 src/desktop_backend/reader.rs:31-40,73-77 snapshot Ack try_send on shared 128-slot input queue; full -> connection torn down.
- SRV-8 P3 src/desktop_backend.rs:662-671 Backend::drop Detach never written (writer sees closed first).
- perf: events.rs:189-196 events.wait polls global lock every 25ms per waiter -> Condvar.

## gui (Sonnet)
- GUI-1 P1 src/desktop_acme/app.rs:160-171 poll settles rename prompt from stale rename_outcome matched only by tab id (backend clears only on new send desktop_backend.rs:650; begin_rename doesn't clear); also ignores attempt.target. inferred.
- GUI-2 P1 host/pointer.rs:523,528,540 wheel scroll fixed 3 lines regardless of delta_y, no remainder accumulator -> precision touchpads scroll far too fast.
- GUI-3 P2 security app.rs:482-487 pasted file paths wrapped in "..." ; PowerShell treats U+201C/U+201D as quotes -> crafted filename can inject. inferred.
- GUI-4 P2 host/clipboard.rs:19, host/keyboard.rs:67 get_text() on UI thread -> hung clipboard owner freezes window.
- GUI-5 P2 app.rs:186-204 OSC52 from any pane overwrites clipboard, no size cap.
- GUI-6 P2 selection.rs:126 selection starting on right half of wide CJK cell drops that char.
- GUI-7 P2 host/pointer.rs:222-290,41-47 second mouse button press overwrites Press::Pane -> stuck button in TUI.
- GUI-8 P3 desktop_main.rs:14-28 std handles read before AttachConsole.
- GUI-9 P3 host.rs:248-267 Backspace/Delete/arrows by scalar not grapheme.
- GUI-10 P3 perf host/layout.rs:163,238,264 chrome_model() rebuilt every frame and per hover.
- GUI-11 P3 host/layout.rs:398-400 IME rect on pane caret under non-text dialogs.
- note: App::send overwrites local_notice each call; callers use local_notice.is_none() as success flag.

## sessions (Opus) — verified via scratch crate target/audit-sessions-scratch
- SESS-1 P1 src/desktop_sessions.rs:732-738 (+826-829, 889-891, 88) any per-file content diagnostic (Oversized etc.) marks source partial -> retention never prunes deleted sessions; index forever "partial; retry refresh". VERIFIED. Fix: only walk-incomplete blocks pruning.
- SESS-2 P1 crates/crewdesk-sessions/src/lib.rs:392-398 one torn/malformed JSONL record (crashed last line) hides entire session; cached. VERIFIED. Fix: mark Partial + Malformed diag, continue; guard lib.rs:505 keeps fail-closed when identity unread.
- SESS-3 P1 crates/crewdesk-sessions/src/sqlite.rs:81-84,250-262 opening WAL-mode DB READ_ONLY creates -wal/-shm; closing check then sees WAL -> Unsupported forever, and writes side files into agent data dir. VERIFIED. Fix: check header bytes 18/19 in SourceStamp::capture before opening, or immutable=1 URI.
- SESS-4 P2 src/desktop_sessions.rs:718-722 parse crossing 250ms tick deadline requeued forever; generation never completes. VERIFIED (fake clock). Fix: retry at most once per generation.
- SESS-5 P1 src/persist/mod.rs:694-706 (+344-348, server.rs:278) failed quarantine rename only logged -> next autosave deletes/overwrites only copy of layout. inferred (rename failure verified).
- SESS-6 P2 src/persist/mod.rs:695-696,499-500 second quarantine overwrites earlier .bad. VERIFIED.
- SESS-7 P2 src/persist/mod.rs:708-714,386-389 failed state-file delete swallowed; last="" advanced; closed sessions return on restart.
- SESS-8 P2 src/desktop_sessions.rs:565-583,1470-1477 Codex session_index.jsonl >1MiB rejected entirely; else only oldest 4096 lines -> newer renames ignored.
- perf: index_jsonl reads small files 3x (lib.rs:570-592).

## automation (Sonnet) — scratch target/audit-automation-scratch
- AUT-1 P1 src/collab/policy.rs:89-100 (+automation/decision/local.rs:39-58) secret check matches bare substring "sk-" -> "task-store","disk-usage" rejected as credentials. VERIFIED.
- AUT-2 P2 src/collab/policy.rs:61-86 write-scope conflict compares raw strings (src/foo* vs src/foobar.rs, ./src/**, src//a, case). VERIFIED.
- AUT-3 P1 src/collab/daemon.rs:136,146-162, collab/store.rs:54 offer delivery drops send errors; inbox IO under process-wide GATE.
- AUT-4 P1 src/agent_detection.rs:440-443,94-99 two agent kinds in one pane tree -> detection None -> parent_ended flips Claude subagent views.
- AUT-5 P2 src/agent_inject.rs:229-234,139-141,369-374 PowerShell hook quoting only doubles ' (curly quotes also quote); similar gaps for $/backtick and %VAR%.
- AUT-6 P2 src/automation/workflow.rs:684-699, orchestrator.rs:629-640,724-731 create_new .lock with no liveness -> Ctrl-C'd run blocks forever.
- AUT-7 P2 write+rename w/o sync_all for WAL marker state files (workflow.rs:124-148, orchestrator.rs:118-141, collab/store.rs:34-46).
- AUT-8 P2 src/subagent.rs:346-389, subagent_launch.rs:150-160,227-240 output chunking trims each chunk & inserts \n -> lines split; READ_BYTES==MAX_CHUNK_BYTES may drop up to 3 leading bytes.
- AUT-9 P2 src/integrations/subagent.rs:228-241 EchoSink println! panics on closed stdout, orphans child.
- AUT-10 P2 src/automation/workflow.rs:568-576,160-168 one failed read-only gh call ends polling run.
- AUT-11 P3 src/plugins/store.rs:119-139 temp name pid-millis collides within same ms -> AlreadyExists.
- AUT-12 P3 perf src/agent_detection.rs:464-479 two full process snapshots per adapter every 250ms.
- latent: automation/orchestrator.rs:499 outer sender never dropped -> panicking worker hangs run.

## platform (Sonnet)
- PLATFORM-1 P1 net/client/pair.rs:52-76, net/setup.rs:289-306, net/server/mod.rs:358-366,402,550 interactive 'machine add lan://' without --fingerprint waits on stdin y/N while hub kills connection after 5s -> human can't pair.
- PLATFORM-2 P2 net/pairing.rs:114,141, net/server/mod.rs:583 any allow_cidrs peer can burn pairing code with 4 garbage proofs; correct proof rejected when attempts_left==1 (off-by-one, budget 4 not 5).
- PLATFORM-3 P2 net/server/mod.rs:271-277, net/pairing.rs:56-67 malformed pairing.json makes expire_at fail in reload closure -> listener torn down every second.
- PLATFORM-4 P2 net/tls.rs:38-48 hostname.exe output must be UTF-8 -> non-ASCII computer name fails identity creation permanently. inferred.
- PLATFORM-5 P2 net/tls.rs:65-72 key.pem/cert.pem/hub-id written separately; crash between -> "incomplete LAN identity", no recovery.
- PLATFORM-6 P2 keys.rs:122-154, server/spawn.rs:291-302 query_replies: CPR answered with cursor after whole chunk; CSI split across reads dropped; reply written to PTY under State lock.
- PLATFORM-7 P2 clipboard.rs:95-97,233-304 OpenClipboard no retry; PowerShell image decoder no timeout.
- PLATFORM-8 P2 net/setup.rs:77-102 lan enable picks default route (may be VPN), only /24.
- PLATFORM-9 P2 remote/transport.rs:194-202,225-234 Windows stop() kills only ssh.exe; ProxyCommand descendants leak.
- PLATFORM-10 P2 worktree.rs:319-354, worktree/git.rs:125 in-use check reads process cwd only on Linux; git calls unbounded under static OPERATIONS mutex.
- PLATFORM-11 P3 input/copy.rs:81,84-103 copy-mode $/w/b index by char not cell column.
- PLATFORM-12 P3 net/permissions.rs owner==current user fails for files created elevated.
- PLATFORM-13 P3 shim_main.rs:196-207 cmd_fallback %VAR% expansion in quotes; multi-line prompt truncated.
- PLATFORM-14 P3 misc: relay accept loop dies on first error (net/client/relay.rs:59); config.rs:401-402 'set' accepts NaN/inf/negative for scrollback/busy_secs; --max-conns no upper bound; identity/bind failures log every second.
