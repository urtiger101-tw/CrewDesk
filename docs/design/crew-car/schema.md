# Crew CAR frozen schemas (P0, schema_version 1)

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

Rust source of truth: `src/collab/schema/`. Add fields only with serde defaults;
renaming or removing a field needs a new `schema_version`.

## Agent (`AgentRecord`)

| Field | Type | Notes |
|---|---|---|
| `agent_id` | string | `[a-z][a-z0-9_-]{0,31}`, equals the pane's live reported agent name; `crewdesk` and `human` are reserved |
| `instance_id` | string | `inst-<12 hex>`, new on every `collab register` |
| `provider` | `codex` \| `claude` \| `generic` | selects the adapter |
| `role` | string | display only, <=48 chars |
| `capabilities` | string[] | <=32 items of `[a-z0-9-_.]{1,48}`, sorted, unique |
| `pane_id` | string? | `pN` the register call came from; never identity |
| `max_parallel_tasks` | 1..8 | slots counted over active tasks |
| `registered_ms`, `last_heartbeat_ms` | u64 | Unix ms; online while heartbeat age <= 90 s |

## Task

| Field | Type | Notes |
|---|---|---|
| `task_id` | string | `T-<n>`, assigned by the daemon |
| `created_by` | string | verified agent id or `human` |
| `spec.key` | string? | idempotency key per creator, `[A-Za-z0-9._:-]{1,128}` |
| `spec.title` / `spec.detail` | string | <=160 / <=512 chars, control chars stripped, credential-looking text rejected |
| `spec.required_capabilities` | string[] | hard routing filter |
| `spec.depends_on` | string[] | existing task ids; offered only after all `succeeded` |
| `spec.write_scopes` | string[] | relative `/` paths or globs; overlapping active scopes never run in parallel |
| `spec.priority` | 0..100 | default 50; higher first |
| `spec.max_attempts` | 1..10 | default 2; failed runs re-queue while `attempts < max_attempts` |
| `spec.to` | string? | pinned recipient (A -> B handoff or human reassign) |
| `spec.parent_id` | string? | existing task id |
| `status` | TaskStatus | see below |
| `assigned_agent_id` | string? | current holder, or `human` after takeover |
| `lease` | Lease? | stored only; list/get output shows `lease_expires_ms` instead |
| `paused` | bool | human pause; scheduler skips paused tasks |
| `attempts` | u32 | runs started (claim/accept) |
| `offers` | u32 | offers sent; part of the Inbox key `task-<id>-o<offers>` |
| `offer_message_id` | string? | Inbox message id once delivered |
| `note` | string? | last progress/finish note, <=512 chars |
| `created_ms`, `updated_ms` | u64 | Unix ms |

## TaskStatus

`queued`, `assigned`, `accepted`, `running`, `blocked`, `review`, `succeeded`,
`failed`, `recovery_required`, `canceled`. Terminal: `succeeded`, `canceled`.
Active (occupies a slot and its scopes): `assigned`, `accepted`, `running`, `blocked`.
Transition table: [../crew-car.md#5-task-lifecycle-and-lease](../crew-car.md#5-task-lifecycle-and-lease).

## Lease

`{token, agent_id, instance_id, expires_ms}`. Token: 32 hex chars. Returned once
to the holder by `task claim` / `task accept`; never in list output, events or
Inbox messages. Offer window 120 s, run window 300 s renewed by progress and heartbeat.

## Message

Crew CAR reuses the frozen Inbox message schema (`docs/inbox.md`). Scheduler
offers are `kind: handoff`, `from: crewdesk`, `key: task-<task_id>-o<n>`,
summary built by the provider adapter (<=512 bytes). Agents cannot send as `crewdesk`.

## Event

Recorded in the daemon event journal (`crewdesk-hub events list|wait`):

| kind | data |
|---|---|
| `collab.agent.registered` | `agent_id`, `instance_id`, `provider` |
| `collab.task.created` | `task_id`, `created_by`, `to` |
| `collab.task.offered` | `task_id`, `agent_id` or `message_id` + `delivered` |
| `collab.task.accepted` | `task_id`, `agent_id` |
| `collab.task.progress` | `task_id`, `status` |
| `collab.task.finished` | `task_id`, `status`, optional `reviewer` |
| `collab.task.lease_expired` | `task_id`, `from`, `to`, `instance_replaced` |
| `collab.task.human` | `task_id`, `op`, `previous_agent_id` |

## Store

`<CrewDesk home>/collab/<socket>.json` (`CREWDESK_COLLAB_STORE` overrides with an
absolute path): `{version, next_task, agents, tasks}`. Written with an atomic
replace under one daemon-wide gate. A corrupt store is reported (`store_corrupt`)
and never overwritten.
