# CD-NEXT independent review record

Base/head: `2da4edb940037cc350d1de4eb658dfca3cd76682`. Reviews inspect the
uncommitted candidate, not a commit or hosted CI result. No reviewer wrote code.
Read-only scope was contractual; the unrestricted host did not enforce it.

## T1 — team_independent_reviewer / GPT-6.1 Terra xhigh

| Finding | Reproducer / evidence | Resolution |
|---|---|---|
| False composer clear | `› goodbye` at input-start after `hello` | Production requires raw, empty unboxed composer; arbitrary drafts/hints cannot confirm |
| Wrong pre-Enter input | Eight-character collision, arbitrary paste placeholder, historical composer above approval prompt | Exact full same-row text and end cursor required; weak wrapped/boxed/placeholder matching is display-only |
| Occupant transition ignored | Initial agent None becomes Some during settle | Compare explicit instance Option and detected identity unconditionally, before Enter and during observation |
| Newline executes during paste | Non-bracketed paste converts LF to CR before later checks | Reject newline/tab on unbracketed target and disallowed controls before paste |
| Mismatched composer falls through | Unreported non-bracketed `› drafthello` | Recognize current composer row separately; refuse Enter when its text/cursor is uncertain |
| Border mistaken for empty input | `› │` trimmed to empty by legacy display parser | Raw `empty_composer_row` predicate rejects borders, boxes and hints |

Reviewer targeted recheck: PASS for the concrete findings, final reviewed submit
SHA-256 `21AFABA32C2E794360F846A6B9BB4433965AB3809189790A88782ED3DD57B33C`
(before final whitespace-only formatting). Reviewer did not run tests.

Residual: unreported, single-line, non-bracketed generic shell submission retains
the existing one-Enter contract and returns unconfirmed without exact composer
evidence. Absence of reports does not prove a shell; display evidence cannot prove
agent acceptance/execution. This is explicitly not a universal wrong-target proof.

## T2/T3 — team_independent_reviewer / GPT-6.1 Sol xhigh

Reviewed seven merged non-merge commits from `fix/prefix-nits` and the new scoped
GUI/shared changes. No confirmed P0/P1 found in prefix/rename/orphan/no-op paths.

| Finding | Evidence | Resolution |
|---|---|---|
| A3 inactive/zoom-hidden tab glyph missing | Backend agents derived only from visible layouts | Optional tab urgency summarizes all tab panes server-side; no hidden transcript export |
| A2 badge not actionable | Existing badge was a Label | Optional configured Core control ID; badge invokes existing guarded control path |
| H3 raw/UTC dates | UTC ISO or epoch tooltip, UTC old dates | Local calendar and full local timestamp; retain original text for provenance |
| H3 historical DST | FileTimeToLocalFileTime uses current DST bias | UTC FILETIME -> SYSTEMTIME -> timezone conversion -> local FILETIME; no system timezone changes |
| A1 absent | No visible pN or clipboard handoff menu | Header ID/name/state and two copy actions |
| Go loses keyboard target | Button focus not followed by terminal focus | Reuse terminal_focus/focus_after_pane and composition guard |
| Stacked headers exhaust body | 8 stacked panes, 700x500 area leaves fewer than 8 terminal rows | Compact fallback includes header + minimum body budget; regression added |
| Status copy overclaims history | Blocked state cannot prove no earlier command was sent | Copy states this action only changes focus and sends no approval/command |
| Potential old-peer decode break | New enum action under unchanged grid version | Removed variant; both new fields are optional/additive, existing Core wire action retained |

Final source recheck: PASS, no unresolved code finding. A4 skill and CHANGELOG
reviewed. Dispatch-plan freeze wording corrected after reviewer feedback.
Reviewer did not run tests or GUI/IME/CI. The lead owns runtime evidence and report.

Historical-DST source: [Microsoft File Times](https://learn.microsoft.com/en-us/windows/win32/sysinfo/file-times),
[SystemTimeToTzSpecificLocalTime](https://learn.microsoft.com/en-us/windows/win32/api/timezoneapi/nf-timezoneapi-systemtimetotzspecificlocaltime).
`nFinal handoff audit (ux_review / Sol xhigh): PASS. report.md, handoff.json, 80 positive test results and artifact/log hashes agree. Native/guardian/packaged fixture NOT_RUN boundaries are explicit. Progress manifest refreshed after the final stage append.
