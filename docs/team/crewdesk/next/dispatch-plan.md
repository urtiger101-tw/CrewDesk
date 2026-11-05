# CD-NEXT dispatch and acceptance

Base/head: `2da4edb940037cc350d1de4eb658dfca3cd76682`; preserve the pre-existing dirty tree.

| Owner | Role/model | Scope | Dependencies |
|---|---|---|---|
| lead | chief orchestrator / implementation | submit.rs, toolbar.rs, shared files, skill/changelog, evidence/report | independent findings |
| submit_review | team_independent_reviewer, GPT-6.1 Terra xhigh | read-only T1 and final T1 recheck | current submit diff |
| ux_review | team_independent_reviewer, GPT-6.1 Sol xhigh | read-only seven merged commits and final T2/T3 changes | author handoffs |
| pane_status | team_desktop_engineer, GPT-6.1 Terra xhigh | src/desktop_ui/panes.rs + tests only | frozen existing protocol |

Protocol freeze: reuse GridFrame pane metadata/layouts, existing FocusPane action,
configured native controls and CLI pane/agent JSON status. Discovery required two
optional additive fields, frozen with the pane worker before shared integration:
`TabMeta.state` (all-pane tab urgency) and `GridControls.next_attention` (existing
Core control ID). Existing action enum, layouts and PaneMeta stay unchanged.
No new dependencies; enable only the existing windows-sys time API feature.
Shared worktree is explicitly required by the brief; disjoint
write ownership replaces the package's suggested separate author worktrees.

Acceptance: T1 conservative display evidence and unchanged-target Enter handling;
T2 H1-H6/A1-A4 code assessment, concrete fixes, skill and changelog; T3 localized
pane identity/state, bottom workspace/pane/attention status, obvious blocked pane
with focus-only action, equivalent existing CLI status, no fabricated CPU.

Human / Agent / Control outcomes distinguish source/headless checks from native
acceptance. Native GUI, daemon/PTY/named-pipe tests, packaged CLI tests and final
guardian gates belong to the outer lead and remain NOT_RUN here. No git mutation,
live/compat daemon contact, GUI, crew, scripts/*.ps1, providers or global changes.
Every cargo/test shell clears inherited CREW* variables first. Run only allowed
+1.96.1 locked fmt/check/clippy and focused pure/headless lib tests. No full suite.

Review tools have unrestricted host access; read-only task scopes are contractual,
not OS-enforced isolation. The lead writes all review artifacts from returned
findings. No model/provider/settings changes are part of this task.
