I could not write `docs/team/odin-audit-20261117/findings-automation.md`. The harness refused the write ("Subagents should return findings as text"), and I did not work around it with a shell write. The findings are below. The scratch harness is at `F:/CrewDesk/target/audit-automation-scratch/p.rs`.

**Findings (ID, severity, file:line, one line)**
- **AUT-1, P1, `src/collab/policy.rs:89-100`** (also `src/automation/decision/local.rs:39-58`): the secret check matches the bare substring `sk-`. Titles like "task-store" or "disk-usage" are rejected as credentials. Memory write skips and recall hides entries containing "task-". Verified by scratch run.
- **AUT-2, P2, `src/collab/policy.rs:61-86`**: write-scope conflict detection compares raw strings. `src/foo*` does not conflict with `src/foobar.rs`, `./src/**`, `src//a` and `Src/**` do not conflict with `src/**` or `src/a`, so two agents can be offered the same files. Verified by scratch run.
- **AUT-3, P1, `src/collab/daemon.rs:136` and `:146-162`, `src/collab/store.rs:54`**: offer delivery drops every send error silently. Inbox I/O (up to a 5 s lock wait per message) also runs under the process-wide `GATE`. An inbox that is full or corrupt makes offers expire and re-offer forever with no signal, and heartbeats can queue behind the gate.
- **AUT-4, P1, `src/agent_detection.rs:440-443` and `:94-99`** (Windows): two agent kinds in one pane tree make detection return `None`. `refresh` then calls `parent_ended`, so Claude's subagent views flip to "parent ended" while a child `codex` runs.
- **AUT-5, P2, `src/agent_inject.rs:229-234`, `:139-141`, `:369-374`**: the PowerShell hook command only doubles `'`, but PowerShell also treats curly single quotes as quote characters. The Claude hook (`$`, backtick inside double quotes) and the agy hook (`%VAR%` under `cmd /c`) have similar quoting gaps for odd install paths.
- **AUT-6, P2, `src/automation/workflow.rs:684-699`, `src/automation/orchestrator.rs:629-640` and `:724-731`**: a `create_new` `.lock` file with no liveness check. A killed run (Ctrl-C) blocks every later run until the file is deleted by hand. The plugin store and inbox use OS `try_lock` instead.
- **AUT-7, P2, `src/automation/workflow.rs:124-148`, `src/automation/orchestrator.rs:118-141`, `src/collab/store.rs:34-46`**: state files that act as write-ahead markers (`recovery_needed`, reservations, collab leases) are replaced with write + rename and no `sync_all`. After a power loss the marker can be lost and PR creation or a task can run twice.
- **AUT-8, P2, `src/subagent.rs:346-389`, `src/subagent_launch.rs:150-160` and `:227-240`**: output chunking trims each chunk and inserts `\n`, so lines spanning two chunks are split. `READ_BYTES == MAX_CHUNK_BYTES` can also drop up to 3 leading bytes.
- **AUT-9, P2, `src/integrations/subagent.rs:228-241`**: `EchoSink` uses `println!`, which panics on a closed stdout. The panic leaves the launched child orphaned and the view open.
- **AUT-10, P2, `src/automation/workflow.rs:568-576` and `:160-168`**: one failed `gh` call ends the whole polling run, even though the failing step is read-only.
- **AUT-11, P3, `src/plugins/store.rs:119-139`**: the temp name is `pid-millis`, so two atomic writes in the same millisecond fail with `AlreadyExists` (build log then `registry.json` in `register`). Low probability.
- **AUT-12, P3 (Windows perf), `src/agent_detection.rs:464-479`**: each running adapter does two full process snapshots plus a handle pin on every process, every 250 ms.

**Refactors with clear payoff**
- Replace the three hand-rolled spawn/poll/kill-tree copies (`src/automation/process.rs`, `src/plugins/process.rs`, `kill_tree` in `src/subagent_launch.rs`) with one Windows Job Object helper.
- Share one secret detector between collab and decision.
- Share one atomic-write helper with fsync (six near-copies today).
- `src/claude_compact.rs` worker: stop doing OS process capture under the global lock every 200 ms.
- `src/automation/process.rs:140-144`: cap the read of the adapter output files.
- `src/automation/orchestrator.rs:499`: the outer `sender` is never dropped, so a panicking worker would hang the run (latent).

**Odin:** `find_symbol` worked. `find_referencing_symbols` and `call_hierarchy` returned empty because the index was not warm (`index_complete_proven:false`), so I confirmed reachability with `rg` and code reading instead. `get_diagnostics_for_file` on `src/collab/policy.rs` was clean.

Verdict: APPROVE WITH FIXES