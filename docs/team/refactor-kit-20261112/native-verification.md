# Native startup cwd verification

Candidate: integrated FIX-CWD + FIX-SESSION + RF-AUTOFOCUS on base 8ae8a243df93df70f47b0fd38ea9d65c505a3a11. Windows native desktop; explicit private sockets and homes. No live user daemon connection or vendor model request.

## Observed before/after

| Observation | Before cwd correction | Integrated candidate |
|---|---|---|
| Daemon starts empty from directory B | PASS | PASS |
| GUI starts from a different directory A | PASS | PASS, A includes Chinese characters and a space |
| Initial pane recorded cwd | User home (wrong) | GUI launch A |
| Actual PowerShell Get-Location | User home (wrong) | GUI launch A |
| Native cmd child cwd | User home (wrong) | GUI launch A |
| PowerShell OS current directory | User home | GUI launch A |

The actual pane ran a probe that wrote a private JSON result. This avoids mistaking command echo or server metadata for process execution. Config disabled persistence and agent detection, used a NoProfile PowerShell with a short prompt, and kept the real Windows USERPROFILE while isolating product state. Default pane UTF-8 bootstrap remained enabled.

## Artifacts (ignored local evidence)

- target/refactor-kit-20261112/gui-before/: private env, empty/startup snapshots, cwd.json, window.png and cleanup.json.
- target/refactor-kit-20261112/gui-after/: same evidence plus result.json with pass=true and binary-hashes.json for the four copied candidate executables.
- Candidate GUI package copied from the successful integrated workspace-bin build with SHA-256 equality before launch; no application installation/replacement.
- protected-processes-before.json and protected-processes-after-gui.json verify all four original installed GUI/hub/wrapper process identities remained present.

## Desktop tooling and limits

agent-desktop status reported accessibility granted. Its --no-attach launch refused because a same-name user app was already running (not_delivered); it was not attached to or closed. The test explicitly started the separate executable path with its own socket using a process handle. Screenshots and observations used the resulting owned window ID.
Both complete accessibility snapshots exposed only a window root with zero actionable refs. Actual sidebar GUI click is NOT_RUN; no physical-coordinate fallback was used. The automated in-process pointer-to-Resume test and native probe process test are separate evidence, not a claim of one live GUI-to-vendor-agent E2E run.
Both owned test GUI instances were closed through their exact verified process handles and each private daemon was stopped using its own socket. Their exits were observed, and the desktop control session was ended. Final desktop inventory contained only the original user window. No global settings or installed binaries changed.

Agent Role: Supervisor / native verification
Instruction File: agents/supervisor/AGENTS.md; agent-desktop and Windows platform skills
Assigned Task: prove startup directory propagation in the actual desktop and shell
Files Modified: this report and ignored evidence only
Tests Executed: before/after isolated GUI startup, API snapshot, shell/native child probe, screenshot and cleanup checks
Verification Results: PASS for candidate startup cwd; old behavior reproduced; owned test processes exited
Unresolved Issues: actual sidebar GUI click and interactive vendor agent session NOT_RUN
Handoff Notes: complete automated suite and independent Rust review remain separate gates
