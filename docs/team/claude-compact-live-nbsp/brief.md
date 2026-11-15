# Claude compact live Windows composer reproduction

Base 86d9cba. Installed Hub is 0.11.0. User wants live Hub restarted, original panes/sessions recovered, and p2 auto-compact usable with the HUD.
Read AGENTS.md, your role file, and docs/principles.md. All runtime tests must use isolated sockets and private state, never the user's current CrewDesk endpoint.

A real Windows Claude terminal displays NBSP U+00A0 between ❯ and text. The isolated native ConPTY case at target/claude-quota-live-20261114/nbsp-probe/conpty-smoke.py reproduced: installed 0.11.0 pastes /compact into that prompt, sets composer_changed_before_enter and never sends Enter. The exact 0.11.0 input guard must support this layout while retaining cursor, delimiter, draft, target and one-attempt checks. Reuse existing parser if a single separator change is safe, include one concrete regression using the observed separator alongside existing ASCII handling. Do not allow blanket whitespace trimming or multi-space mismatch, and do not restart live services or modify real Claude settings.

Implementer owns only src/api/pane/submit.rs and writes target/claude-quota-live-20261114/nbsp-impl.md. Reviewer owns only target/claude-quota-live-20261114/nbsp-review.md, using Odin and focused tests. Supervisor does any mutation outside these scopes. Keep source patch uncommitted for the local repair unless separately directed to publish. Use existing runner target/refactor-kit-20261112/run_checks.py, and cargo 1.96.1 format and focused tests.
