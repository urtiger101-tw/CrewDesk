# Round10 ownership and plan
Root is lead implementer per brief; Claude accepts/integrates/commits. No Git CLI or Git writes, no release target writes or release process stops. Shared worktree overrides package separate-worktree default.

| Actor | Model/role | Exclusive scope | Dependencies |
|---|---|---|---|
| root | inherited host / lead implementer | src/clipboard.rs; src/desktop_acme/app.rs, host.rs, mod.rs; docs/team/codex-round10/report.md, ownership.md, handoff.json, evidence/*, shots/*; target/round10-* scratch | probe installed real clipboard behavior before production routing |
| paste_profiles10 | GPT-6.1 Sol xhigh / team_rust_engineer | src/desktop_acme/paste.rs (new), prefs.rs; profile-research.md; profile-implementation.md | first read-only installed CLI source research; wait for root's live evidence before table entries |
| reviewer10 | GPT-6.1 Terra xhigh / team_independent_reviewer | review-*.md only; target/round10-review-* scratch | frozen author candidate and live evidence |

Acceptance: data-driven verified per-agent profile; image/file/text decisions and override precedence; unchanged text bracketed paste; live browser-image attachment marker+capture in Claude/Codex/agy if installed, PowerShell path fallback; fmt/clippy/focused/full isolated wrapper; Human/Agent/Control.
No external inference prompts/paid model use; test local composers and installed binaries only. No protocol/daemon/dependency changes. Root alone operates GUI/clipboard. Reviewer authors no production code. All Cargo shells clear inherited CREW* and use explicit isolated socket/home/package path. Keep first failure evidence and use fresh observations before retry.
