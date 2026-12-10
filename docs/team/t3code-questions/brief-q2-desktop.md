# Q2: questions on the desktop agent-session card

Read `docs/team/herdr-t3code-r2/common.md` for the shared rules (isolated cargo wrapper at
`F:/crewdesk-ws/crewdesk-cargo.sh`, no git state changes, no new dependencies, report block).
Worktree `F:/crewdesk-ws/q`. Report: `docs/team/t3code-questions/report-q2.md`.

Q1 (uncommitted in this same worktree, do not revert it; read
`docs/team/t3code-questions/report-q1.md`) added per-question answers:
`PermissionView.questions: Vec<QuestionView>` (`id`, `header`, `question`, `options[{label,
description}]`, `multi_select`, `allow_other`, `secret`) and `RespondDecision::Answer { answers:
BTreeMap<String, Vec<String>> }`. A question request's `options` hold only reject choices.
CLI: `crewdesk-hub agent-session respond sN REQUEST_ID --answer ID=VALUE ...`.

## Goal

The desktop agent-session card (`src/desktop_acme/agent_session_float.rs`) shows a pending
question request clearly and lets the operator answer the simple case with one click, without
weakening any of the card's safety rules (module doc: no default button, no key answers, buttons
disabled while the prompt field has focus and for `ARM_DELAY`, epoch + request id on every
answer, LAN views read-only, `cut` requests withhold the positive choice).

1. **Display.** For a request with questions, the permission block shows a question heading
   (`Question:` / `問題：`, or `N questions:` / `N 個問題：` when several) and, for each question,
   its header and question text, then its option labels (bounded rows, using the card's existing
   text-fitting helpers). Mark secret questions (`(secret)` / `（機密）`). Never show any answer
   text.
2. **One-click answers, simple case only.** When the request has exactly one question that is
   not `secret`, not `multi_select`, has at least one option, and nothing about it was cut to fit
   (question text and every option label shown whole, the same idea as the existing `cut` set),
   each option label becomes a button next to the request's reject button(s). A click sends
   `Request::Respond { decision: RespondDecision::Answer { answers: {id: [label]} }, epoch,
   request_id }` through the same queue, guards and `answering` state as `answer()`. Add a
   sibling method (for example `answer_question(session, request_id, question_id, label, now)`)
   with the same refusal rules plus: the label must be one of that question's options and the
   question must still be the simple case.
3. **Everything else.** Several questions, multi-select, free text only, secret, or cut: show only
   the reject button(s) and one hint line with the exact command to copy, for example
   `Answer in a terminal: crewdesk-hub agent-session respond s3 r7 --answer ID=VALUE` (the zh
   variant: `請在終端機回答：...`). Do not add a text input in this round.
4. **Keyboard.** No key may answer a question either; extend the existing "no key answers"
   test in `src/desktop_acme/host/keyboard.rs` to a question request.

## Owned files

`src/desktop_acme/agent_session_float.rs`, `src/desktop_acme/agent_session_float_tests.rs`,
`src/desktop_acme/host/keyboard.rs` (tests only), and the canvas/host wiring that turns a card
button into an action only if the new button needs a new `UiAction` variant (keep it minimal and
list it). Do not edit `src/agent_session/**`, `crates/**`, docs other than a short note in the
agent-session section of `docs/crewdesk-cli.md` describing what the desktop card can answer.

## Tests

- Simple single question: buttons are the option labels plus reject; a click before `ARM_DELAY`,
  with the prompt focused, on a LAN view, or with a stale request id is refused; an armed click
  queues exactly `Answer {id: [label]}` with the epoch.
- A label not offered, or a question that changed, is refused.
- Two questions, multi-select, secret, free text, and a cut question: no answer buttons, the hint
  line names the session and request id, reject still works.
- No answer text ever appears in painted text for a secret question (there is none to show, but
  assert the display path never reads answers).

Run fmt, workspace clippy, and the desktop tests you touched
(`test --locked -p crew --lib agent_session_float` or the right package/filter; check the package
name in `Cargo.toml`) plus the keyboard test.
