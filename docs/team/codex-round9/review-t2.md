# T2 independent review

**Disposition: APPROVE for scoped source review.** Root reproduced a native CF_DIBV5 image save failure on a canonical Windows path after round 1; round 2 verified its fix, as detailed below. PowerShell path interpolation was reproduced, reported and fixed on the final candidate. This is a code-review approval; the live six-case GUI/PTY acceptance and full CI are owned by root and are not claimed here. The reviewer authored none of the candidate.

Task `codex-round9/T2`, actor `/root/reviewer`; base and HEAD `286d4fc1f6b40698e89039bbc5dbc9859fcf2ea9`; candidate is uncommitted, so source hashes identify it: `src/clipboard.rs` `3a069ea5d27b2180740eabbe01208058178c1b1a32d0d362fe0a99b39fbc6181`, `src/desktop_acme/app.rs` `59b81b6113c7bfaad6525811de97cfc282d534f6a0ab6a871fa1ee99d59c3497`, `src/desktop_acme/host.rs` `a5ff965c8eb38e9c7d4c34f40dd02d97245d7f55407ded665fc4f7ea593d10ca`. Final hashes checked again after the reproduction. Scope: delta against `target/round9-baseline/src__clipboard.rs`, `src__desktop_acme__app.rs`, `src__desktop_acme__host.rs`, plus relevant callers; report only and ignored `target/round9-review-*` scratch. Dependency: frozen T2 candidate; no paid service or model.

| Item | Disposition / evidence |
|---|---|
| PowerShell quoted path containing `$`, backtick, apostrophe | **FIXED**, previously verified. Old `paths_ready` generated double quotes without escaping; `$price='wrong'; $text='"C:/copied files/$price.png"'; & ([scriptblock]::Create($text))` produced `C:/copied files/wrong.png` (PowerShell exit 0). Final candidate uses single-quoted literals when `$` or backtick occurs and doubles apostrophes; PowerShell independently evaluated `'C:/copied files/$price`one''s.png'` as the exact original path (exit 0). Actual App regression passed separately below. This is Windows PowerShell evidence, not a claim that one quoting form suits every shell or agent parser. |
| CF_HDROP Unicode, ANSI, multi-file | **PASS** for actual decoder unit tests: two passed, including malformed input rejection. Source trace shows file paths take precedence, joined and passed to original stored `GridTarget`; actual Explorer/PTY use NOT_RUN independently. |
| CF_DIBV5 | **PARTIAL**: source read traces native bounded clipboard copy to DIB→BMP header and System.Drawing PNG conversion. An independent 1×1 BI_BITFIELDS BMP with alpha 128 passed through the same `Image.FromStream`/PNG API and read back alpha 128, red 255 (exit 0). This exercises the conversion API with an independent fixture, not the production clipboard read or all DIBV5 variants; native V5-only clipboard GUI test NOT_RUN by reviewer. |
| Empty/unreadable clipboard | **Source inspected**: text empty returns notice; error sets notice; no live empty clipboard test performed. |
| Text, IME, original target, raw Ctrl+V | **Source inspected**: normal text route and IME handling remain; successful asynchronous path result uses captured target. No raw `0x16`/`\x16` literal in the three scoped files (`rg` no matches); no universal dynamic guarantee claimed. Actual text/IME GUI and clipboard-race interactions NOT_RUN. |
| Prior T1 geometry overlap | **N/A** to T2 delta; T1 independently approved in `docs/team/codex-round9/review-t1.md`; no unrequested geometry rereview. |

## Independent commands and boundaries

- With inherited `CREW*` removed and `CREWDESK_SOCKET=crewdesk-round9-review-t2.sock`, `CREWDESK_HOME=D:\CrewDesk\target\round9-review-t2-home`, `CREWDESK_TEST_PACKAGE_BIN=D:\CrewDesk\target\debug`: `cargo +1.96.1 test --locked --lib dropfiles_ --target-dir target/round9-review-cargo`: **exit 0, 2 passed, 0 failed**. The sessions crate ran zero tests and is not counted as coverage.
- Same environment: `cargo +1.96.1 test --locked --lib dollar_and_backtick_in_file_paths_are_powershell_literals --target-dir target/round9-review-cargo`: **exit 0, 1 passed, 0 failed**. Separate actual PowerShell parsing result is above.
- Independent BMP fixture and decoded PNG were written only under `target/round9-review-t2-alpha.*`; Python/PowerShell command exit 0. No desktop clipboard was touched by reviewer.
- `git diff --no-index` per baseline file exited 1 because files differ, as expected. Initial guessed baseline filenames were absent (exit 1); actual names discovered and compared. `git rev-parse HEAD` and final hashes exit 0.
- Author-reported focused tests, formatting, clippy, and root's live GUI matrix are not substituted for independent evidence. The full isolated suite, hosted CI, native clipboard and GUI/PTY matrix were **NOT_RUN** by reviewer. No production source, release process, desktop clipboard or Git state changed. Root runs the actual isolated GUI matrix.

## Round 2: actual canonical-path failure and fix

Root observed an actual V5-only native clipboard read failing with `Image.Save` / unsupported path in `evidence/t2-v5-native-smoke.log` (exit 101); the first candidate clipboard SHA was `4929f6a230048e0fb0e05b1b418d7d25acd8727c7f714189cff778b8d7bdf493`. Independently, I called the same System.Drawing `Image.Save` on a local 1×1 BMP with a `\\?\D:\...` destination: the PowerShell child exited 1 with unsupported path and produced no file. No desktop clipboard was changed.

The frozen replacement `3a069ea5d27b2180740eabbe01208058178c1b1a32d0d362fe0a99b39fbc6181` encodes to a memory stream and transfers PNG bytes over stdout; Rust writes the original canonical path. With inherited `CREW*` cleared and the review-only socket/home/package environment described above, `cargo +1.96.1 test --locked --lib windows_decoder_saves_to_canonical_brand_clipboard_path --target-dir target/round9-review-cargo` returned **exit 0; 1 passed**. Independently opened the output under the review home using Pillow: path length 372, 2×2, top pixel `(255,0,0,255)` and bottom `(0,255,0,255)`; exit 0. This exercises the actual candidate decoder and canonical Rust write. Root separately reran the live V5-only smoke, `evidence/t2-v5-native-smoke-fixed.log`, **1 passed**, with a saved canonical path; this is root's evidence, not a reviewer-operated clipboard test.

Root's App error display adjustment flattens multiline decoder errors for the status line. Under the same isolated environment, `cargo +1.96.1 test --locked --lib saved_image_pastes_a_quoted_path_and_right_click_pastes --target-dir target/round9-review-cargo` returned **exit 0; 1 passed**, covering the error string. Root reports browser/Explorer cases passed, V5 GUI two-pane readback ongoing, and Snipping Tool failed at the OS level: its two requested matrix cases remain **BLOCKED**, not PASS. The independent full GUI and CI remain NOT_RUN.

## Odin calls

All calls used `project=crewdesk`: `project_analysis(max_evidence=1,sample_files=1)` returned correct root and configured Rust backend (structure only); `find_symbol(clipboard.rs,read_paths,include_body)` returned candidate source; `find_referencing_symbols(clipboard.rs,read_paths)` found `Host::read_clipboard_paths`; `find_symbol(app.rs,paths_ready,include_body)` found pre-fix implementation. Outgoing `call_hierarchy(clipboard.rs,read_paths)` returned **BACKEND_ERROR: External path is not authorized**; bounded source reading supplied the missing path. `get_diagnostics_for_file(clipboard.rs)` reported 0 errors/0 warnings and two inactive non-Windows cfg hints; host reported zero findings; app initially zero and final version 8 zero, matching final hash. Round 2 `get_diagnostics_for_file(clipboard.rs)` returned current version 9 at SHA `3a069ea5d27b2180740eabbe01208058178c1b1a32d0d362fe0a99b39fbc6181`, 0 errors and warnings, with two inactive non-Windows cfg hints. Diagnostics explicitly do not prove a clean build or complete index. No Odin write or configuration change.

Human: code-level path handling and notice reviewed, actual end-to-end user operation pending root's GUI matrix. Agent: successful path return retains captured target; live agent paste pending. Control: raw Ctrl+V owner decision remains unimplemented, no external operations performed by reviewer.

Agent Role: Independent reviewer (`/root/reviewer`)
Instruction File: `AGENTS.md`; `agents/reviewer/AGENTS.md`; package `agents/roles/independent_reviewer.agent.md`; `docs/team/codex-round9/brief.md`
Assigned Task: T2 clipboard and GUI integration independent review
Files Modified: `docs/team/codex-round9/review-t2.md`; scratch only in `target/round9-review-*`
Tests Executed: two DROPFILES tests, one App quoting regression, PowerShell interpolation before/after, independent DIBV5-compatible image conversion fixture
Verification Results: 5 independently executed tests passed, 0 failed; PowerShell quoting and canonical-save reproductions fixed; no confirmed unresolved scoped finding
Unresolved Issues: native V5 GUI two-pane readback pending root; Snipping Tool two cases BLOCKED by OS; GUI/PTY, IME and full isolated CI NOT_RUN independently; cross-shell quote semantics not established
Handoff Notes: `/root` owns live matrix and final CI; candidate identified by hashes above; no author self-approval


APPROVE
