# Stream B: slow attached clients (herdr 48987295) and Copilot CLI prompt states (herdr e1f538ce, 47171967)

Read `common.md` in this folder first. Worktree: `F:/crewdesk-ws/b`.
Report: `F:/crewdesk-ws/b/docs/team/herdr-t3code-r2/report-b.md`.

## Part 1: stop queuing stale screens for clients that stop reading

herdr `48987295` (`F:/crewdesk-ws/upstream/herdr-48987295.diff`): a terminal client that stops
reading its socket must not make the server queue an unbounded backlog of old screens. herdr
keeps at most the latest screen per slow client and drops superseded frames, while never
dropping control messages that must arrive in order.

Audit CrewDesk's equivalent paths and fix only real gaps:

- ANSI terminal clients attached through `src/server/conn.rs` (attach event loop) and the frame
  writer it uses (`src/render/` frames, `Client` in the server model).
- Native desktop clients (`src/server/desktop/attach.rs`, `src/server/desktop.rs` subscriptions;
  `notifications_coalesce_without_blocking...` in `src/server/desktop/tests.rs` suggests some
  coalescing already exists).

For each path, determine: Is the server-side queue bounded? Can a client that never reads block
the server state mutex, the PTY reader, or other clients? Are superseded full frames coalesced?
Write the answer with file:line evidence in the report. If a path already behaves correctly, say
NO_CHANGE for it and add a regression test only if none exists and one is cheap. If there is a
real gap, fix it so the newest screen still arrives once the client resumes reading, and add a
test that simulates a client that stops reading (e.g. a socket pair / channel whose reader is
not drained) and shows memory stays bounded and other clients keep getting frames.

## Part 2: GitHub Copilot CLI working / permission states

herdr updated its Copilot detection (`herdr-e1f538ce.diff`, `herdr-47171967.diff`, current
manifest `herdr-github-copilot.toml`). CrewDesk already detects the `copilot` kind by process
(`src/agent_detection.rs`) and has a tier-3 prompt heuristic for quiet detected-agent panes
(`src/attention.rs`). Compare the current Copilot CLI screen cues in herdr's manifest with what
`src/attention.rs` recognizes for `copilot`:

- Add the permission / question prompt cues the current Copilot CLI shows so a quiet `copilot`
  pane waiting on a permission prompt becomes Blocked, following the existing per-agent pattern
  in `src/attention.rs` (same bounds, same screen-region limits).
- Respect herdr's tightening in 47171967: background/working banners must not be mistaken for a
  blocker; footer hints alone are not a prompt.
- Write the cues in CrewDesk's own form; do not copy the TOML.
- Tests: positive and negative screen fixtures for Copilot, in the existing attention test style.

## Owned files

`src/server/conn.rs`, `src/server/desktop/attach.rs`, `src/server/desktop.rs` (subscription /
writer parts only), new or existing tests for those, `src/attention.rs` and its tests.
If the fix needs a file outside this list (for example the frame writer in `src/render/`), stop
and describe it in the report instead of editing. Do not edit `src/server/model.rs`,
`src/api/`, `crates/crewdesk-agent-protocol/`, docs, `CHANGELOG.md`.
