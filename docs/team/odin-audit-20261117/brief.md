# Odin audit & refactor — 2026-11-17

## Goal
Find hidden (latent) bugs in CrewDesk, then fix the confirmed ones and make low-risk
optimisations/refactors. Owner request: "使用 odin 重構 crewdesk, 優化改善, 找出隱性錯誤".

Team: Claude Code (Opus 5.5) supervisor; Fable 5.2 adviser (triage, fix design, final review);
Opus / Sonnet / Haiku 5.5 auditors and implementers.

## Read first
- `AGENTS_bak.md` (root rules; the owner has temporarily moved `AGENTS.md` there — do NOT touch either file)
- your role file under `agents/<role>/AGENTS.md`
- `docs/principles.md`

## Odin (code intelligence, rust-analyzer backed)
Odin is not attached as MCP in this session; use its CLI (same engine) through the wrapper:

    bash C:/Users/steven/AppData/Local/Temp/claude/5407c014361dc4c1/a76c06d2-e573-4105-a01b-4d9dd84b322e/scratchpad/odin.sh <tool> '<json args>'      # project is filled in automatically

Useful tools: `project_analysis` `{}`, `get_symbols_overview` `{"relative_path":"src/x.rs"}`,
`find_symbol` `{"query":"name"}` (add `"include_body":true`, `"relative_path"`),
`find_referencing_symbols` `{"relative_path":"src/x.rs","name_path":"Type/method"}`,
`call_hierarchy`, `get_diagnostics_for_file` `{"relative_path":"src/x.rs"}`, `search_for_pattern`,
`hover`, `find_implementations`. Schema of any tool: `get_schemas '{"tool":"find_symbol"}'`.
List the Odin calls you made (tool + short result) in your report. If Odin errors, say so; never
present inference as an Odin result. Do NOT use Odin write tools (transaction_*, replace_*, rename_symbol…)
— edit files with the normal Edit tool.

## Hard rules (all agents)
- Shared working tree. No git add/commit/stash/checkout/switch/reset/rebase/clean/restore.
- Never edit `AGENTS.md`, `AGENTS_bak.md`, `scripts/cleanup-d-drive-20261108.ps1`, `vendor/**`, `notices/**`, `installer/**`.
- Keep public API, serde/IPC wire names, config keys and CLI flags stable.
- Do not weaken tests. Do not claim a guarantee you did not test.
- Toolchain: `cargo +1.96.1-x86_64-pc-windows-msvc ...` (shared `target/`; cargo will serialize on the lock — that's fine).
  Plain full `cargo test` fails ~35 tests on missing environment; use filtered runs.

## Auditor report format (`docs/team/odin-audit-20261117/findings-<area>.md`)
For each finding: ID (`<AREA>-n`), severity (P0 crash/data loss/security, P1 wrong behaviour,
P2 edge case/robustness, P3 perf/cleanup), `file:line`, the defect in one sentence, a concrete
failure scenario (inputs/state → wrong result), evidence (code quote, Odin call, or a test you ran),
verified|inferred, and a suggested minimal fix. Then a short section of refactor/optimisation
opportunities (only ones with clear payoff). Precision over volume: no style nits, no speculative
"might be" without a scenario.
