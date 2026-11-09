# R14 delivery evidence

Scope: optional central controller with model/effort settings, reviewable task dispatch and dependency messages; explicit fallback; child-agent floating views and process-owned Launch; compact sidebar and actionable empty states. P1 agy and P3 Claude produced the initial implementation. At the owner's request the lead reclaimed remaining implementation and completed F5/F6/F8 fixes.

## Validation

| Check | Result | Evidence |
|---|---|---|
| Integrated full workspace suite before final three fixes | PASS: 1,508 passed, 0 failed, 6 ignored across 31 result blocks; exit 0 | `target/r14-evidence/integrated-suite.log` |
| Final affected scheduler/planner tests | PASS: 40 | `target/r14-evidence/final-fixes-tests.log` |
| Final controller integration tests | PASS: 6, including existing-file preservation and nested relative paths | same log |
| Final controller GUI logic tests | PASS: 22 | same log |
| Rust 1.96.1 fmt | PASS | final root command |
| Rust 1.96.1 clippy --locked --workspace --all-targets -- -D warnings | PASS | `target/r14-evidence/final-clippy.log` |
| All four debug binaries before final fixes | PASS | `target/r14-evidence/integrated-build.log` |
| Native GUI acceptance | BLOCKED / NOT_RUN | `native-verification.md`: agent-desktop lease directory access denied; no test window launched |
| Real provider hooks / external controller inference | NOT_RUN | local deterministic fixtures only; no paid calls or global hook installation |
| Hosted CI | NOT_RUN | workflow_dispatch requires separate hosted-minutes authorization |

Counts from overlapping filters are not additive. The full suite predates the final three fixes; final affected tests cover that delta. Tests used private HOME/APPDATA/socket/config/state/discovery roots with true Windows USERPROFILE. Pre/post process inventories confirmed the owner's GUI and hub family retained the same paths, PIDs and creation times; no original Crew daemon was present. Historical W1 observer was N/A, not claimed PASS.

## Human / Agent / Control acceptance

- Human: source/GUI logic checks pass; native visible/interaction acceptance remains blocked by the desktop-control host.
- Agent: local child streaming, exit/cancellation, independent float lifecycles, dependency delivery and deterministic fallback tested. Unsupported native lifecycle sources use the explicit Launch entry.
- Control: no execution before dispatch confirmation, bounded scopes/concurrency, durable task state, actual-recipient messages and no automatic replay tested. Pause/Stop drain in-flight controller workers. Generic Launch cancellation owns its child process.

See `usage.md` for operation and current support limits. The new package is staged separately; the running version and global configuration are not replaced by this delivery.

```text
Agent Role: Lead / Integrator / final Implementer
Instruction File: agents/supervisor/AGENTS.md; owner's subsequent takeover instruction
Assigned Task: R14 implementation integration, fixes, validation and authorized Git delivery
Files Modified: scoped src/ and controller tests; docs/team/r14-usability-subagents
Tests Executed: isolated full suite; final affected scheduler, controller integration and GUI-logic tests; fmt; clippy
Verification Results: automated checks PASS with counts above; native GUI BLOCKED; provider hooks and hosted CI NOT_RUN
Unresolved Issues: native interaction acceptance and live provider hook activation are not verified
Handoff Notes: independent review and release package result recorded below when complete
```

## Final source handoff
Independent reviewer disposition: **APPROVE**; all reported code defects resolved. Functional source commit: `e6dff57194e4010ef6b82b660fb6169dc80b9a5a`. PR: https://github.com/urtiger101-tw/CrewDesk/pull/16 . Native GUI limitations above remain in effect.
