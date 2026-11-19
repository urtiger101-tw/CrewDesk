# Crew Collaborative Agent Runtime (Crew CAR) for CrewDesk

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

Status: P0 frozen, P1–P2 implemented in `src/collab/`. P3–P5 deferred.
Source: the "Crew 優化與焦點功能" design conversation (2026-11), adapted to the
CrewDesk isolation rules in [crewdesk-spec.md](crewdesk-spec.md).

Companion documents:

- [crew-car/schema.md](crew-car/schema.md): frozen Agent / Task / Message / Event schemas.
- [crew-car/api.md](crew-car/api.md): CLI and JSON-lines methods.
- [crew-car/acceptance.md](crew-car/acceptance.md): AC-01 to AC-12, safety checks, test map.

## 1. Goal

More panes alone do not make a team. Crew CAR lets agents in different CrewDesk
panes assign work to each other, receive it reliably, and report back, while the
human keeps final authority. The daemon executes and enforces; an optional
advisor (Luna, P3) may only *recommend*.

## 2. Layers

```text
Luna Intelligence (P3, optional, separate process)  -- recommends only
        |
CrewDesk Runtime (the existing daemon)
   Task Router + Message Bus + Policy Engine + Scheduler + Task Store
        |
Agent Terminals (Codex / Claude / Generic in CrewDesk panes)
        |
Human Control (pause, take over, reassign, approve)  -- always final
```

Hard rules:

1. **No parallel control service.** The scheduler is daemon-resident
   (`src/collab/`, ticked by the daemon housekeeping thread). The foreground
   `orchestrator` CLI stays as a one-shot tool; it is not a second controller.
2. **Luna is not merged into the daemon.** P3 adds an `AgentAdvisor` hook that
   receives already-filtered candidates. With the advisor off, absent, slow or
   wrong, local rules route. Advice is re-validated; it never authorizes.
3. **No key injection as transport.** Tasks and messages travel through the
   durable Inbox and the JSON API. `send-keys` remains a human/legacy tool.
   Approve/Deny is never implemented as key injection (CD-NEXT rule: the daemon
   cannot know what an agent prompt is asking).
4. **Old APIs stay.** `agent report/status/send-keys`, `peer`/`msg`, `events`,
   AutoFocus (Off/Blocked/On on Blocked/Done edges) are unchanged.
5. **Isolation.** Store lives next to the inbox under the CrewDesk home
   (`APPDATA/crewdesk` or `~/.config/crewdesk`), file `collab/<socket>.json`,
   override `CREWDESK_COLLAB_STORE`. Only `CREWDESK_*` environment variables.

## 3. In-daemon components

| Component | Module | Responsibility |
|---|---|---|
| Schemas (P0) | `collab/schema/` | Agent, Task, TaskStatus state machine, Lease, CollabEvent |
| Registry (P1) | `collab/registry.rs` | register, heartbeat, liveness (TTL), capability lookup |
| Adapters (P1) | `collab/adapters/` | Codex / Claude / Generic delivery envelopes into the Inbox |
| Policy Engine | `collab/policy.rs` | caller identity, human-only operations, write-scope conflicts |
| Task Router | `collab/router.rs` | hard filters, then explainable local score; advisor hook |
| Scheduler (P2) | `collab/scheduler.rs` | lease expiry, assignment, DAG readiness, recovery |
| Task Store (P2) | `collab/store.rs` | durable JSON, atomic replace, restart recovery |
| API | `collab/mod.rs`, `collab/cli.rs` | `crewdesk-hub task ...`, `crewdesk-hub collab ...` |

The Message Bus is the existing Inbox (`src/inbox`). Crew CAR adds no second
message store: task offers are Inbox `handoff` messages from sender `crewdesk`
with a deterministic key `task-<task_id>-a<attempt>`, so a resend is deduplicated
by the Inbox itself.

## 4. Identity

| Field | Meaning | Lifetime |
|---|---|---|
| `agent_id` | logical identity (`builder-rust`) | permanent, survives pane moves and restarts |
| `instance_id` | one running process of that agent | replaced on every register |
| `pane_id` | where it currently runs (`p3`) | may change |
| `task_id` | work item (`T-7`) | permanent |

Rules:

- An agent call must come from a pane whose **live reported agent name equals
  `agent_id`** (the same check `msg send` uses). A name alone grants nothing.
- Re-registering creates a new `instance_id`; leases held by the old instance
  are no longer valid for completion (no zombie success).
- Human operations (pause, resume, take over, reassign, cancel) are only
  accepted from a caller with no `CREWDESK_PANE_ID` pane identity, i.e. the
  human's own shell or the GUI, never from inside an agent pane.

## 5. Task lifecycle and lease

```text
queued -> assigned -> accepted -> running -> review -> succeeded
assigned -> queued              (offer expired, agent never accepted)
running  -> blocked -> running
running  -> failed -> queued    (attempts < max_attempts)
running/accepted -> recovery_required (lease expired; side effects unknown)
recovery_required -> queued | failed  (human reconciles)
queued/assigned/accepted/running/blocked/review -> canceled (human)
review -> queued                (revision requested)
```

The transition table lives in `collab/schema/status.rs` and every mutation goes
through it; illegal transitions return `invalid_transition`.

Lease:

1. The scheduler or a `task claim` grants an exclusive lease: random token,
   `agent_id`, `instance_id`, expiry (default 120 s offer, 300 s run).
2. Every progress/heartbeat renews it. `accept`, `progress`, `complete` and
   `fail` must present the current token *and* come from the holder instance.
3. Only one lease exists per task. Two concurrent claimers: the store mutation
   is serialized by one mutex + file lock, the first wins, the second gets
   `lease_held`.
4. Expired offer (`assigned`) returns to `queued`. Expired *running* lease goes
   to `recovery_required`, not straight back to the queue, because CrewDesk
   cannot know whether the agent already pushed or wrote files.

## 6. Adapters: "inbox has a message" is not "the AI received it"

Delivery has three separate facts, stored separately:

| Fact | Where | Set by |
|---|---|---|
| offered | task `assigned` + Inbox message id | scheduler via adapter |
| read | Inbox `ack --stage read` | agent |
| accepted | task `accepted` with lease token | agent `task accept` |

A task is only considered received when the agent itself calls
`task accept`. Until then the offer can expire and be re-routed.

| Adapter | `provider` | Envelope |
|---|---|---|
| Codex | `codex` | handoff summary with explicit `crewdesk-hub task accept/complete` lines suited to Codex exec loops |
| Claude | `claude` | same facts, phrased for Claude Code hooks/slash flows |
| Generic | `generic` | minimal machine-readable `crew-task v1` line |

All adapters deliver through the Inbox and JSON API only. Fake adapters used in
tests are marked as such; passing fake-adapter tests is **not** evidence that a
real Codex or Claude CLI accepted work (see acceptance doc).

## 7. Routing (local rules, Luna off)

1. Hard filters (never traded for score): online (heartbeat within TTL), not
   paused, has every required capability, active tasks < `max_parallel_tasks`,
   no write-scope overlap with another active task, task not pinned elsewhere.
2. Score: capability coverage, idle bonus, lower load, stable `agent_id` tiebreak.
3. A human `reassign --to` pins the task; routing respects the pin.
4. P3 hook: `AgentAdvisor::recommend(task, candidates)`; the result is used only
   if it names a candidate that still passes step 1.

## 8. Policy

- No impersonation: identity check in section 4.
- No name-only privilege: capabilities come from registration by the live
  pane agent; human-only operations are rejected from agent panes.
- Scoped writes: two active tasks whose `write_scopes` overlap are never
  assigned in parallel (prefix/glob-prefix comparison).
- Messages are data: CrewDesk never executes message or task text. Adapters
  only quote it.
- No secrets in logs: titles/summaries are length-capped and control-stripped;
  values that look like tokens (`sk-`, `ghp_`, `xox`, `AKIA`) are rejected at
  task creation; lease tokens are never written to events.

## 9. Restart recovery and dedup

- The store is reloaded on daemon start. Leases keep absolute expiry times, so
  the next scheduler tick expires anything that lapsed while the daemon was down.
- `task create --key K` is idempotent per creator: same key and content returns
  the existing task (`deduplicated: true`), different content is `task_conflict`.
- Inbox offers use deterministic keys, so a re-sent offer after restart does not
  produce a second message.

## 10. Scope

| Phase | Scope | State |
|---|---|---|
| P0 | schemas, identity, lease, policy, state machine, old APIs kept | done |
| P1 | registry + heartbeat, Codex/Claude/Generic adapters via Inbox | done |
| P2 | daemon-resident scheduler, task store, claim, lease, recovery, dedup, human pause/takeover/reassign | done |
| P3 | Luna `agent_route` advisor (separate service) | deferred |
| P4 | task graph / inbox center UI beyond the Slint shell | deferred |
| P5 | multi-host federation of agents and tasks | deferred |
