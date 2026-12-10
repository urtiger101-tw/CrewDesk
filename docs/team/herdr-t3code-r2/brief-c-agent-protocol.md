# Stream C: t3code agent-session robustness (t3code c385c9f1, 194c4ca3, 1d11acd0, cc8599f9)

Read `common.md` in this folder first. Worktree: `F:/crewdesk-ws/c`.
Report: `F:/crewdesk-ws/c/docs/team/herdr-t3code-r2/report-c.md`.

CrewDesk's `agent-session` drives Claude, Codex and ACP agents over their structured protocols
(`crates/crewdesk-agent-protocol/`, design in `docs/design/agent-protocol-adapters.md`). t3code
is the reference control plane for the same job. Its recent fixes (diffs in
`F:/crewdesk-ws/upstream/t3code-*.diff`, TypeScript, behavior only) map to four checks. For each,
first determine whether CrewDesk already behaves correctly (cite file:line and an existing or new
test). Fix only real gaps.

1. **Stray stdout line** (`194c4ca3`): a non-JSON or non-protocol line on an agent's stdout (a
   debug print, a blank line, a partial banner) must not end the session, poison the codec, or
   drop the next valid message. Check all three codecs (`claude.rs`, `codex.rs`, `acp.rs`) and
   the transport (`transport.rs`, overlong / invalid UTF-8 lines). Each codec gets a test feeding
   a stray line between two valid messages.
2. **Phase-less and repeated assistant messages** (`c385c9f1`): Codex assistant message items
   without a `phase` field must still stream as assistant text; two assistant messages with
   identical text in one turn must both be kept (no dedupe by content). Item identity must come
   from `item_id`, not text. Check `codex.rs` (and the Claude codec for the repeated-text case).
3. **One answer per question** (`1d11acd0`): when a provider sends a single request carrying
   several questions (Codex `requestUserInput`-style questions array, Claude `AskUserQuestion`
   with multiple questions, or an ACP equivalent if any), the caller must be able to answer each
   question separately and the reply must map each answer to its own question id. A single
   answer must not be copied to every question. If CrewDesk's `Decision` model cannot express
   per-question answers, extend it in the smallest backward-compatible way inside this crate and
   document the change; if that requires CLI changes outside the crate, stop and describe them.
4. **Grapheme-safe truncation** (`cc8599f9`): bounded strings (for example
   `event.rs` around the `line.chars().take(max)` truncation, and any error/failure message
   truncation in the codecs) must not split a user-perceived character: keep combining marks,
   ZWJ sequences, variation selectors, skin-tone modifiers and regional-indicator flag pairs whole
   at the limit (back off to the previous boundary). No new dependencies: a small, documented
   heuristic over `char` ranges is acceptable. Tests with `e\u{301}`, a ZWJ family emoji, a flag
   and a keycap at the boundary.

## Owned files

Everything under `crates/crewdesk-agent-protocol/` (src, tests, fixtures).
Do not edit files outside that crate. If `src/agent_protocol_cli.rs` or `src/agent_session/`
must change to expose per-question answers, describe the change in the report instead.

Targeted tests: `test --locked -p crewdesk-agent-protocol`.
