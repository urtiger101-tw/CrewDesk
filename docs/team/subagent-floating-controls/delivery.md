# Floating subagent controls delivery

Date: 2026-11-11. Scope: the owner's draggable floating cards, readable current activity,
vertical scrollbar, and automatic hiding after a stop report.

## Behavior and implementation

- Drag the title to move a card within the visible workspace. Its placement survives activity
  snapshots, and the selected card is raised above other subagent cards.
- Keep the newest reported activity in the title. Show agent/source/child identity as secondary
  information, and wrap long content by Unicode display width.
- Scroll with the vertical thumb, track clicks, or mouse wheel. Pointer gestures are local to
  the card and do not send input to the underlying terminal or resize its pane.
- Hide a card on `stop_reported` while retaining its lifecycle record. New activity clears
  that marker through the existing domain behavior and shows the card again.
- Escape, focus loss, and a hub change cancel an in-progress gesture.

Changed files: `src/desktop_acme/canvas.rs`, `host.rs`, `host/actions.rs`,
`host/pointer.rs`, `host/resize.rs`, `host/tests.rs`, `host/tests/subagent_gestures.rs`,
`subagent_float.rs`, and `subagent_float_tests.rs`.

## Verification

| Check | Result |
| --- | --- |
| Header-drag and stop-hide regressions before implementation | RED: reproduced both defects |
| `cargo +1.96.1 test --locked -p crew --lib subagent` | PASS, 78 tests on the final source |
| `cargo +1.96.1 test --locked -p crew --lib desktop_acme::` | PASS, 407 tests before the final stop-hide adjustment; affected subagent tests rerun afterward |
| `cargo +1.96.1 fmt --all --check` | PASS |
| `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` | PASS |
| Final release build | PASS |
| Independent focused Rust review | APPROVE; see `review.md` |
| Native Windows isolated GUI | PASS: drag, thumb scrolling, stop-hide, resume at moved position, current activity title |
| Terminal readback during native gestures | PASS: unchanged prompt, no unexpected input |
| GUI-only replacement and live reconnection | PASS: original hub and both Claude/Sigma pane/process identities preserved |
| Full workspace test suite / hosted CI | NOT_RUN in this repair's local validation |

Local logs and screenshots are retained under ignored `target/subagent-ui-fix/`.
The packaged GUI SHA-256 is
`9F334B90E1E90DB6791F860DEE934F3E985BA8F8312338E5EFCDB0668EF1B440`.
Native stop/resume acceptance used lifecycle events in an isolated session; it did not
force the user's live child to finish. The live window subsequently displayed real Claude
subagent activity and its scrollbar. No hook or hub protocol change was required.

## Lightweight acceptance

- Human: native drag/scroll and readable activity were observed.
- Agent: the existing lifecycle CLI drove isolated stop/resume acceptance successfully.
- Control: the owner approved physical input and GUI replacement. The live hub and work
  processes stayed running; the isolated QA service was closed afterward.

Agent Role: Implementer, owner-authorized
Instruction File: AGENTS.md; agents/implementer/AGENTS.md
Assigned Task: Floating subagent controls and stop-report visibility
Files Modified: Nine source/test files listed above and this delivery record
Tests Executed: Relevant regressions, subagent and desktop tests, fmt, Clippy, release build, native acceptance
Verification Results: PASS within the recorded scope; independent static review APPROVE
Unresolved Issues: Full workspace tests and hosted CI are not local acceptance evidence
Handoff Notes: Candidate is running; live hub and Claude/Sigma sessions preserved
