# herdr / t3code alignment, round 2: rules for every stream

Supervisor: Claude Code (owner's main pane). Implementers: GPT-6.2 Astra (`gpt-6.2-astra`,
reasoning `high`) through `codex exec`, one per stream, each in its own git worktree.

Upstream pins for this round:

- herdr `master` @ `47171967` (24 commits after the 0.9.5 pin `143bf5fd` in `docs/herdr-parity.md`).
- t3code `main` @ 2026-12-10 nightly (`v0.1.16-nightly.20261210.6004`).

Reference diffs are in `F:/crewdesk-ws/upstream/`. Read them for **behavior only**. Do not copy
upstream source text into CrewDesk; implement independently in CrewDesk's own style.

## Hard rules

1. Edit only the files your brief lists as owned (plus new test files next to them that the brief
   allows). If you need another file, do not edit it: describe the exact change under
   `Unresolved Issues` / `Handoff Notes` in your report.
2. No git state changes: no `git add`, commit, stash, checkout, switch, reset, restore, clean,
   rebase, push. Read-only git (`status`, `diff`, `log`, `show`) is fine.
3. Never talk to the owner's live CrewDesk hub. Run cargo **only** through the isolated wrapper:

   ```text
   "C:\Program Files\Git\bin\bash.exe" F:/crewdesk-ws/crewdesk-cargo.sh <cargo args>
   ```

   from your worktree root. It strips `CREWDESK_*`/`CREW_*`, uses a private HOME/APPDATA/state,
   the `1.96.1-x86_64-pc-windows-msvc` toolchain and your worktree's own `target/`.
   Do not run `scripts/*smoke.py`, `crewdesk-hub`, or `crewdesk` binaries directly.
4. No new crate dependencies. No network access beyond what cargo needs from its cache.
5. Do not weaken or delete existing tests to make them pass.
6. Keep changes minimal and in the existing code style; comments explain *why*, briefly.
   User-facing docs are plain English, short sentences.

## Required checks (run all, paste exact commands and the final lines of output)

```text
bash-wrapper fmt --all --check
bash-wrapper clippy --locked --workspace --all-targets -- -D warnings
bash-wrapper test --locked -p <package> <filters for the code you touched>
```

Run the targeted tests for every module you changed. A check you could not run is `NOT_RUN`
with the reason, never a pass. Known environmental baseline failures: the 3 tests in
`tests/plugin_pane_path.rs`.

## Report

Write your report to the path your brief names. Lead with the verdict (DONE / PARTIAL / NO_CHANGE
with evidence), then what changed and why, then this block, unchanged:

```text
Agent Role: Implementer
Instruction File: <brief path>
Assigned Task:
Files Modified:
Tests Executed:
Verification Results:
Unresolved Issues:
Handoff Notes:
```
