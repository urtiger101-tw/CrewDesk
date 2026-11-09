# P1 controller test diagnosis

Status: source inspection only, 2026-11-10. No test, worker, model, daemon, or doctor was run. P1 is editing concurrently; hashes below identify an observed snapshot rather than a final candidate. Earlier `mock_agent_command` and `inter_agent_message_propagation_and_dependent_task_coordination` appeared in the first search but were removed from the integration test while this diagnosis was in progress. Their full earlier body and failure output were not captured, so no specific JSON/quoting failure is claimed for that revision.

## Package boundary: concrete mismatch

`src/automation/process.rs:63` calls `brand::configure_child` before spawn. `src/brand.rs:234-242` derives the package directory from the test executable's parent. The `CREWDESK_TEST_PACKAGE_BIN` override is compiled only under `#[cfg(test)]` (`src/brand.rs:47-48,186-187,240-241`). An integration test in `tests/` links the library as a normal dependency, not a unit-test build; the override therefore does not apply to that linked library. Its executable generally lives in `target/debug/deps`, where the hub and guard must be siblings. At inspection `target/r14-p1/target/debug/deps/crew.exe` existed but its sibling `crewdesk-hub.exe` did not; the package siblings under `D:/CrewDesk/target/debug` do exist. Thus a worker can fail at package resolution before it starts, independent of stdin or stdout. Confirm this exact failure via `TaskState.note` or preserved raw error, not just a status assertion.

**Minimal P1 fix:** put runtime-spawning controller tests in `src/automation/orchestrator/controller_tests.rs` and register `#[cfg(test)] mod controller_tests;` in `src/automation/orchestrator.rs`, or extend the existing unit module `src/automation/orchestrator/tests.rs` (already has a `Fixture`). Run with a private, sanitized environment and `CREWDESK_TEST_PACKAGE_BIN=D:/CrewDesk/target/debug` set **before process startup**; preserve real Windows `USERPROFILE`. This uses the existing test-only boundary without changing production lookup rules or copying binaries into shared `deps`. Focused command after implementation settles: `cargo +1.96.1 test --locked --lib automation::orchestrator::tests::inter_agent_message_propagation_and_dependency_injection -- --nocapture`, and the corresponding `active_worker_cancellation_drains_in_flight_tasks_and_resumes_without_replay` filter. If moved to `controller_tests`, use that module in the filter. Check nonzero counts, exact errors and source freshness; this document records no PASS.

The integration test's controller timeout/malformed cases call adapters too; merely asserting `fallback_reason.is_some()` can pass because package setup failed before the adapter ever ran. In unit-test fixture context, assert a timeout-specific or malformed-response-specific reason and, where needed, a fixture marker proving the adapter started. Keep offline, no real credentials, global settings, paid inference, or owner panes.

## Worker protocol: separate from package failure

The scheduler expands literal argv placeholders and sends JSON containing `task`, `model`, `agent`, optional `effort`, and, for a downstream task, `dependencies` objects with `taskId`, `sourceAgent`, `targetAgent`, `status`, `summary`, and `usage` (`src/automation/orchestrator.rs:432-466`). `process::run` passes argv directly, redirects stdin from a file and captures stdout/stderr separately. A successful worker must exit zero and emit only a JSON object shaped `{"usage":{"input_tokens":2,"output_tokens":1},"summary":"done"}`; unknown top-level fields are rejected (`orchestrator.rs:104-108,490-500`). A shell script must quote JSON correctly; stderr or a prior setup error is not a JSON parser error.

At inspection P1 had already added Windows-only real subprocess tests `inter_agent_message_propagation_and_dependency_injection` and `active_worker_cancellation_drains_in_flight_tasks_and_resumes_without_replay` under the existing unit module (`tests.rs:375-510`). Preserve them. Strengthen the dependent worker to parse stdin JSON and assert task ID, source, target, and summary, rather than just a substring, then assert actual resulting messages and task outcomes. For cancellation, the current fixed 50 ms delay can fire before a worker has actually started on a slow host; have the worker signal an owned fixture marker once active, wait for that signal with a bounded deadline, then request cancellation. Record worker dispatches in fixture-local trace and verify completed tasks are not replayed. Keep platform-specific fixture scripts explicitly scoped and report other OS coverage separately.

Separate current fixture bug: `TaskMessage` derives `#[serde(rename_all = "camelCase")]`; a version of `inspect_plan_state_reads_durable_state_offline` wrote `task_id`, `source_agent`, `target_agent`, `timestamp_secs`. Use `taskId`, `sourceAgent`, `targetAgent`, `timestampSecs`, or serialize a typed `TaskMessage`. Prewritten state only verifies deserialization and cannot replace an actual dependency/message execution test. P1 may already be correcting this concurrently; re-read the candidate.

## Snapshot hashes

Observed in `D:/CrewDesk/target/r14-p1`; the integration test changed during inspection, so re-fingerprint before testing:

- `tests/automation_controller_tests.rs`: `1E1DAA926C7639CFAF588324CACE576DC93F0B33B965B934D2FD91A55F8D544D` (earlier observed `70F81B48A774F2A5590527E4DE4226F9A61781CD0E425B80A7107DB736CE4D6B`).
- `src/automation/process.rs`: `6EADEFD955A360069CE540E3C25E59D85A3E6AAE473DD1655CD7DBA055AE229C`.
- `src/automation/orchestrator.rs`: `CA8D866F2081A07A791FC5C112B476C0A2D2BB012D4E9AFE166D14D5843F8848`.
- `src/automation/orchestrator/tests.rs`: `D3832935D318290819EB502E94DE032B3F333DF66F9D9F43B7946010A78487F1`.
- `src/brand.rs`: `A68FAB90D83EF4D4EA08D491C129B16F8C11DBBF44865F6B3B96ABE7F335BD69`.

```text
Agent Role: Tester
Instruction File: agents/tester/AGENTS.md
Assigned Task: Diagnose P1 controller test process and fixture contracts
Files Modified: docs/team/r14-usability-subagents/p1-test-diagnosis.md
Tests Executed: None
Verification Results: Source-based diagnosis; runtime reproduction NOT_RUN
Unresolved Issues: Original failure output unavailable; concurrent P1 edits; affected tests require fresh isolated execution.
Handoff Notes: Restore real worker tests under cfg(test), prove correct dependency routing and cancellation, and verify adapter failure reasons.
```
