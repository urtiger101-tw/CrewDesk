# E independent review

- task_id / actor_instance / next owner: `r11-hub-titlebar-E-review` / `/root/independent_review` / `/root`, then lead.
- Base: `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; candidate is the actual uncommitted `D:/crewdesk` root, including the lead-approved shared hunks. This reviewer did not author E or those hunks.
- Write scope: this report and ignored `target/r11-codex/review-e/` scratch. Budget: one E pass and affected verification; no production edit, Git mutation, live-daemon connection/restart, account login, external model or paid use.
- Inputs: `brief-codex.md`, `spec-hub.md`, `lead-codex.md`, `report-codex-E.md`, `report-codex-shared-integration.md`, actual root source/diff and actual root test logs. Earlier ignored-candidate checks are not treated as root evidence.
- Acceptance: profile schema/quoting, source ownership, env provenance, remote redaction, creation/ordinary split, name-only snapshots, restore/re-resolution/missing-name fallback, None wire/title compatibility. D's UI/client wiring and B's titlebar remain separately reviewed.

## Findings and disposition

No confirmed E production correctness or secret-persistence defect was found. No earlier E review finding exists. Author/main corrected initial test-fixture setup/envelope assumptions before the final root runtime pass; this report uses the passing actual-root candidate and does not promote earlier failed candidate evidence.

The final `SplitRequest` argument bundle was inspected at its dispatch and destructure: it forwards the same pane/direction/ratio/cwd/focus/command/profile values without changing split resolution behavior.

## Reviewed behavior

| Acceptance | Result / evidence |
| --- | --- |
| Schema and shell literals | PASS. Names are bounded ASCII identifiers; command/args/env/cwd validation follows the specified boundaries, including reserved variables, case-insensitive duplicate env keys and Windows USERPROFILE rejection. PowerShell doubles single quotes and uses the call operator; Posix uses literal single-quote escaping. `--command` conflicts with `--profile`. |
| Source ownership and hot load | PASS. Config profiles are read-only to the CLI; managed edits use the existing stable file lock and atomic/private writer. Same-name config/managed entries fail explicitly. Managed profiles are reread on each resolution. Unknown profile errors expose names, not env values. |
| Runtime/persistence provenance | PASS. `Launch.env` and `Session.env` contain explicit overrides; `Launch.profile_env` is transient. Profile panes replace stored `Pane.env` with explicit pane overrides. Runtime order is profile defaults → workspace explicit → pane explicit, using Windows case-aware merging. There is no value-equality heuristic to infer provenance. |
| Workspace/tab/pane creation | PASS. Server resolves names; client wire sends names only. Explicit cwd wins, then profile cwd, then workspace/parent cwd. A profile workspace's first pane does not persist its resolved defaults. Ordinary splits inherit the profile name/explicit values and reread defaults, but do not automatically rerun the parent's agent. |
| Snapshot and restoration | PASS. Optional profile name defaults/omits None; decoder validates the name without requiring a live profile. Capture stores name and explicit overrides, not resolved profile env. Restore resolves current env, preserves existing restored-shell behavior, and labels missing profiles while starting an ordinary shell. Ordinary split of a missing inherited profile remains possible; an explicitly requested unknown profile fails. |
| Redaction and remote boundary | PASS. Profile/loaded Debug omits env values; resolved/launch secret-bearing types have no blanket Debug. Managed/config parse errors do not echo source lines. Local list emits env keys; remote ProfileList emits only name/description/command. Remote add/remove are rejected. |
| Compatibility | PASS. Actual unit check asserts exact old GridAction JSON bytes when profile=None and round-trips missing fields. Title None remains unchanged. Existing snapshot decode/tree round trips also pass independently. This is the specified GridAction byte guarantee, not a claim that every API JSON schema is byte-identical. |

## Independent evidence

Windows x86_64, Rust 1.96.1; actual cwd `D:/crewdesk`. Copied the already-built actual-root headless test executable to the ignored review directory, avoiding main's Cargo lock/build output. For profile filters, inherited `CREW*` values were removed; HOME/APPDATA/LOCALAPPDATA/temp/home/socket were private, with the real built package directory supplied through `CREWDESK_TEST_PACKAGE_BIN`.

| Status | Check | Exit / result |
| --- | --- | --- |
| PASS (independent) | `target/r11-codex/review-e/profile-tests.exe profile --nocapture` | 0; 12 selected tests, including profile schema/quoting/resolve/hot-load/redaction, API/workspace profile parsing, GridAction None bytes, title None, and two existing profile-named boundary/config tests. `review-e/profile-tests.log`. |
| PASS (independent) | Exact `persist::tests::json_roundtrip_of_three_pane_tree` | 0; 1 passed. |
| PASS (independent) | Exact `persist::tests::pane_auto_focus_optout_roundtrips_and_old_snapshots_default_enabled` | 0; 1 passed. |
| PASS (independent) | Exact `persist::tests::decode_accepts_valid_snapshot_bytes` | 0; 1 passed. These pure snapshot checks use the copied actual-root executable, not a modeled DTO. |
| PASS (inspected actual-root logs) | `root-lib-profile.log`, `root-lib-workspace__tests.log`, `root-lib-api__cli__tests.log`, `root-lib-remote__.log` | Main crate counts 12 / 15 / 40 / 12 respectively. Secondary sessions crate's zero filtered tests are not counted. |
| PASS (inspected actual-root runtime log) | `target/r11-codex/root-profiles-final.log` | Exit 0; 2 passed, 0 failed, 0 ignored, 3.82 s. Actual CLI CRUD/config ownership/redaction and private daemon/PTY workspace/tab/split/title/snapshot/fresh-env restore/missing-profile fallback. |
| PASS (tester tool output + inspected current stages) | Final two-hub native `lan_loopback` | Tester observed exit 0, 6/6 in 12.36 s; stdout summary is retained in `report-codex-loopback.md`, while `root-lan-loopback.log` stores stderr/stages. Current stages confirm distinct cx1/cx2 CODEX_HOME values, profile titles and redacted lists across the real LAN transport. A prior attempt used a fixture shell already containing -Command and was correctly rejected; the fixture was corrected to plain interactive PowerShell with no E production change. |
| NOT_RUN by reviewer | Whole-project default build/clippy, full runtime suite repetition, native GUI, Armbian/Linux/aarch64, real Codex/agy account login/isolation, hosted CI | Main retains final whole-project gates. No real multi-account support claim follows from profile env configuration. |

## Odin call log

All calls used registered read-only project `crewdesk`; LSP diagnostics are not compiler/build proof.

| Call | Result |
| --- | --- |
| `project_analysis` (shared D/E startup) | Live project/configuration analysis returned; Rust backend configured; build/tests not run by this tool. Trace `0a27e489-1eb0-4449-b321-9b4696068dce`. |
| `find_symbol`, `src/profile.rs`, query `resolve` | Actual LSP `resolve` and `resolve_loaded` definitions returned. |
| `find_referencing_symbols`, profile `resolve` | Successful reference query; trace `d4cfb59e-08d7-40bb-8b93-20fb2d5f42b3`; later hierarchy supplies the concrete caller map below. |
| `get_diagnostics_for_file`, profile | Current; 0 diagnostics, clean-build proof false. |
| `find_referencing_symbols`, profile `resolve_loaded` | `resolve` and four focused resolver-test calls returned. |
| `call_hierarchy`, profile zero-based 276:15 incoming | API split, workspace handler, restore builder and desktop action callers returned. Index completeness not proven; ordinary split's shared-server call was also traced statically. |
| `get_diagnostics_for_file`, persist/mod | 0 errors/warnings/diagnostics. |
| `get_diagnostics_for_file`, server.rs | 0 errors/warnings/diagnostics. |

Reviewed source hashes (SHA256):

```text
3679e7b89782780ef924411d51d1e10e28cb4b6b7dbe1e455efae53d257c7e92  src/profile.rs
d6b312d64503c16d4ca7e268810ecec5af484e7450bc053f49527a36ffd4f9de  src/profile/cli.rs
b100254f8dc7b0e0756bb6ea69dfa421cb603ac69a3508c38495ce3e210b83d6  src/config.rs
a0f4b80a4697364a106ab1b8e3674e766a0ebb0046d8cbae5d565c3af0b9aad1  src/workspace.rs
46e74a1b58cd4d11ab355c04502a09ae9d6c8edf3ace8af00e8b8038b8fbb851  src/api/pane/layout.rs
37a37e94ad2ee41444ad2af94b65d59bd695a512b5d33b1eebe0d9af8ac69be4  src/server.rs
2315e002eef47fc9d3b6c263ce2c7f2748f31795abb22ee5c96fb0283aff1ff8  src/server/model.rs
79769d07abd8124e46b133b27965e1b8fb55b7c5c90a9c4181febfd0c85b08c2  src/server/desktop.rs
1d2f5785e2ae4915679fdeee8a9e89a04abd04b06184aac2180a844477763aca  src/persist/mod.rs
f20f273f0831f5703037d4492767e79a079e63468fb8854f0656d0028c4a497f  src/persist/snapshot.rs
8cbff456c1478f2d855525130914d45c5b51367b4874cef67e7f3e1aafd53426  src/metadata/display.rs
8487a84d801ed8563f8ede4ca30655d4d04242d49fe060e3ad91a4dc1782de39  src/desktop_protocol.rs
c8207a8cae7fea498aef02aa4bdbd99dda519631cd17cab194ce46a0dc75ebdb  tests/profiles.rs
c4ea1f55be651651cb8889a2a11980717e9c8676c8ac80ec88450d2ecb0417d2  target/r11-codex/review-e/profile-tests.exe
```

Human/Agent: scoped profile CLI and private PTY workflow PASS; native GUI/account acceptance NOT_RUN. Control: PASS; credentials stay on the chosen hub, and no unrelated desktop control or live service was changed by the review.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; brief-codex.md; spec-hub.md; lead-codex.md
Assigned Task: E profile behavior plus approved root shared integration
Files Modified: docs/team/r11-hub-titlebar/review-codex-E.md; ignored review-e scratch only
Tests Executed: Independent actual-root profile filter 12/12 and snapshot checks 3/3; inspected root unit 12/15/40/12 and profiles integration 2/2 logs
Verification Results: PASS scoped E source/behavior/compatibility review; NOT_RUN reviewer whole-project/default GUI/other-platform/account/hosted-CI checks
Unresolved Issues: No open E correctness finding; global delivery and actual account/GUI acceptance remain separate
Handoff Notes: Actual integrated root reviewed, not earlier ignored copy. Next owner main/lead; no production edits, Git mutation, live-daemon action or external model use.
```

APPROVE
