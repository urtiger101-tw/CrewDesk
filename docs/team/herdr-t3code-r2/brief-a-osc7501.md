# Stream A: OSC 7501 program status (herdr 3e31b84e, 275f864a)

Read `common.md` in this folder first. Worktree: `F:/crewdesk-ws/a`.
Report: `F:/crewdesk-ws/a/docs/team/herdr-t3code-r2/report-a.md`.

## Goal

A program running in a pane can report its own agent status by writing OSC 7501, and CrewDesk
uses it for the pane's effective status. herdr shipped this on master (`3e31b84e`, see
`F:/crewdesk-ws/upstream/herdr-3e31b84e.diff` and `herdr-275f864a.diff`).

Wire format (match herdr's behavior):

- Report: `ESC ] 7501 ; key=value:key=value... (BEL | ESC \)`.
  - `state=` one of `working`, `blocked`, `idle`, `done`, `error`, or `clear`.
    `working` → Working, `blocked` → Blocked, `idle`/`done`/`error` → Idle. `clear` drops the
    program status (back to normal derivation). Any other state value: ignore the report.
  - `app=` optional agent label (max 32 bytes; map through the same agent-kind normalization
    detection uses if one exists, otherwise keep a sanitized lowercase label). Longer: ignore.
  - `kind=` (permission/question/auth) may be accepted and ignored for now.
  - `id=` non-empty means a child/sub-agent status: ignore the whole report (root only). Empty or
    absent `id` addresses the root.
  - Keys longer than 16 bytes, payload > ~4 KiB, or any ASCII control byte: ignore the report.
  - Unknown keys are ignored. Pairs without `=` are skipped.
- Query: `ESC ] 7501 ; ? (BEL | ESC \)`. CrewDesk replies by writing to the pane's input
  `ESC ] 7501 ; ? : states=idle,working,done,blocked,error : kinds=permission,question,auth`
  (no spaces) terminated with the same terminator the query used (BEL or `ESC \`).
  Reply in output order: the reply is written to the PTY input after the bytes that contained
  the query were processed.

Note: vt100 splits OSC text on `;`, so the payload arrives as `[b"7501", payload...]`; rejoin the
remaining params with `;` before parsing.

## Precedence (herdr 275f864a "reporting agents own their pane identity and status")

1. An explicit `pane report-agent` report (`Pane.agent`) always wins over OSC 7501 for state and
   agent label. While an explicit report exists, OSC 7501 is recorded but does not change status.
2. OSC 7501 program status beats process detection (`detected_agent`) and the busy / prompt-hint
   heuristics in `derive_status`. `blocked` from OSC 7501 must be reported as Blocked even when
   output is quiet; `working` as Working even when output is quiet.
3. Program status is cleared when the pane's root process exits / the pane is respawned, on
   `state=clear`, and is **not** persisted across server restarts.
4. Program status is not an agent instance: it must not make `agent wait`/`agent prompt` treat
   the pane as having a reported agent, and it must not touch `instance`/`seq` logic.

Expose it read-only: `pane get` / `pane list` JSON gains an optional `program_status` object
(`{"state": "...", "agent": "..."}` when present, absent otherwise; keep existing fields
unchanged). Emit the existing pane status-change event path when the effective status changes
(reuse whatever event `report-agent` or busy changes already emit; do not invent a new wire event
unless none fits).

## Code pointers

- `src/server/model.rs`: `PaneCallbacks` (`unhandled_osc`, OSC 133 handling is the pattern to
  follow, including bounded pending queues) and `Pane`.
- `src/api/agent.rs`: `status()` / `derive_status()` decision table.
- Find where `PaneCallbacks.command_finished` / `clipboard` are drained after PTY reads (grep
  `command_finished`) and drain program-status reports and query replies there. Replies go to
  the pane writer (`Pane.writer`, a `QueuedWriter`).
- Pane JSON: grep where `detected_agent` is serialized for `pane get`.

## Owned files

`src/server/model.rs`, `src/api/agent.rs`, the file(s) that drain `PaneCallbacks` after PTY reads,
the file that serializes pane info for `pane get`/`pane list` (and its tests), `src/events.rs`
only if needed, and `docs/agent-detection.md` (add a short "Program status (OSC 7501)" section).
If the drain or serializer lives in a file also touched by many features, keep your edit there
minimal. Do not edit `crates/crewdesk-agent-protocol/`, `src/attention.rs`, `src/server/conn.rs`,
`src/server/desktop*`, `docs/herdr-parity.md`, `CHANGELOG.md`.

## Tests to add

- Parser: each state, `clear`, bogus state, non-empty `id`, empty `id=`, oversize app, oversize
  key, control byte, unknown keys, BEL and ST terminators, report split across two reads.
- Query reply bytes for BEL and ST terminators.
- `derive_status` precedence: explicit report > program status > busy/prompt/attention.
- Program status cleared on `clear` and not persisted (if a persistence test harness exists).
