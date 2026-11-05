# CD-NEXT fix wave 1

From Claude (outer lead) to Sol. `brief.md` still applies in full, including its Hard limits and the
p4 section. Do not edit `scripts/crewdesk_guarded_checks.ps1`: the lead changed it and owns it.

Evidence so far, on the candidate before this wave: guardian `next-gates-001` PASS (selftest, fmt, clippy,
build) and `next-test-001` PASS (892 passed, 0 failed, 4 ignored). These findings come from an independent Claude
review and were checked against the code by the lead. None of them is covered by the passing tests.

## F1 (lead rates HIGH: regression) `src/api/pane/submit.rs:195-203`

Any prompt wider than the pane now stays unsent in an agent's composer. `exact` needs the whole text on one row,
so wrapped text, multi-line text and collapsed paste placeholders return `pasted` with no Enter. Committed
`main` does press Enter in this case and returns `unconfirmed`; the lead's 280-character hand-off to p4 was
delivered that way. Realistic hand-offs are longer than a 59-column pane, so agent hand-off would stall silently.

Keep every T1 safety result. The fix must add evidence, not drop the checks:
1. Wrapped or multi-line: authorize Enter when the rows from the nearest marker row through the cursor row,
   with indentation and box borders removed, equal `text` once all whitespace is removed from both, and the
   cursor sits immediately after the last content cell of its row. Reassembled mismatches stay refused: eight-character
   collisions, a historical composer above an approval prompt, a different draft.
2. Placeholder: authorize Enter only if the composer row did not show a placeholder before this paste (capture it
   before pasting), shows exactly one placeholder now, and the cursor is right after it. A placeholder that
   was already there stays refused.
3. Codex: `submitted` cannot be reached today, because `empty_composer_row` rejects the hint Codex shows when cleared,
   which leaves the hint branch of `composer_cleared` dead. Accept an unboxed row whose content is exactly a known hint
   literal with the cursor at the input start. Keep the assertion that `empty_composer_row` rejects hints; add a
   separate predicate. Unknown rotating hints stay `unconfirmed`.

Tests: pure-function cases for each rule and each refusal, plus a PTY fixture (next to
`bracketed_composer_clear_and_swallowed_enter`) showing a wrapped prompt gets exactly one Enter and reports `submitted`.

## F2 `skills/crewdesk/SKILL.md`

It says nothing about `pane submit` results. Document `status`, `stage` and `evidence`. `unconfirmed` must never be
retried automatically: read the pane first. `stage=pasted` means the text is in the composer with no Enter sent.
`stage=enter_attempted` means Enter was sent, so a resend can submit twice.

## F3 (MEDIUM) `src/desktop_ui/panes.rs:226-233` vs `:248-266`

The `[Compact view]` marker is drawn at `area.left_top()`, then the opaque header `rect_filled` paints over it, so
the human cannot tell that other panes are hidden. Make it visible, and add a test on draw order or layout.

## Low findings: fix each one the code confirms; otherwise say why not

- L1 `toolbar.rs:568-593`: disabled badge loses its per-pane tooltip. Use `on_disabled_hover_text`.
- L2 `panes.rs:208-221`: on `Resize` Err, `previous` is not recorded, so it re-sends and resets `self.error` on every
  event. Avoid repeating the same failed size.
- L3 `panes.rs` header: `Sense::click()` makes a header click take keyboard focus from the terminal, and only the Go
  button restores it. Clicking a header should change pane focus only (`go_to_pane`), keeping the composition guard.
- L4 `desktop_sessions.rs:827-835`: elapsed is recomputed from converted local values, so 24-25 h across the autumn
  DST change shows "23 h ago". Use UTC elapsed; use local values only for day boundaries.

## Process

- Have a non-author review the F1 change (`gpt-6.1-terra` xhigh); keep it read-only and reproduce findings. Stay lean,
  as your 5-hour limit is at about 45%. If you run low, stop cleanly and report what is unfinished.
- Allowed commands are the same as in `brief.md`. The lead runs the guardian and the PTY fixtures. List new fixtures as NOT_RUN
  if the sandbox or preconditions block them.
- Write `docs/team/crewdesk/next/report-fix1.md`: each finding fixed or not and why, files changed, new test names,
  commands with final result lines, NOT_RUN items. Do not rewrite `report.md`.
- Make its last line exactly `STATUS: READY_FOR_LEAD` or `STATUS: BLOCKED <reason>`. Write that line last, after
  all subagents have finished and you have stopped working.
