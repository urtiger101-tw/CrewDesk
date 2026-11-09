# Full-suite rename assertion review

Scope: one lightweight independent review of eight stale string assertions in the actual integrated `D:/crewdesk` 0.7 candidate. Production source is read-only. Existing `CARGO_BIN_EXE_crewdesk-hub` substitutions in these three files predate this follow-up and were preserved. No Cargo command, independent test run, daemon operation, Git mutation, external model, or production edit was performed by this reviewer.

The supplied base/head is a shared uncommitted working tree, not an immutable review commit. The previously recorded HEAD was `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; it was not re-queried for this follow-up. Exact reviewed test-file hashes are recorded below. Cargo.toml/Cargo.lock final 0.7 / Acme `58874a3` / removed-patch state is outside the write scope and was untouched.

## Findings and disposition

No open scoped finding. `findings.json` equivalent for this report: `[]`.

| Location | Reviewed replacement and retained requirement | Result |
| --- | --- | --- |
| `tests/pane_host_lost.rs:247,253` | Two exact case-insensitive executable comparisons change only `crewdesk-cli.exe` to `crewdesk-hub.exe`. Helper PID remains the shell's actual parent; daemon PID still equals the isolated server child. Host ancestry and creation-time ordering at 258–299, surviving descendants, host-lost tracking and pane-close termination assertions remain strict. | PASS |
| `tests/pane_resume.rs:149,162,272` | Two doctor usage strings and one reported client-executable substring change only `crewdesk-cli` to `crewdesk-hub`. Invalid invocations must still fail; daemon PID/version/socket, client socket/version, and executable checks remain present. | PASS |
| `tests/plugin_pane_path.rs:413,433,670` | Three help-prefix strings change only `crewdesk-cli ` to `crewdesk-hub `. Successful status, unchanged newest pane, and exact before/after snapshots of pane/session/window/focus/zoom remain required. `split-window -h` retains its horizontal-split exception. | PASS |

The observed three-file diff contains these eight string changes (2 + 3 + 3) and three pre-existing binary-environment substitutions. No assertion operator was widened and no assertion or process-identity check was deleted. Suite 1's seven failures were concrete stale-name failures: three helper-name failures at line 247, two doctor usage failures, and two help-header failures whose output already advertised `crewdesk-hub`.

## Runtime naming audit

`src/brand.rs:234–264` resolves the packaged binary by preferring `crewdesk-hub` and using `crewdesk-cli` only when the hub entry is absent. `src/server.rs:488–489` launches `__pane_utf8` through that shared resolver; `src/pane_utf8.rs:26` uses it too. `src/doctor.rs:48` reports `current_exe`, and doctor help at line 5 plus the CLI help/version output in `src/lib.rs:362–368` use `crewdesk-hub`. Process identity uses PID, captured creation time and executable identity (`src/process_tree.rs`); no old executable-name dependency was found in the audited process-control path.

Remaining `crewdesk-cli` occurrences were classified, not globally renamed: explicit resolver/legacy compatibility and its namespace tests; the remote SSH binary default/help (`src/remote.rs:15,143`); documented commands in desktop dialog copy/comments that still use the supported alias; and historical terminal-title fixtures in `src/desktop_reflow_tests.rs`. Clipboard thread names contain `crewdesk-clipboard`, which is a different name. None is evidence that these eight hub expectations should accept either executable name.

## Evidence

The reviewer directly read `evidence/full-suite-1.log` and the completed `evidence/full-suite-2.log` under this task directory. The unchanged runner `docs/team/codex-round9/ci_env_test.ps1` invokes `cargo +1.96.1 test --locked --workspace --no-fail-fast` with private home/config/data/temp roots, a unique socket and the package binary directory. This review did not launch it.

Completed suite 2 log: 30 result summaries, aggregate **1286 passed, 0 failed, 6 ignored**, with no failed summary. The two zero-test doc groups do not supply behavioral evidence. The affected groups are `pane_host_lost` **5 passed / 1 known ignored**, 9.67s; `pane_resume` **6 passed**, 2.41s; `plugin_pane_path` **7 passed**, 16.00s. These are independently inspected main-run log results, not a reviewer rerun. Main directly observed session 67317 return `exit=0`, outer exit_code=0; exit status is attributed to main, not independently rerun by this reviewer.

SHA256:

```text
f6907e277db7c1bd334506cb59e30a65bd72ccfead6977caa59ad841944986db  tests/pane_host_lost.rs
dd0d23ef48c6e24f34d350bb4cbb1b265603c9668581df10a6d4763e7fb0cd4d  tests/pane_resume.rs
f131d3a385db3f3914a87ff2517ada90b3f025a08c11c356b0259bb026c4197e  tests/plugin_pane_path.rs
7e8859eef950779dbb2496f541fc4f7f117619704b37ef9af8719b2fafa55904  evidence/full-suite-2.log
```

Odin calls for this follow-up:

1. `find_symbol(project="crewdesk", relative_path="tests/plugin_pane_path.rs", query="help", limit=15, include_body=false)` — real LSP found both destructive-help and unchanged-server-help tests; trace `e4e420ba-ae08-4e39-9f2b-5fd6c65e0d35`.
2. `find_symbol(project="crewdesk", relative_path="src/brand.rs", query="cli_executable", limit=5, include_body=false)` in the large audit batch — lookup executed; its compact response was not retained, so it is not used as evidence separately.
3. The same brand lookup repeated with compact output — real LSP returned `cli_executable` and `cli_executable_in`, successful_documents=1, backend_errors=[], not truncated; trace `476ed920-c196-49d6-8c60-64618162355d`.

Human: no change to the actual process-survival or help-state acceptance checks; native GUI interaction NOT_RUN. Agent: scoped naming and completed test-log evidence PASS. Control: ownership/read-only limits PASS. The newly appended security BLOCK in `lead-codex.md` is outside this eight-assertion review and remains a separate implementation/review gate; this disposition does not approve those security behaviors or overall release delivery.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; lead-codex.md; bounded parent follow-up
Assigned Task: Eight stale full-suite rename assertions and their runtime naming basis
Files Modified: docs/team/r11-hub-titlebar/review-codex-full-suite-rename.md only
Tests Executed: None by reviewer; directly inspected completed isolated suite logs and unchanged runner
Verification Results: PASS scoped assertion/source review; observed suite 2 1286 passed, 0 failed, 6 ignored; main observed runner exit 0
Unresolved Issues: No scoped finding; security BLOCK and ignored/native GUI/other-platform checks remain separate
Handoff Notes: Main/lead owns subsequent security fixes and the separate security review gate. No production/Cargo/Git/live-daemon changes.
```

APPROVE
