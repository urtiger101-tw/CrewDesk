# Agent protocol adapters (Claude / Codex / ACP)

Status: 2026-11-23 plan, round 1 in progress. Owner request: integrate each provider's
structured agent interface, one independent adapter per provider, instead of reading the TUI
screen.

## Why

Today every agent runs as an interactive TUI in a PTY pane. CrewDesk learns about it through
hooks injected by the pane shim, OSC titles and screen text. That cannot tell "the model got my
message" from "Enter was pressed" ([COLLABORATION-PLAN.md](../collab/claude-codex/COLLABORATION-PLAN.md)
D and line 138). All three provider families now ship a machine interface over stdio:

| Provider | Interface (verified on this machine, 2026-11-23) | Framing |
|---|---|---|
| Claude Code `2.1.330` | `claude -p --input-format stream-json --output-format stream-json --verbose` (the Claude Agent SDK drives the same mode) | One JSON object per line, both directions. Permission and control messages use `control_request` / `control_response`. |
| Codex `0.171.0` | `codex app-server` (`--listen stdio://` default; marked experimental) | JSON-RPC 2.0, one message per line. `codex app-server generate-json-schema --out DIR` prints the full protocol schema offline. |
| Antigravity `agy` / Gemini CLI | `agy acp` (stdio default); `gemini --experimental-acp` (gemini not installed here) | ACP (Agent Client Protocol, from Zed): JSON-RPC 2.0, one message per line. |

Claude and Codex have no official ACP support. Zed publishes third-party ACP bridges for both;
we do not depend on them, so a change in one provider touches only its own adapter.

## Shape

```
crates/crewdesk-agent-protocol/      pure library: serde + serde_json + std only
  src/lib.rs        Provider, re-exports
  src/event.rs      shared event model + Codec trait + LaunchOptions     (integrator)
  src/transport.rs  child process over stdio, bounded line reader          (integrator)
  src/claude.rs     Claude stream-json codec                               (Claude adapter owner)
  src/codex.rs      Codex app-server JSON-RPC codec                        (Codex adapter owner)
  src/acp.rs        ACP JSON-RPC codec (agy, gemini)                       (ACP adapter owner)
  tests/fixtures/<provider>/*.jsonl   recorded or schema-derived lines
src/agent_protocol_cli.rs            `crewdesk-hub agent-protocol ...` (integrator)
```

A **codec** is a pure state machine: it turns stdout lines into shared `Event`s plus any lines
that must be written back (handshake steps, JSON-RPC replies), and turns user actions (prompt,
permission decision, interrupt) into lines to write. Codecs never do IO, so every adapter is unit
tested from fixture lines without starting a model. The transport owns the child process and is
shared by all three.

The shared `Event` set is deliberately small: session started, turn started, assistant text and
reasoning (delta or full, with an `item_id` so a full message replaces its deltas), tool call
started, tool result (completed / failed / declined), permission request, permission resolved,
turn completed (with outcome and usage), error, and `Unknown` for framed messages the codec does
not map. The probe counts `Unknown` types so we learn what each provider really sends.

Rules every codec follows (the binding text is the `Codec` doc comment in `event.rs`):

1. Never invent completion. `TurnCompleted` comes only from the provider's own end-of-turn
   message (`result`, `turn/completed`, the `session/prompt` response), an error response to the
   codec's own turn request, or the agent's stdout closing (`on_eof`).
2. Never auto-approve. A permission request becomes an `Event::PermissionRequest`; only an
   explicit `Decision` (`Select { option_id }`, `Answer { answers }`, `Deny`, `Cancel`) from the caller produces a
   reply. Requests that end without the caller (withdrawn, turn over) get `PermissionResolved`.
3. Answer every server-to-client JSON-RPC request, echoing its id verbatim. Requests the codec
   does not support get a JSON-RPC error (`-32601`), never silence, so the agent does not hang.
4. Traffic of other threads or sub-agents (Codex child threads, Claude `parent_tool_use_id`)
   never starts or ends this session's turn.
5. Malformed or non-JSON lines become `Event::Error { fatal: false }`; they never panic.
6. Report capabilities honestly (`steer_mid_turn`, `interrupt`, `resume`,
   `enforces_read_only`). A capability is `true` only when the protocol defines it; the probe
   confirms it live.

`LaunchOptions.approval` defaults to `ReadOnly`: Codex read-only sandbox with the `untrusted`
approval policy, Claude `--permission-mode plan`. ACP has no client-enforced read-only mode, so
the ACP codec reports `enforces_read_only: false`. Without this a Codex user config with
`approvalPolicy = never` would run tools with no request ever reaching the caller.

The transport strips `CREWDESK_*`, `CREW_*`, `TMUXLIKE*` and `CLAUDECODE*` from the child's
environment, kills the whole process tree on Windows (`taskkill /T /F`; `Child::kill` would leave
the agent's shells holding the pipes), skips a stdout line over 4 MiB with a non-fatal error that
names its size (as t3code does, a stray line never ends the session; if the skipped line was a
request the agent now waits on, interrupt the turn), and records both directions when asked.

## Per-provider mapping (round 1)

**Claude** (`claude.rs`). Launch: `-p --input-format stream-json --output-format stream-json
--verbose --include-partial-messages --permission-prompt-tool stdio`, plus `--model` /
`--resume` when given. Handshake: a `control_request` `initialize`; its `control_response` makes
the codec ready (`system/init` arrives only after the first prompt). Prompt:
`{"type":"user","message":{"role":"user","content":...}}`. No steering: a mid-turn user line is
queued, not merged.
Map `system/init` → session started, `assistant` content blocks → text / tool call, `user`
`tool_result` blocks → tool result, `stream_event` deltas → text deltas, `result` → turn completed
with `total_cost_usd` and usage. `control_request` `can_use_tool` → permission request; reply
`control_response` with `behavior: allow|deny`. Valid `AskUserQuestion` inputs use positional
IDs (`q1`, `q2`, ...). An answer preserves the input and adds `updatedInput.answers`, keyed by
question text. Multiple selections are joined with a comma and a space.
Interrupt: `control_request` `interrupt`.

**Codex** (`codex.rs`). Launch: `app-server`. Frames carry no `jsonrpc` member. Handshake:
`initialize` (with `clientInfo`) → on response send the `initialized` notification and
`thread/start` (or `thread/resume`) → ready when the response gives the thread id. Prompt:
`turn/start`; the turn id arrives in its response, and `turn/steer` (`expectedTurnId`) and
`turn/interrupt` (`threadId` + `turnId`) need it. Map `turn/started`, `item/agentMessage/delta`,
`item/reasoning/*`, `item/started` / `item/completed`, `turn/completed`, `error` (non-fatal; it
carries `willRetry`). Usage is not in `turn/completed`: it comes from `thread/tokenUsage/updated`
and is attached to the turn end. Server requests `item/commandExecution/requestApproval`,
`item/fileChange/requestApproval` and `item/permissions/requestApproval` → permission request;
file-change approvals carry no paths, so the codec builds the summary from the cached
`item/started` item. `item/tool/requestUserInput` maps each native question ID to its own
answer array. Deny returns an RPC error. Cancel also interrupts the request's turn.
The optional recording masks secret answer fields in the outgoing reply.
`serverRequest/resolved` → permission resolved. MCP elicitation is
declined; the legacy `execCommandApproval` / `applyPatchApproval` and every other server request
get `-32601`. Field names come from the generated schema.

**ACP** (`acp.rs`). Launch: `acp` for agy, `--experimental-acp` for gemini. Handshake:
`initialize` (protocol version 1, client capabilities `fs` and `terminal` off) → `session/new`
(`cwd`, empty `mcpServers`) or `session/load` (only when the agent advertises `loadSession`) →
ready with `sessionId`. An auth-required error is fatal and names the agent's `authMethods`.
History replayed during `session/load` is not reported as a live turn. Prompt:
`session/prompt`; its response's `stopReason` → turn completed. Map `session/update`
notifications (`agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update`).
`session/request_permission` → permission request; reply `outcome: selected` with the chosen
`optionId`, or `cancelled`. Interrupt: `session/cancel` notification plus a `cancelled` answer to
every pending permission request. Client-side `fs/*` and `terminal/*` are not offered.

## CLI (round 1)

```
crewdesk-hub agent-protocol capabilities [--json]
crewdesk-hub agent-protocol probe claude|codex|acp [--program PATH] [--cwd DIR]
                                  [--prompt TEXT] [--timeout SECS] [--record FILE] [--json]
```

- `capabilities` is offline: each adapter's declared capabilities and whether its executable is
  on `PATH`.
- `probe` without `--prompt` runs only the handshake (no model turn). With `--prompt` it sends
  one real turn, which uses the account and may cost money. The probe asks for read-only mode
  and denies every permission request; for ACP, which cannot enforce read-only, the summary
  says `enforces_read_only: false`. `--record` saves every line in both directions for fixtures.
- The probe resolves the real executable, skipping a `PATH` directory that holds
  `crewdesk-shim`, because the pane shim would otherwise inject CrewDesk hooks into the run.

## Delivery slices

| Round | Work | Done when |
|---|---|---|
| 1 | Library crate, three codecs, transport, `agent-protocol` CLI, fixtures | fmt/clippy clean; codec unit tests from fixtures pass; handshake probe against the installed claude, codex and agy reported (pass / fail / not run, with output). |
| 2 | Live capability probe with one real turn per provider; record real fixtures; fix mappings | Each mapping row above is marked verified or corrected from a recording. |
| 3 | Hub integration: a protocol-backed agent session owned by the hub, reported through the existing event log and metadata (working / blocked / done from real protocol events) | Agent state no longer depends on PTY quietness for protocol sessions. |
| 4 | Desktop: a protocol pane (transcript, tool calls, permission prompt with explicit buttons) | Owner acceptance with all three providers. |

The owner authorized rounds 2–4 on 2026-11-23. Round 2 ran one text-only turn and one
file-write turn per provider (results below); rounds 3 and 4 follow the design in the next two
sections. Rounds 3 and 4 were implemented and smoke-tested live on 2026-11-24 (results at the
end of the round 3 section); owner acceptance of the desktop card is still open.

### Round 2 results (live, 2026-11-23)

| Provider | Text turn | Write turn | Learned |
|---|---|---|---|
| claude 2.1.330 | completed, 6.6 s | `ExitPlanMode` permission asked and denied; turn completed | `input_tokens` excludes cache reads/writes; `system/status`, `system/thinking_tokens`, `system/commands_changed`, `rate_limit_event` carry nothing for the caller |
| codex 0.171 | completed, 6.5 s | command approval asked and denied; turn completed | approvals carry `availableDecisions` (here `accept`, `acceptWithExecpolicyAmendment`, `cancel`; no `decline`); `warning` notifications; 34 `mcpServer/startupStatus/updated` per start |
| agy 1.5.14 | completed, 5.5 s | **no permission request: agy wrote the file by itself** | confirms ACP cannot be held read-only by the client; tool calls carry `name` + `args`; usage arrives in the `session/prompt` response; `session_info_update` names the session |

Redacted recordings are fixtures (`tests/fixtures/*/live-*.recorded.jsonl`); account, path,
machine and setup lists are removed by the redaction step before they enter the repo.

## Round 3: hub-owned agent sessions

A protocol session is **not a pane**: `Pane` is a PTY (parser, master, writer, child are used
throughout the hub and the desktop capture). It is a separate store on the hub `State`
(`agent_sessions: agent_session::Store`), keyed `s<N>`, modelled on the subagent store.

- `agent-session start PROVIDER [--cwd] [--model] [--approval read-only|ask] [--pane pN]
  [--prompt TEXT]` spawns the agent through `crewdesk-agent-protocol` with the real executable
  (skipping `crewdesk-shim` directories) and returns `{"session":"sN"}` at once; the handshake
  continues in the background.
- One pump thread per session owns the `transport::Session`. It calls `step` without the hub
  lock and applies the returned events under the lock. API handlers never write to the agent
  directly: they send a command to the pump thread over a channel, and the pump writes and
  replies (so a slow write never holds the hub lock).
- State: `starting → idle ⇄ working ⇄ blocked → exited | failed`, derived only from codec
  events (`ready`, `TurnStarted`, `PermissionRequest` / `PermissionResolved`, `TurnCompleted`,
  fatal `Error`, EOF). Never from silence.
- The transcript keeps the last `MAX_ENTRIES` entries (`crewdesk_proto::agent_session`); deltas
  are merged into one partial entry that the complete message replaces.
- The event journal gets identity and outcome only — `agent_session.started`,
  `agent_session.state` (`{session, state}`), `agent_session.permission` (`{session,
  request_id, tool}`), `agent_session.turn` (`{session, outcome}`), `agent_session.ended` — never
  text, so the 512-entry ring is not flooded.
- `wait sN --state ...` blocks (polling, lock released) until the state matches or the timeout
  passes, so scripts and other agents can drive a session.
- Closing the owning pane stops its sessions; hub shutdown stops all. A hub restart ends every
  session (daemon memory only, like subagents).
- Prompts go through the same guard as `agent prompt` (pause-all and holds apply).

Rules from the design review (binding for the implementation):

- **Process tree.** Each agent runs in a Windows job object with `KILL_ON_JOB_CLOSE`
  (`transport::Killer`), so its shells and node children die with it, also when the hub exits
  through `std::process::exit` or crashes. `stop_all` still runs before every hub exit path.
- **Locking.** The pump calls `step` with a short timeout (≤ 50 ms) and no lock; it takes the
  hub lock (`api::lock`) only to apply events. A handler never holds the lock while it waits for
  the pump's reply (≤ 5 s, else `agent_unresponsive`). `pane_removed` and `stop_all` only fire
  the `Killer` and mark the session; they never wait. A pump panic is caught and fails the
  session instead of the hub.
- **Ordering.** The pump marks the session `working` under the lock before it acknowledges a
  `prompt`, so a `wait --state idle` sent right after cannot return the previous idle.
- **Ids and epoch.** Session ids are monotonic and never reused within one hub run. Actions
  (`prompt`, `steer`, `respond`, `interrupt`, `stop`) take an optional daemon epoch; a stale one
  fails with `stale_epoch`.
- **Bounds.** At most 16 sessions, 4 pending requests, 6 options per request (ids ≤ 128 bytes),
  400 entries and 512 KiB of entry text per session, 16 KiB per entry, 4 KiB of permission
  detail; every string is bounded and validated (`Snapshot::validate`). `stop` on an ended
  session removes it; `start` evicts the oldest ended session when the store is full.
- **Read-only.** `ReadOnly` is the default. ACP agents cannot enforce it, so starting one needs
  `--allow-unenforced`; without it `start` fails with `read_only_unenforced`.
- **Answers.** `respond --option` must name an option of the request that is pending now.
  For questions, `respond --answer` must cover every question ID. A validation error leaves
  the request pending. Each request accepts up to 16 questions, 32 options per question,
  16 KiB of question fields combined and 16 KiB of answer values combined.
  Deny, Cancel, Interrupt and Stop remain available during a hold. A hold or pause-all blocks
  prompt, steer, Select and Answer. The `agent_session.permission_answered` journal event carries
  the session ID, request ID and decision. For an answer it also carries the visible answers
  by header, with `(hidden)` for each secret question.
- **Codex refusal.** Deny sends `decline` (the turn continues) even when `availableDecisions`
  lists only `cancel`: codex 0.171 accepts it (round 2 recording). Cancel sends `cancel`.
- **Lost commands.** A command the pump has not picked up within 5 s is withdrawn
  (`agent_unresponsive`) and never applied later; one already taken is waited for up to 25 s
  more, then reported as `outcome_unknown`.
- **Output backpressure.** At most 256 stdout lines are buffered per agent. An agent that stops
  reading its stdin while flooding stdout stalls only its own session; `stop` still ends it.

Live smoke test against a private hub (2026-11-24, claude 2.1.330, codex 0.171, agy 1.5.14):
one text turn per provider completed with state from protocol events; agy without
`--allow-unenforced` was refused; claude's and codex's write requests blocked the session, a
wrong option and a wrong epoch were refused, `--deny` let both turns complete with no file
written; `interrupt` ended a running codex turn as `interrupted`; `stop` ended and then removed a
session; `kill-server` with two live sessions left none of their 49 descendant processes.

## Round 4: desktop session card

The desktop shows each session as a floating card over its pane (or over the focused pane when
it has none), following the subagent float:

- The hub publishes `GridServerMessage::AgentSessions(Snapshot)` when the store revision
  changes, behind a new optional capability `agent_sessions`; older GUIs never receive it.
- The card shows provider, title, state and model; the transcript (user, assistant, reasoning
  collapsed, tool calls and results); a red notice when `enforces_read_only` is false; pending
  permission requests with one button per offered option (no default, nothing approved by a
  key press alone); and a prompt field (Enter sends, Esc leaves the field) plus Interrupt and
  Stop buttons.
- Actions go back as hub API requests over the local socket (`Request::AgentSession(...)`),
  like the launch dialog does; a LAN hub shows the card read-only.

Rules from the design review:

- The snapshot is a tail: the last 80 entries per session, about 256 KiB in all, with
  `truncated` set; `agent-session read` returns the whole transcript. Publishing is throttled to
  one frame per ~100 ms, and the capability is withheld when the frame budget is under 64 KiB.
- Permission buttons: no default button, no Enter or Space activation, disabled while the prompt
  field has focus and for ~300 ms after a new request appears; each answer carries the epoch and
  the request id it was shown for. The card shows the request's `detail`, not just its summary.
- Scope cuts for this round: no steer, start or resume from the GUI; reasoning shows as one
  collapsed line; only the once-options (allow once / reject once) are shown as buttons; one
  card per pane (the newest session); the transcript sticks to the bottom unless scrolled up.

## Risks

- Codex app-server and Claude `--permission-prompt-tool stdio` are experimental or
  lightly documented; fields can change between versions. Fixtures are pinned to the versions
  above, and the probe reports unknown message types instead of failing.
- The Claude `control_request` details come from the Agent SDK's behaviour, not a published
  spec. Round 1 fixtures for Claude are synthesized and marked so; round 2 replaces them with
  recordings.
- A protocol session bypasses the pane shim, so CrewDesk's injected hooks do not run there; round
  3 must report state from protocol events instead.
