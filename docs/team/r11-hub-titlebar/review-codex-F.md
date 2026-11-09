# F independent review

- task_id / actor_instance / next owner: `r11-hub-titlebar-F-review` / `/root/independent_review` / `/root`, then lead.
- Base: `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; head is the uncommitted shared tree. Reviewer did not author F.
- Owned output: this report; scratch files only in ignored `target/r11-codex/review-f/`.
- Acceptance: spec §1 rename/alias, verified packaged sibling resolution, unchanged SSH binary default, four-bin packaging, current documentation and manual-firewall instructions. Budget: one bounded F pass; no production edits, Cargo contention, daemon tests/restarts, swap/installer/firewall execution, Git mutation or external/paid use.
- Inputs: current diff; brief/spec/lead replies; `report-codex-F-docs.md`. Whole-project CI evidence is not independently rerun here. C changes occurring in parallel are excluded.

## Findings and disposition

No confirmed source correctness defect was found in this F pass. No prior F review finding exists. Source review is approved, with two explicit remaining release-acceptance conditions:

1. **NOT COMPLETE — version.** Actual built hub and alias both return `crewdesk-hub 0.6.0`; spec §1.3 requires `crewdesk-hub 0.7.0`. Version bump is lead-owned and already identified as final integration, not silently treated as passed.
2. **BLOCKED — full package dry-run.** Licensed `conpty.dll` and `OpenConsole.exe` inputs matching the existing inventory are unavailable. Four real binaries and script syntax were verified; this does not prove a validated complete payload, ZIP or installer. Next owner: lead supplies authorized runtime inputs and runs the actual package `-DryRun`.

These are bounded release conditions, not requests to redesign code or weaken input/licensing checks. This report does not approve complete R11 release or authorize deployment.

## Independent evidence

Windows, Rust 1.96.1, cwd `D:/crewdesk`. Inherited `CREW*` variables were removed for CLI execution; home/socket were private under the ignored review directory. Initial version invocation used an invalid socket name without `.sock`; the existing boundary correctly rejected it. After correcting that harness input, both binaries passed. No daemon was contacted.

| Status | Check | Result / evidence |
| --- | --- | --- |
| PASS | Exact `cli_executable_in`, `resolved_absolute`, `within` and existing resolver test extracted unchanged from current `src/brand.rs`, compiled with `rustc +1.96.1 --edition=2024 --test` and actual anyhow dependency | 1 passed; exit 0, `target/r11-codex/review-f/brand-resolver.log`. Covers hub preferred, alias-only fallback, neither present, hub-only and missing guard. Temp directory redirected under ignored target. |
| PASS | Actual `target/r11-codex/debug/{crewdesk-hub,crewdesk-cli}.exe --version` | Both exit 0, identical `crewdesk-hub 0.6.0`, zero stderr bytes. `target/r11-codex/review-f/alias-version.json`. Version-policy gap remains above. |
| PASS | Source behavior/caller trace | Resolver preserves canonical same-directory file/name checks and refusal guard. Alias uses the same `crew::run` entry point. SSH default remains `crewdesk-cli`; remote help documents an explicit upgraded-hub override. No PATH or original-Crew fallback added. |
| PASS | F Rust/test rename audit | 27 string/test files inspected against HEAD. String changes are mechanical CLI-name updates; three target-lookup test files deliberately retain unrelated existing fixture strings. Their diffs only change the `CARGO_BIN_EXE_*` target. Brand resolution and guard are the separately reviewed behavior changes. |
| PASS | PowerShell `Parser::ParseFile` for `scripts/package_crewdesk.ps1` and `scripts/swap-release-20261109-hub.ps1` | Exit 0 for both. Scripts were parsed, never invoked. |
| PASS | Package source boundary | Four exact binary names required. Existing file/path/runtime/notice/hash checks precede first output write. `-DryRun` stages payload/manifest, then returns before ZIP/Inno invocation; ordinary mode still requires IsccPath. UTF-8 BOM retained. |
| PASS | Four real staged binary hashes | Independently compared all staged files to `target/r11-f-docs-package-input-20261109/four-bin-inventory.json`; all match. Inventory explicitly says staging only and full package BLOCKED. |
| PASS | Current documentation audit | 20 changed/current docs/skills; 57 relative links exist; old CLI guide is exactly three lines; hub guide covers alias, TOFU fingerprint, full privileges, default-off LAN and manual Private-profile firewall rule. |
| PASS | Protected-source and whitespace checks | `git diff --quiet -- scripts/swap-release-20261109.ps1 docs/design/inputs` exit 0; scoped `git diff --check` exit 0 (LF/CRLF notices only). New swap file retains the required warning and is not executed. |
| NOT_RUN | Independent isolated-daemon hub/alias pane-list equality; complete package dry-run; ZIP/installer compilation; installer visual acceptance; GUI/titlebar; Linux/aarch64; hosted CI | Main reports prior isolated alias pane-list equivalence. This report does not substitute that statement for independent execution. Full packaging is BLOCKED above. |

## Odin call log

Configured project `crewdesk` and read-only policy were established during W0 `project_analysis` (see `review-codex-W0.md`). F calls:

| Call | Result |
| --- | --- |
| `find_symbol(project=crewdesk, relative_path=src/brand.rs, query=cli_executable)` | Real LSP definitions for public wrapper and private resolver returned. |
| `find_referencing_symbols(..., name_path=cli_executable)` | 11 references returned, including client spawn, desktop backend, pane shell/server spawn, local transport, plugin paths, child_path and tests. Parallel C CLI call is outside this F review. |
| `call_hierarchy(..., position=244:4, direction=outgoing)` | BACKEND_ERROR `External path is not authorized`; no inferred outgoing hierarchy is presented as an Odin result. Static source inspection supplied the trace instead. |
| `get_diagnostics_for_file(..., relative_path=src/brand.rs)` | Current; 0 errors/warnings, 1 inactive-unix hint on Windows; explicitly not a clean-build proof. |

Reviewed SHA256:

| File | SHA256 |
| --- | --- |
| `src/brand.rs` | `e18607797f1081b6c5b2673939c52fe859ec71d5b2c7fc65d274f70bf41c079a` |
| `src/legacy_guard.rs` | `bf0d6e991da58dab1da4bbc458f424c263b6122886e81d773ff671e7453ff2b6` |
| `scripts/package_crewdesk.ps1` | `580ac64821eeee724c775a475ffd675cc3a7573dbf2ad27c84393b769f0c8ed6` |
| `scripts/swap-release-20261109-hub.ps1` | `422673748c760c7460554d6e92db4cc6418f82f943231788aa0eed85cc5b3a45` |
| `installer/crewdesk/crewdesk.iss` | `a006c0733e676144156597de252b1e91ab7c676a5e0ad75d89949608ad7096f1` |
| `docs/crewdesk-hub.md` | `340dfb34f33ea5ce2e15a148a17b28f5969a7548ff479ba9594ef12bf8dbfa9a` |

Human/Agent: CLI alias/version source and execution PASS; complete installed workflow NOT_RUN. Control: PASS within this review; swap/firewall/installer remain explicit human-controlled operations.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; docs/team/r11-hub-titlebar/brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: F rename, alias resolution, packaging and current docs; r11-hub-titlebar-F-review
Files Modified: docs/team/r11-hub-titlebar/review-codex-F.md; ignored target/r11-codex/review-f scratch only
Tests Executed: Actual resolver source test 1/1; real hub/alias version+stderr comparison; PS parser 2/2; 57 relative links; four staged binary hashes; protected diff/whitespace checks
Verification Results: PASS scoped F source and checks; BLOCKED complete package dry-run; NOT_RUN independent daemon equivalence/GUI/installer/hosted CI
Unresolved Issues: Lead-owned 0.7.0 version bump; authorized matching ConPTY runtime inputs and real package dry-run
Handoff Notes: No confirmed F source defect. Next owner main/lead completes the two release conditions; no additional full review needed absent material behavior changes. No Git mutation or live service action performed.
```

APPROVE WITH FIXES
