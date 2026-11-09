# T3 phase 3 independent review

**Disposition: APPROVE** for scoped source review. One hover repaint defect and one concrete state-glyph contrast issue were reported to the author and fixed; no confirmed blocking finding remains. Live GUI acceptance and final CI remain separate. Reviewer did not author production source.

Task `codex-round9/T3-phase3`; actor `/root/reviewer`; base and HEAD `286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`; uncommitted candidate is identified by SHA-256:

| File under `src/desktop_acme` | Final SHA-256 |
|---|---|
| chrome.rs | `f7c28853908a0dfec7bdb4ff9d674163ba04e27282361e34ec79e36d51040d7c` |
| chrome_tests.rs | `47d5728b03fcaca1fe522d7608aacde852376ad9e8738d64e94a95e0cb3d5df1` |
| terminal.rs | `1c5dc476b4f4ea1fbee383a71e7761e21967e0152286e9fd993817c9072cf6d3` |
| canvas.rs | `979ae0cb3be29ad26477daa6779c36c251335c3c869dce086897544519015010` |
| theme.rs | `b4b47d34661c69a7e42391ff02ad52ad77b78a332fe51a893dfc2d2c56467089` |
| host.rs | `7d1e44fc8e061ffb994a7ec25bea40d2e4c7657e95f69dd669396d8aace39372` |

Scope: phase 3 diff against `target/round9-phase3-baseline/` (`chrome`, `chrome_tests`, `terminal`, `canvas`), new theme state glyph and authorized host timer/hit correction; report only, scratch `target/round9-review-*`. No paid model, protocol/daemon operation, Git mutation or release-process action.

| Finding / requirement | Disposition and evidence |
|---|---|
| State tooltip not repainted for movement within one pane header | **FIXED**. Initial `terminal::pane` registered one `FocusPane` hit for the entire header; `Host::pointer_moved` returned false when the topmost hit index did not change. Entering/leaving the state glyph from the same header with timers stopped could not repaint. The author reproduced a red Host regression (`evidence/t3-phase3-hover-red.log`, exit 101). Final `draw_header` adds a separate `FocusPane` hit only when the glyph is drawn; the independently executed Host test paints and checks both pointer transitions with background timer stopped. Final terminal tests confirm body and close hits remain correctly routed. |
| Unknown-state glyph visibility | **FIXED**. Pre-fix Unknown used border `#252a33` for a small `·` on inactive surface `#111419`: independent relative-luminance calculation gave **1.281:1**. Final glyph is `?` with muted foreground; independent dark/light contrast regression including Unknown passes >=4.5:1 on the tested surface. This is token evidence; no claim of a separate unknown-state native screenshot. |
| Working animation/timer | **PASS scoped Host test**: it runs with the sidebar hidden if a visible pane or current-workspace tab is Working, including idle zoomed pane with working aggregate tab; stops for idle/unfocused/modal. Existing caret timing remains separate. Visual animation cadence NOT_RUN independently. |
| Tabs, tool hit and pane geometry | **PASS scoped tests**: initial candidate tab-switch hit clears tool hits at 800/1280/1920; final terminal suite verifies hover, close, body insets, preedit and selection-related geometry. Tab glyph derives existing agent metadata; cwd absent from PaneMeta and correctly omitted. |
| Earlier phases | **N/A** to phase 3; no full rereview. |

## Independent checks

Cleared inherited `CREW*` and set `CREWDESK_SOCKET=crewdesk-round9-review-t3.sock`, `CREWDESK_HOME=D:\CrewDesk\target\round9-review-t3-home`, `CREWDESK_TEST_PACKAGE_BIN=D:\CrewDesk\target\debug`. Commands used `cargo +1.96.1 test --locked --lib <filter> --target-dir target/round9-review-cargo`:

- Initial frozen candidate: `state_hover_keeps_header_and_grid_input_targets_unchanged` and `agent_tab_chips_keep_their_switch_hit_clear_of_ghost_tools`: each **exit 0, 1 passed**. The former painted with a pointer directly and did not itself prove the Host repaint path, which is why the actual Host transition finding was reported.
- Final corrected candidate: `desktop_acme::host::tests` **exit 0, 8 passed**, including no-timer hover transition and timer cases; `desktop_acme::terminal::tests` **exit 0, 12 passed**, including hover/grid/close/preedit; `dark_and_light_chrome_text_keeps_aa_contrast` **exit 0, 1 passed**, including Unknown. Sessions crate selected zero tests and is not coverage.
- Viewed root's native `phase3-after-1280x800.png` captured before the hover and Unknown fixes: title chips, p1/p2, ghost toolbar and visible done-state glyphs render without obvious tofu. A 1920 after-image and corrected-candidate hover screenshot were not available to this reviewer at handoff; actual Windows 10 glyph coverage, real hover/click/IME, owner acceptance, full isolated suite and hosted CI are **NOT_RUN** by reviewer.
- Root reports `t3-phase3-fixed-gates.json`: fmt/clippy and 180 desktop tests exit 0. These are author evidence and not substituted for the independent checks above. Hashes re-read after fix.

## Odin calls and other bounded inspection

All used `project=crewdesk`: `project_analysis(max_evidence=1,sample_files=1)` returned correct root; `find_symbol(terminal.rs,draw_header)` found header; `find_referencing_symbols(theme.rs,state_glyph)` found header and tab consumers; `call_hierarchy(terminal.rs,incoming,line 190,char 3)` found `pane`, `index_complete_proven=false`. Diagnostics for initial terminal/chrome returned zero findings; final `get_diagnostics_for_file(host.rs)` and `(terminal.rs)` returned zero findings on matching final hashes with `clean_build_proven=false`. No Odin writes.

Also inspected `evidence/run-gates.ps1`, `gui-build-launch.ps1`, `gui-activate.ps1`: gates clear inherited CREW variables; GUI build targets `D:\CrewDesk-verify-target`, and launch helper checks the recorded PID executable against the two verify-target paths before stopping it. Activation identifies the test executable and checks foreground PID after taskbar action. Inspection alone is not proof of GUI behavior or process ownership beyond these checks; scripts were not run by reviewer.

Human: visible capture inspected, actual corrected hover and owner review pending. Agent: Host/terminal input routing tested headlessly; live operation NOT_RUN. Control: source read-only; no external action or release process change.

Agent Role: Independent reviewer (`/root/reviewer`)
Instruction File: `AGENTS.md`; `agents/reviewer/AGENTS.md`; `docs/team/codex-round9/brief.md`; `docs/team/ui-refresh/plan.md`
Assigned Task: T3 phase 3 independent titlebar, state tooltip and timer review
Files Modified: `docs/team/codex-round9/review-t3-phase3.md` only; test build under ignored `target/round9-review-cargo`
Tests Executed: initial two focused tests; final 8 Host, 12 terminal and 1 contrast tests; inspected one pre-fix native capture
Verification Results: all executed tests PASS; hover repaint and Unknown contrast findings resolved on final hashes; Odin final host/terminal zero findings
Unresolved Issues: corrected-candidate live hover, 1920 screenshot, Windows 10 glyphs, owner review and full isolated CI NOT_RUN independently
Handoff Notes: next owner `/root`; release phase 3 source review, proceed to phase 4 under its ownership

APPROVE
