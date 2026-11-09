# Round 10 independent routing review

**Disposition: APPROVE for scoped code review.** Two confirmed issues found in provisional candidates were fixed and rechecked. Root owns final GUI matrix and isolated full-suite acceptance; this review verdict is not a claim that all acceptance is complete. Reviewer authored no production source and did not operate the clipboard, GUI, PTYs, Git or a model.

Task `codex-round10`; actor `/root/reviewer`; base SHA `e89cdf46c4dc22b106a9e8a57044ea7a3b7efd84` as supplied in `evidence/base-sha.txt`; independent Git SHA verification NOT_RUN under task prohibition. Candidate is uncommitted and identified by SHA-256:

| File | SHA-256 |
|---|---|
| `src/clipboard.rs` | `46e4130f18cc347542297d570da1cfb594993edb2ffe261463c0f9b31d87a9cc` |
| `src/desktop_acme/app.rs` | `67a82703251083749a20a4fd4a27ce5076653c1efecf0e4208a5525d8a13574f` |
| `src/desktop_acme/host.rs` | `d445d8d167beb98b9c19a68cbf6d9fca3ad5acd59db6703162a3e12c89aef8cd` |
| `src/desktop_acme/mod.rs` | `97afe325f1e074bea3104cde32677c4324d379c892f12e3f93e2afcd236a31f6` |
| `src/desktop_acme/paste.rs` | `93590b113dd44edf0e431de8a459e0fdbde0814a3fd2fb0d3e912b54e02ff9f1` |
| `src/desktop_acme/prefs.rs` | `864a7d838789d9c7bd7f44541ee4adc10b2166a9a42bdd1c87b022b8567b01a8` |
| `src/agent_detection.rs` | `2d6d3ed7f20fc30519490138ef9b4066e15f34aac17ee9be1b03aa0c7f508f53` |
| `src/desktop_backend.rs` | `fbbe7b115b81e041ed31b20b8d325b6c7226a8a336ba52d71ec5fa18af96d7ca` |

Scope: round-10 diffs against `target/round10-baseline/src__...` and new `paste.rs`; relevant existing desktop/API paths; write only this report, scratch only under `target/round10-review-*`. No wire/schema or dependency additions were found in the assigned source diff. `FederationSnapshot` is an existing API request; its existing `client::request` connects with `start=false` for this request.

## Findings and disposition

| Finding | Disposition and evidence |
|---|---|
| **Canonical identity vs display alias**, provisional app routed from `PaneMeta.agent` | **FIXED.** Existing `server/desktop.rs:777-803` constructs `PaneMeta.agent` from customizable `presentation.display_agent` or reported name before canonical kind. A Claude pane displayed as `Alice` therefore took Path; a shell named `codex` could incorrectly take raw Ctrl+V. Final candidate resolves the existing federation snapshot off-thread, validates daemon epoch and chooses canonical reported agent then detected agent, not display label. Independent four snapshot tests and two App alias/shell tests passed. Lookup failure explicitly falls back to Path with notice. |
| **Multiple resolved clipboard requests could overwrite a pending Path** | **FIXED.** Original `Host::wake` drained multiple `ClipboardResult::Agent` messages into one `paste_request` before dispatch: two Path results or Path followed by Raw could discard the first paste. Author's deterministic test reproduced failure (`evidence/queue-red.log`, exit 101); final wake dispatches after each resolved result. Independent actual Host regression passed for Path+Raw and Path+Path on separate original targets. Author's first full desktop run exposed a test race: the same wake can consume fast reader results; the final test waits for actions and preserves the original failure condition. |
| Raw bytes / text / file defaults / override | **PASS scoped tests**: profiles and kind × agent routing, override precedence, shell/unknown without verified key → Path, text → bracketed paste. Actual `GuiAction::Key` and `key_bytes` assertions cover Claude/Qwen Alt+V and Codex/agy/OpenCode/Copilot Ctrl+V; default CF_HDROP remains Path. Raw override applies only with a verified native key. |
| Round 9 clipboard canonical image save and earlier UI findings | **N/A** to this routing review; no wholesale rereview. The clipboard kind boundary now picks files before image and otherwise text; no image decoder rewrite in this round-10 diff. |

## Independent tests and live evidence boundary

Copied the already-built focused test binary `target/debug/deps/crew-9fc97fc008b0780f.exe` after root's `cargo +1.96.1 ... --locked` final focused build into `target/round10-review-tests.exe` (SHA-256 `e5e32c372d524b086359e96a1402a79a6785b0c96ec4f2be7572c51b403a5fef`). Cleared inherited `CREW*`, set review-only socket/home and package-bin path, and pointed TEMP/TMP into `target/round10-review-temp`. Invoked that binary with these filters (each exit 0):

- `desktop_acme::paste::tests`: 4 passed; `desktop_backend::tests::clipboard_agent`: 4 passed.
- Individual `desktop_acme::app::tests` filters `image_paste_uses_verified_agent_key_without_bracketed_text`, `a_shell_display_label_cannot_select_a_native_profile`, `failed_identity_lookup_uses_paths_and_explains_the_fallback`, `path_override_and_file_paste_keep_the_original_target_and_notice`, `text_keeps_bracketed_paste_even_with_a_native_override`: 5 passed.
- `desktop_acme::host::tests::resolved_agent_pastes_are_not_lost_in_one_wake`, `desktop_acme::prefs::tests::config_paste_overrides_survive_unrelated_preference_saves`, `agent_detection::tests::antigravity_has_its_own_detected_kind`: 3 passed. **Total 16 passed, 0 failed.** This is independent execution of the author's compiled binary, not a new independent Cargo build.

Root's `evidence/final-gates-fixed.json` records fmt/clippy/desktop exit 0 after a previous desktop test failure was corrected. Full isolated CI wrapper and remote CI were **NOT_RUN by reviewer**; consult root's final report for its own observed results.

Read root's captured native PTY evidence and viewed `shots/live-agy-attached.png`, `shots/live-claude-codex-settled.png`, `shots/live-codex-attached.png`: respectively show agy's media attachment and native-route notice, Claude's image markers in the aliased pane, and Codex `[Image #1]` with native-route notice. `evidence/live-codex-final-pty.txt` independently matches the captured Codex marker. These are **root-operated GUI evidence**, not reviewer-operated live tests; image bytes/content and final PowerShell/override matrix are not independently verified here. The earlier `agy-native-attachment.png` actually showed the Claude/Codex workspace; root was notified and preserved the mistaken capture separately. Root reports an initial Codex gesture issued before focus settled went to p1; it was not counted as a Codex success, and the subsequently focused capture/PTY read shows p2 attachment. No inference prompt was submitted by reviewer.

## Odin calls

All used `project=crewdesk`. `project_analysis(max_evidence=1,sample_files=1)` returned correct root, structure only. `find_symbol(desktop_backend.rs,clipboard_agent,include_body)` returned canonical parser and helper tests; `find_symbol(app.rs,paste_agent_ready)` found callback. `find_referencing_symbols(desktop_backend.rs,clipboard_agent)` returned zero locations, so no absence claim was made; incoming `call_hierarchy(desktop_backend.rs,line 245,char 15)` did find `Host::serve_clipboard`, with `index_complete_proven=false`. `get_diagnostics_for_file(desktop_backend.rs)` returned 0 errors/warnings and one inactive non-Windows cfg hint. An intermediate `host.rs` pull reported E0023/E0308 inconsistent with successfully built current code (cross-file stale LSP inference); later current version 29 at final host SHA returned zero findings. Final `app.rs` and `paste.rs` diagnostics likewise zero; `clean_build_proven=false` throughout. No Odin writes/config changes.

Human: root's captures show Claude/Codex/agy attachment markers; reviewer did not drive GUI and PowerShell/final matrix acceptance is owned by root. Agent: independent kind/routing, identity and queue tests pass. Control: no protocol change, no Git/release/clipboard operation by reviewer; unknown profiles fall back safely.

Agent Role: Independent reviewer (`/root/reviewer`)
Instruction File: `AGENTS.md`; `agents/reviewer/AGENTS.md`; `docs/team/codex-round10/brief.md`; `ownership.md`
Assigned Task: Round 10 clipboard kind/profile/override and canonical routing independent review
Files Modified: `docs/team/codex-round10/review-routing.md`; test executable and temp/home only under `target/round10-review-*`
Tests Executed: 16 focused tests from copied author-built binary; inspected PTY evidence and three root-operated screenshots; no GUI or inference action
Verification Results: 16 passed, 0 failed; canonical-identity and multi-result queue findings fixed on final hashes; final Odin app/host/paste diagnostics zero
Unresolved Issues: reviewer did not independently operate final GUI/PowerShell matrix or full isolated suite; root owns final acceptance and reports its results
Handoff Notes: next owner `/root`; code-review approval is scoped to the exact hashes above and does not independently certify all live acceptance

APPROVE
