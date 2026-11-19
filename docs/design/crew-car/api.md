# Crew CAR API (P1-P2)

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

Every command is also a JSON-lines method on `crewdesk-hub api serve`
(`{"id":1,"method":"task.create","params":{"args":["--title","..."]}}`).
Replies are JSON; errors are `{"error":{"code","message"}}`.

Caller identity: `CREWDESK_PANE_ID` is resolved by the daemon to the pane's live
reported agent name. Without it the caller is the human.

## Agents

| Command | Caller | Result |
|---|---|---|
| `collab schema` | any | `{schema_version}` |
| `collab agents` | any | agents with `online`, `active_tasks` |
| `collab register --provider P [--role R] [--cap C ...] [--max-parallel N]` | agent | new `instance_id` |
| `collab heartbeat --instance ID` | agent | renews liveness and that instance's leases; `stale_instance` after re-register |

## Tasks

| Command | Caller | Effect |
|---|---|---|
| `task create --title T [--key K] [--to A] [--cap C] [--dep T-N] [--scope S] [--priority N] [--max-attempts N] [--detail D] [--parent T-N]` | human or agent | queued task; same key + content returns `deduplicated: true`, different content `task_conflict` |
| `task list [--status S]`, `task get ID` | any | public task view (no lease token) |
| `task claim ID` | agent | pull a queued task: `accepted` + `lease_token`; loser gets `lease_held` |
| `task accept ID` | offered agent | `assigned` -> `accepted` + `lease_token`; others get `not_offered` |
| `task progress ID --lease TOKEN [--blocked] [--note N]` | holder | `running`/`blocked`, renews lease, reply shows `paused` |
| `task complete ID --lease TOKEN [--review] [--note N]` | holder | `succeeded`, or `review` with `--review` |
| `task fail ID --lease TOKEN [--note N]` | holder | `failed`; re-queued while attempts remain |
| `task approve ID` / `task revise ID` | human or a different agent | `review` -> `succeeded` / `queued`; author gets `forbidden` |
| `task pause|resume ID` | human | toggles `paused` |
| `task takeover ID` | human | revokes lease, `queued` + paused, holder `human` |
| `task reassign ID [--to A]` | human | revokes lease, re-queues, re-pins (or unpins) |
| `task cancel ID` | human | `canceled` |
| `task done ID` | human | marks `succeeded` (after a takeover) |

Error codes: `forbidden`, `agent_not_registered`, `stale_instance`, `task_not_found`,
`lease_held`, `lease_invalid`, `not_offered`, `not_eligible`, `task_paused`,
`dependencies_pending`, `invalid_transition`, `not_in_review`, `task_conflict`,
`store_full`, `store_corrupt`, `invalid_argument`.

## Typical agent loop

```sh
crewdesk-hub collab register --provider codex --cap rust --cap testing
crewdesk-hub msg list --to builder --unread          # offers arrive from `crewdesk`
crewdesk-hub task accept T-7                         # proves receipt, returns lease_token
crewdesk-hub task progress T-7 --lease $TOKEN --note "tests written"
crewdesk-hub task complete T-7 --lease $TOKEN --review
crewdesk-hub task create --title "Review T-7" --to reviewer --key review-T-7
```
