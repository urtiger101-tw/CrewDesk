# T3 phase 2 independent review

**Disposition: APPROVE** for scoped source review; no confirmed blocking finding. This does not claim owner visual acceptance, end-to-end GUI operation or final CI. Reviewer authored none of the production candidate.

Task `codex-round9/T3-phase2`; actor `/root/reviewer`; base and HEAD `286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`; shared uncommitted candidate identified by final SHA-256:

| File under `src/desktop_acme` | SHA-256 |
|---|---|
| sidebar.rs | `5a49f106e78cfd532a1924ff5421a964e7c8369aa31b2a2bd49aa238f206d84e` |
| sidebar_tests.rs | `a391302f3ff89fceacad9e55aca31322598ff48767d3f8efe233ff3c549c06ee` |
| model.rs | `61ee801e24b16ee9938c54ec7c6de42a7bae2381e74c8162fed35c2602134a4e` |
| host.rs | `c93303d64c05d9fd46f5ffffa31966b86adb122d88e7ae70f69fc5069efba89a` |
| canvas.rs | `0cb6067d126e49742eb45bdd9cd78b4f48a540502f14ee4547fadd575284efec` |
| chrome.rs | `6e7bc360626b97833f23605bef1d55a7ecf3bd8cc328ed86e0ed6a0da2b60127` |
| chrome_tests.rs | `bb36e68e2bf692c4218fa8759bac2a8b45aa5161276524d66e4c8935ed27c58c` |

Scope: incremental diff against `target/round9-phase2-baseline/` and relevant model/paint/action/desktop capture paths; write only this report, ignored `target/round9-review-*` scratch. Dependency: independently approved phase 1, frozen phase 2; no external model, fee or mutation.

| Requirement | Disposition |
|---|---|
| Flat workspace rows and selected-only initially collapsed tree | **PASS scoped automated tests**: selection through existing `GuiAction::SwitchTab`, collapses and clipped hit routing covered; empty workspace reports no tab. |
| Done/Working/Idle with Blocked and Unknown, local elapsed | **PASS scoped tests** for grouping/selection, first observation, state change, absence and epoch reset. Source uses GUI `Instant`, not invented task timestamps; timer runs for Working only while sidebar visible, focused and not modal. Idle does not introduce new agent polling; existing caret timer is separate. |
| Recent collapse, separate scroll, pinned actions and clipping | **PASS scoped tests** including topmost center hits, partial/zero-height clipping and minimum-window footer bounds. Settings routes existing language/font/snap actions; Machines displays existing CLI instructions and performs no backend action. |
| Actual data coverage | `server/desktop.rs:752-760` captures active tab's panes, or only active pane when zoomed; `desktop_backend.rs:352-368` creates AgentRows from those layouts. Hence this list is limited to visible panes and cannot represent all workspace agents. Final source now labels it visible/observed and calls rows lacking agent metadata Terminal/終端機. Earlier 1280 screenshot showed PowerShell as Agent, which was a nonblocking wording issue; author corrected the two labels. |
| Prior phase 1 and T2 | **N/A** to this incremental review; not rereviewed. No new dependency/protocol/daemon change in scoped diff. Prior clipboard path handling remains in host. |

## Independent evidence

After clearing inherited `CREW*`, with `CREWDESK_SOCKET=crewdesk-round9-review-t3.sock`, `CREWDESK_HOME=D:\CrewDesk\target\round9-review-t3-home`, `CREWDESK_TEST_PACKAGE_BIN=D:\CrewDesk\target\debug`, all on `cargo +1.96.1 test --locked --lib ... --target-dir target/round9-review-cargo`:

- Filter `desktop_acme::sidebar::tests`: **exit 0, 18 passed**; filter `desktop_acme::host::tests`: **exit 0, 7 passed**. Includes real Canvas scene/hit and Host routing tests. Sessions crate selected zero tests and is not counted.
- Filters `settings_dialog_routes_existing_typed_actions_and_fits_smallest_window` and `machines_dialog_gives_existing_cli_workflow_without_executing_it`: each **exit 0, 1 passed**. Total independently run: **27 passed, 0 failed**.
- These tests ran against `sidebar.rs` SHA `9ad9aeace8f98bb121db9bb1565e6cf1839ecd4f7557977455c73437f17ba009`; author then made only the two bounded label changes and rustfmt to final SHA above. I checked that source change and final diagnostics; did not repeat tests for text-only changes. Author separately reports final 18 sidebar tests and fmt exit 0; not substituted for independent run.
- Independently viewed root's actual `phase2-after-1280x800.png` (SHA `7620ec6c0cd6011c9fbd087f5138d985c7d97d98a8f836eaf3e65897cbd3beca`) from the pre-wording candidate: workspace rows, agent labels, footer and visible glyphs rendered without apparent tofu. This picture does not verify the later label revision or actual clicking. Root owns further real GUI checks and 1920 capture.
- Author reports 177 desktop tests, fmt, workspace clippy exit 0 for pre-wording candidate; not claimed as independently run. Full isolated suite, remote CI, owner acceptance, real click/IME/selection and post-wording GUI: **NOT_RUN by reviewer**. No clipboard, daemon or release process operated.

## Odin record

All calls used `project=crewdesk`: `project_analysis(max_evidence=1,sample_files=1)` identified correct root; `find_symbol(host.rs,chrome_model)` found production projection; `find_referencing_symbols(sidebar.rs,sidebar)` returned production `Host::paint` and tests; incoming `call_hierarchy(host.rs,line 227,char 7)` returned `paint` and projection tests, with index completeness not proven. `get_diagnostics_for_file(host.rs)` returned current SHA `c93303...ba89a`, zero findings; `get_diagnostics_for_file(sidebar.rs)` returned zero findings at original candidate SHA and again current version 17 at final SHA `5a49f1...06d84e`. These diagnostics report `clean_build_proven=false`; they do not replace build/CI. No Odin mutations or configuration changes.

Human: code-level actions and one real capture checked, final human interaction and owner screenshot review pending. Agent: typed actions and projection are independently tested; live agent interaction NOT_RUN. Control: review-only production boundary observed; Machines does not connect or save.

Agent Role: Independent reviewer (`/root/reviewer`)
Instruction File: `AGENTS.md`; `agents/reviewer/AGENTS.md`; `docs/team/codex-round9/t3-phase2-implementation.md`; `docs/team/ui-refresh/plan.md`
Assigned Task: T3 phase 2 sidebar, action, timing and clipping independent review
Files Modified: `docs/team/codex-round9/review-t3-phase2.md`; test build under ignored `target/round9-review-cargo`
Tests Executed: 18 sidebar, 7 Host and 2 dialog tests; one pre-wording screenshot inspected
Verification Results: 27 passed, 0 failed before text-only update; final source inspected and Odin clean; no confirmed blocking finding
Unresolved Issues: final GUI interactions, post-wording captures, full isolated CI, remote CI and owner visual acceptance NOT_RUN by reviewer; displayed agents limited to captured visible panes
Handoff Notes: Next owner `/root`; candidate seven-file hashes above; return leased files for phase 3 after acceptance

APPROVE
