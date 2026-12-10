# Q1: per-question answers for agent questions (t3code 1d11acd0), protocol + hub + CLI

Read `F:/crewdesk-ws/q/docs/team/herdr-t3code-r2/common.md` for the shared rules (isolated cargo
wrapper, no git state changes, no new dependencies, report block), with these overrides:
worktree `F:/crewdesk-ws/q`, report `docs/team/t3code-questions/report-q1.md`.
Background: `docs/team/herdr-t3code-r2/report-c.md` ("Per-question answers" and "Cross-file handoff").
t3code reference (behavior only): `F:/crewdesk-ws/upstream/t3code-1d11acd0.diff`.
Codex schema (generated offline from the installed codex): `F:/crewdesk-ws/codex-schema/`
(`ToolRequestUserInputParams.json`, `ToolRequestUserInputResponse.json`, `ServerRequest.json`).

## Problem

An agent can ask the user one or more questions in a single request. Today CrewDesk cannot answer:

- Codex `item/tool/requestUserInput` (params `questions[{id, header, question, options?[{label,
  description}], isOther, isSecret}]`, `isBlocking`, `itemId`, `threadId`, `turnId`; response
  `{"answers": {"<question id>": {"answers": ["..."]}}}`) gets a `-32601` reply.
- Claude `AskUserQuestion` arrives as an ordinary `can_use_tool` permission (input
  `{"questions":[{"question","header","options":[{"label","description"}],"multiSelect"}]}`), and
  "allow" sends the input back unchanged, so Claude gets no answers. The Claude Agent SDK
  convention is to allow with `updatedInput` = the original input plus
  `"answers": {"<question text>": "<answer>"}` (multi-select answers joined with ", ").
- A single answer must never be copied to every question (the t3code bug).

## Required model (implement exactly; Q2 builds the desktop UI on these names)

Crate `crewdesk-agent-protocol` (`event.rs`):

```rust
pub struct Question {
    pub id: String,            // Codex: native id. Claude: "q1", "q2", ... by position.
    pub header: String,        // short label, may be empty
    pub question: String,      // full text
    pub options: Vec<QuestionOption>, // may be empty = free text
    pub multi_select: bool,
    pub allow_other: bool,     // free text allowed in addition to options (Codex isOther)
    pub secret: bool,          // Codex isSecret
}
pub struct QuestionOption { pub label: String, pub description: String }
```

- `PermissionRequest` gains `questions: Vec<Question>` (serialize skipped when empty).
- `Decision` gains `Answer { answers: BTreeMap<String, Vec<String>> }` (question id to answers).
- New `CodecError` variant for a bad answer set, carrying a human message.

Validation (in the codec's `respond_permission`, and mirrored in the hub before the request is
consumed so a caller can correct a mistake and retry):

- `Answer` only for a request with questions; `Select` is refused for a question request (this is
  the Claude "allow echoes questions" bug). `Deny` and `Cancel` work for both kinds.
- The answer keys must equal the set of question ids: report every missing and unknown id.
- Each question gets at least one non-empty answer; exactly one unless `multi_select`.
- When `options` is non-empty and `allow_other` is false, each answer must equal an option label.
  Claude questions always accept free text (Claude's UI offers "Other"), so set `allow_other: true`
  for Claude.
- Bound sizes (number of questions accepted from a provider, answer bytes) with constants in the
  existing style.

Provider mapping:

- Codex: `item/tool/requestUserInput` becomes a `PermissionRequest` with `questions`, tool
  `requestUserInput`, summary = the single question text, or "N questions" when there are
  several. Options: a single reject option so the existing "at least one reject" contract and the
  `Deny` path still work. Update the `PermissionRequest.options` doc comment accordingly (question
  requests: answer with `Decision::Answer`; options hold only reject choices). `Answer` replies
  `{"answers": {id: {"answers": [...]}}}` echoing the JSON-RPC id. `Deny` replies a JSON-RPC
  error (the user declined to answer); `Cancel` does that and interrupts the turn like the
  existing cancel path. Keep elicitation (`mcpServer/elicitation/request`) unchanged.
- Claude: a `can_use_tool` request for tool `AskUserQuestion` with a valid `questions` array gets
  `questions` filled (ids `q1`..). `Answer` replies allow with `updatedInput` = original input plus
  `answers` keyed by question text (multi-select joined with ", "). Deny/Cancel unchanged.
  Malformed `questions`: keep it an ordinary permission request (current behavior).
- ACP: no change (no question request exists in this adapter). Exhaustive matches must compile.

Secrets: answers to a `secret` question must not appear in hub journals, transcripts, snapshots,
logs, or the transport's optional recording (redact the reply line written to the recording, e.g.
replace each secret answer with `"<redacted>"` in the recorded copy only).

## Hub, wire and CLI

- `crates/crewdesk-proto/src/agent_session.rs`: `PermissionView` gains
  `questions: Vec<QuestionView>` with `#[serde(default, skip_serializing_if = "Vec::is_empty")]`
  (same fields as `Question`, options as `{label, description}`); `RespondDecision` gains
  `Answer { answers: BTreeMap<String, Vec<String>> }`. Old peers keep working for requests
  without questions. Add wire tests next to the existing ones.
- `src/agent_session/`: store and snapshot carry the questions; `handlers.rs` `respond` maps
  `Answer`, validates against the stored pending request before consuming it (missing/unknown ids,
  counts, labels) and returns `invalid_argument` with the list of expected ids; the journal /
  transcript records an answer entry (for non-secret questions `header: answer`, secret ones
  `(hidden)`); keep the guard noted in report-c (`pump.rs` ~421) and use an answer-specific label.
- CLI `crewdesk-hub agent-session respond sN REQUEST_ID`:
  - `--answer QID=VALUE`, repeatable; repeat the same QID for multi-select. Split at the first `=`;
    if the prefix is a question id of that request it is keyed.
  - `--answer VALUE` without a known id prefix is accepted only when the request has exactly one
    question. With several questions it fails with a usage error that names the count and the ids,
    for example: `s3 r7 is waiting on 2 questions (color, size); give --answer ID=VALUE for each`.
    This needs the pending request; the CLI may read the session first or let the hub resolve the
    unkeyed form (the hub knows the questions), whichever is simpler and race-free with `--epoch`.
  - Exactly one of `--option`, `--answer`, `--deny`, `--cancel`. Update the usage line, completions
    if they list flags (`src/completions.rs` is not owned: describe the change if needed), and the
    `agent-session` documentation in `docs/` (find the file that documents `respond`).
  - The text output of `agent-session read`/`list` shows the questions of a pending request (id,
    header, question, options) so a user can answer from the terminal; secret questions are marked.
- `src/agent_protocol_cli.rs` (the probe): replace its explicit denial of question requests with
  the same answer flow if trivial; otherwise keep it denying and say so.

## Owned files

`crates/crewdesk-agent-protocol/**`, `crates/crewdesk-proto/src/agent_session.rs` and its wire tests
in that crate, `src/agent_session/**`, `src/agent_protocol_cli.rs`, the agent-session doc in
`docs/`, `docs/design/agent-protocol-adapters.md`, and new tests. Do not edit
`src/desktop_acme/**` (Q2 does the desktop card after you; keep the desktop compiling: if a match
on `RespondDecision` or a struct literal of `PermissionView` there breaks, make the minimal
mechanical fix such as adding `questions: Vec::new()` and list it in the report), `CHANGELOG.md`.

## Tests

- Codec: Codex two-question request round trip (both ids answered separately, distinct values),
  missing id, unknown id, two answers to a single-select question, label not in options, free text
  with `isOther`, secret answer redacted in the recording, Deny and Cancel replies. Claude
  two-question `AskUserQuestion` produces `updatedInput.answers` keyed by question text with
  distinct values; `Select` refused for it; malformed questions fall back to a permission.
- Hub: `respond` with a bad answer leaves the request pending and a corrected retry succeeds;
  journal and snapshot never contain a secret answer.
- CLI parsing: keyed, repeated keys, unkeyed with one question, unkeyed with two questions refused
  with the message above, mutually exclusive flags.

Run fmt, workspace clippy, and `test --locked -p crewdesk-agent-protocol`, `-p crewdesk-proto`,
and the `agent_session` tests of the main crate.
