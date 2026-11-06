# Crew CAR acceptance (adapted for CrewDesk)

Fake-adapter evidence (fixture-reported panes, the pure core, the real Inbox store)
proves the runtime contract. It is **not** evidence that a real Codex or Claude CLI
read an offer and accepted work; that needs a separate manual run with real CLIs
and is recorded separately.

| ID | Criterion | P0-P2 status | Evidence |
|---|---|---|---|
| AC-01 | 3 agents in different panes run at the same time | runtime done | `collab::tests::simultaneous_agents_and_a_assigns_b_through_offer_and_accept` |
| AC-02 | Agent A assigns work to agent B | done | same test; `tests/collab_cli.rs` (`task create --to builder` from the architect pane) |
| AC-03 | Messages are not lost while B is busy | done | `busy_agent_keeps_work_queued_and_gets_it_later`; Inbox is durable |
| AC-04 | Resending does not create duplicate tasks | done | `retry_with_same_key_is_deduplicated_and_conflicting_content_rejected`; CLI dedup step |
| AC-05 | Two concurrent claimers, one valid lease | done | `exclusive_lease_two_claimers_one_winner`, `concurrent_claims_through_the_store_have_one_winner` |
| AC-06 | Crashed agent: recover or human reconciliation | done | `expired_offer_requeues_and_lost_runner_needs_recovery` (`recovery_required`) |
| AC-07 | Luna down: local rules still route | done | `local_routing_works_with_no_advisor_and_bad_advice_is_ignored` |
| AC-08 | Overlapping file scopes never write in parallel | done | `overlapping_write_scopes_never_run_in_parallel` |
| AC-09 | Human can pause, take over, reassign | done | `human_pause_takeover_reassign_and_agents_cannot_use_them` |
| AC-10 | Daemon restart restores tasks and messages | done | `restart_restores_tasks_and_redelivers_with_the_same_inbox_key`; CLI `server stop` step |
| AC-11 | Independent review of each agent's work | done | `review` status + author self-review refused |
| AC-12 | Windows and Linux native acceptance | Linux done; Windows pending | Linux box run; Windows run by the maintainer |

Safety checks:

| Check | Where |
|---|---|
| No impersonation across OS users / panes | caller resolved from the daemon's pane agent record; per-user CrewDesk pipe/socket |
| No name-only privilege | `Caller` in `policy.rs`; human-only ops refused from agent panes; `crewdesk`/`human` reserved |
| Out-of-scope writes refused | write-scope conflict is a hard routing filter |
| Messages cannot trigger commands | adapters quote task text; the daemon never executes it; no key injection |
| Push/merge/delete/deploy authorization | unchanged: governed by existing workflow approvals, not by task text |
| No secrets in logs | tokens excluded from list/events/Inbox; credential-looking task text rejected |
