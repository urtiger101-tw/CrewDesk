# R14 implementation and dispatch plan

Owner authorization: improve UI/UX and functionality; p1 agy and p3 Claude implement; lead integrates, commits, pushes, opens PR and merges main. Latest addition: any terminal invoking a subagent opens a floating pane showing child progress/content and closes automatically on confirmed completion. Lead is Supervisor for this task; p3 is explicitly Implementer despite its usual lead role.
Base: 16466fa9f692b5737c460eec6a94109468d34fb8.

## Delivery plan
1. P1: compact sidebar and useful empty states. P3: event-backed floating subagent views, prioritized over LAN device pagination.
2. Lead integrates owned diffs; Rust 1.96.1 formatting, clippy, focused tests and isolated full-suite using repository guardian pattern. Native behavior needs actual evidence; never infer from geometry tests.
3. One independent scoped reviewer after implementation. Fix confirmed defects, create PR, check actual merge gates and merge main. Hosted CI requires separate hosted-minutes authorization per workflow; do not trigger it automatically.
4. Follow-up roadmap: LAN list pagination; bounded menus; profile editor; cross-hub attention. These are planned, not completed this round.

## Acceptance
Human: at 720x440 sidebar actions remain accessible; child start reveals read-only floating content without stealing terminal input, multiple children remain distinguishable; child completion auto-closes only its view.
Agent: explicit parent pane + child ID + lifecycle events, deterministic fixtures, source-supported adapters; duplicate events are idempotent; unknown/idle/disconnect never implies completion.
Control: no executing transcript content, no approval forwarding, no live daemon restart, no global settings changes or real credential reads. Source association must be explicit. Bounded memory and incremental content; completion not guessed from silence.

## Ownership
P1 owns only src/desktop_acme/sidebar.rs and sidebar_tests.rs plus its report. P3 owns child lifecycle/domain/CLI/GUI integration files needed for subagent floating feature EXCEPT those two P1 files. Lead owns docs/team/r14-usability-subagents/brief.md and integration. Ask lead for any ownership conflict. Workers are not alone; preserve other changes. Worktrees are separate; no worker Git mutations.

## Report
Write plan, files, exact checks/exits, support matrix per agent CLI (automatic / explicit events / unavailable), remaining limitations and required shared Agent Role report block. Do not claim universal automatic support without actual adapters and lifecycle evidence.

## Added owner scope: central controller (R14)
P1 additionally owns src/automation/** and scripts/luna-responses-adapter*.mjs for selectable controller settings, natural-language task proposal, scoped execution and agent message/report propagation. Read p1-controller-brief.md. P3 owns GUI integration for this flow after floating child views: model/effort selection, task composer, agent selection, plan preview, explicit start, progress/messages and pause/stop. Reuse P1 typed domain API documented in controller-contract.md. No live paid inference during acceptance; deterministic adapter fixtures. P1 must not touch P3 desktop/protocol/CLI files; P3 must not touch P1 automation files. Lead coordinates integration/export adjustments.

## Required fallback (owner addition)
The controller is OPTIONAL. Unconfigured/unavailable/offline/timeout/invalid response must leave current direct terminal use, manual pane dispatch and existing agent communication functional. Show controller-unavailable reason and current fallback mode. Do not silently substitute a paid model/provider. Preserve task ownership and execution state. If dispatch outcome is unknown, inspect status before retry; never duplicate already dispatched tasks. Recovery to controller mode requires explicit operator action and must not replay completed work. Add fixtures for no config, adapter unavailable, timeout, malformed reply, mid-run failure and recovery. Existing local routing fallback may be reused but must not imply an external controller actually ran.

## Owner-confirmed generic subagent launch path
Owner accepted on 2026-11-10: for agy and CLIs lacking reliable native lifecycle hooks, provide CrewDesk unified Launch subagent entry which owns the invoked child lifecycle, streams its output to a float, and closes on process termination. Claude/Codex use supported hooks. Generic explicit-launch workflow must work without a central model. Implement in P3-owned integration/GUI modules; do not modify P1 automation process module without coordinated ownership. Execute explicit argv chosen by operator, never transcript commands. Do not turn lifecycle capture into silent background shell actions. Validate using deterministic local child programs, actual streaming before completion, success/failure/cancel outcome and parent/child isolation. Document supported interactive versus noninteractive use accurately. No actual paid agent requests in tests.

## Lead validation decision: current observer applicability
Fresh elevated process inventory found no original crew.exe daemon; the historical W1 observer is N/A for that absent process and its hardcoded D:/Crew/target/releases root is unavailable. For R14 use the existing private-environment runner docs/team/codex-round9/ci_env_test.ps1 plus fresh pre/post inventory of the actual existing CrewDesk GUI/hub executable/start-time identities. Keep USERPROFILE at the OS value, empty discovery roots, private product HOME/socket/config/state/temp, and packaged refusal guard + hub built together. Check test exit codes/counts, preserve logs, and close only test-owned processes. Do not emulate GitHub runner environment or claim the historical W1 script ran. Before/after observe actual release processes and do not alter them. Lead authorizes this scoped local validation method under the owner's implementation request.

## Owner takeover instruction
The owner requested that the lead reclaim implementation (2026-11-10). P1 was interrupted and instructed to stop editing/testing; its partial F5/F6/F8 changes were preserved and completed by the lead in the root worktree. Root now owns remaining implementation and delivery. The independent reviewer remains read-only and reviews the lead's fixes; no further implementation dispatch is authorized by this task handoff.
