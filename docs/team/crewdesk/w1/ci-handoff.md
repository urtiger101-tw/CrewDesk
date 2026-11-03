# CrewDesk W4 CI isolation handoff

Task `CD-W4-CI`, author `cd_w4_ci`, next owner lead integration/non-author review. Worktree `D:/CrewDesk-w4-ci`; detached base `0bad2ff9646159aeae29af8f4c7a4760fa79f01a` plus the lead's supplied dirty-source overlay. No commit or new tested SHA was created. Scope is `.github/workflows/*` and this document only. Source inputs: CD-SPEC-2 (`docs/design/crewdesk-spec.md`), review148 delta, existing W1 guardian and current Cargo manifests. Existing runtime receipts remain separate historical evidence.

## Changes and acceptance mapping

|Requirement|Source disposition|Execution status|
|---|---|---|
|Manual hosted-cost authorization|Only `workflow_dispatch`; required boolean `allow_hosted_minutes`, default false; every active job requires explicit true, exact `urtiger101-tw/CrewDesk`, and private repository|Static PASS; hosted NOT_RUN|
|Windows desktop plus portable core gates|Fixed Windows-2025 / Ubuntu-24.04 matrix; pinned Rust1.96.1; default features retained; workspace fmt, all-target clippy, debug all-bin build, workspace tests, release all-bin build|Static PASS; Cargo/hosted NOT_RUN|
|Required aggregate result|`CrewDesk CI Gate` accepts only matrix `success`; failures/cancellation/skips do not satisfy an authorized run|Static PASS; hosted NOT_RUN|
|Ephemeral Windows equivalent of guardian|Before and after every Cargo command, original `crew-*.sock` pipe names and original data/executable roots must be absent; unreadable/present fails and stops later commands|Source authored; actual guard NOT_RUN|
|Private fixture/product boundaries|Fresh RUNNER_TEMP root; explicit CrewDesk socket/config/state/plugin/inbox/machines/log roots; private HOME/temp/XDG/agent roots; empty explicit session/native discovery; reserved legacy socket guard; built package bin first in PATH|Static PASS; actual isolation NOT_RUN|
|No original release or installer execution|Removed legacy smoke/release/installer invocations from CI; release workflow job has constant-false condition, read-only permissions, and no checkout/package/publish steps|Static PASS; no publication performed|

The debug all-bin build precedes tests so test-only package lookup can find both `crewdesk-cli` and the refusal-only `crew` sibling. Release builds all three binaries with the normal desktop default enabled; Windows release retains static CRT flags. Linux builds the explicitly unsupported GUI entry stub along with portable libraries/CLI; this is not Linux GUI acceptance. Ubuntu-hosted checks are portable Linux evidence only, not an actual WSL run.

## CI guardian boundary

`.github/workflows/crewdesk_ci.py` is intentionally CI-only. It rejects non-hosted runners, wrong repository/event/privacy/authorization, mismatched native target, and a changed toolchain pin before running Rust commands. A disposable host has no live original Crew daemon or verified original executable. The CI expectation is therefore **original namespace absent**, rather than a fabricated original-doctor PID/start/executable tuple. It lists named-pipe names without connecting; reads only metadata for OS KnownFolder roaming/local `crew` roots and `D:/Crew/target/releases`; never starts or executes the original CLI. Existing protected state blocks execution. No endpoint is created in the original namespace.

Windows keeps the actual OS USERPROFILE and derives KnownFolder paths before any command; APPDATA overrides alone are not treated as protection. CREWDESK_* paths are explicit. Inherited Crew/Tmuxlike controls are removed case-insensitively, then the inert `CREW_SOCKET=crewdesk-guard-<user>.sock` is installed. Session roots and native-agent discovery default to explicit empty lists, preventing user-store scans/real agent resolution; tests may supply their own synthetic fixture configuration. The ephemeral runner's installed CARGO_HOME/RUSTUP_HOME remain explicit when HOME changes.

Each attempted Windows command writes before/after observations to `ci-logs/receipt.json`; `finally` takes the after observation on failure, timeout, or process-start/capture error. Command logs and receipt are uploaded even on failure. A failed observation stops the sequence. Timeouts terminate the direct subprocess only; descendants may persist until disposable-host teardown. Snapshots detect observable namespace changes, not their cause or transient create/delete activity. This is trusted-code observation, not an OS sandbox or proof that arbitrary same-user code is contained. Never run this helper locally instead of `scripts/crewdesk_guarded_checks.ps1`; local Windows engineering still requires the verified live original-doctor guardian.

## Validation performed

Windows host, Python3.14.7, installed PyYAML; command family `@'<static-check source>'@ | python -B -`, working directory `D:/CrewDesk-w4-ci`, final exit0. Parsed both YAML documents with `yaml.BaseLoader` (retaining the literal `on` key), AST-parsed/compiled the helper without importing or executing it, and compiled inline workflow Python source. Assertions checked manual/private/minutes conditions, read-only permissions, full-SHA actions, credential-free checkout, fixed two-platform matrix/gate, absence of continue-on-error, fixed Rust command plan, all-bin builds/default desktop features, private roots and absence of legacy smoke/publication commands. Final output: `PASS: YAML structure, manual/private/minutes guards, immutable action pins, required two-platform gate, AST/inline syntax, fixed default-feature all-bin Rust plan, private roots, no legacy smoke/publication invocation`.

First static-harness attempt exited1 when `ast.literal_eval` encountered the intentional dynamic `args.target` AST node. This was not helper execution or a product failure. The harness was corrected to substitute a static target placeholder in the parsed AST before inspecting the fixed command list; the next static check exited0. No helper module, Windows API, product binary, Cargo, PowerShell test, daemon, installer, Git mutation, GitHub API, workflow dispatch, commit, push, or publication was executed.

|Owned artifact|SHA256|
|---|---|
|`.github/workflows/ci.yml`|`9464080E4BEA78BD789017D49BEFFB9C34565539B13B52E952B9B199EEC18DEE`|
|`.github/workflows/release.yml`|`2DFFC57DDD38B8CD6E5BD0C2ECD00341942CC74EB8B0ECA36318CF570384A158`|
|`.github/workflows/crewdesk_ci.py`|`548362DA1BA345CCB4633237FFEBA129C5E24FE09A7FEE16ECFC3C3B1CF6A6C1`|

This document's final hash is supplied separately in the delivery message to avoid a self-referential hash. Static parsing does not establish GitHub semantic validation, Windows API behavior, actual test success, GUI rendering, IME, idle CPU, installed-agent compatibility, installer lifecycle, WSL execution, or hosted CI success: all are **NOT_RUN** for this task. Independent non-author review is **NOT_RUN** at author handoff and belongs to the lead's single W4 review.

## Legacy tooling gaps for separate ownership

- `scripts/api_smoke.py`, `workspace_smoke.py` and other copied smokes still use CREW_* / original endpoint names; changing only the executable to `crewdesk-cli` would leave invalid isolation. Audit each script's env-clearing, explicit roots, profile-free fixture shells and owned cleanup before re-enabling under the appropriate guardian.
- `scripts/validate_local.py` retains a Crew smoke plan; `scripts/test_local_validation.py` imports legacy local packaging/installer contracts and creates Git fixture mutations. They are deliberately outside this CI path until their CrewDesk contract is assigned and reviewed.
- `scripts/package_release.py` still identifies `urtiger101-tw/Crew`, requires `Crew CI Gate` plus old platform/step names, and knows original package/publication shapes. It must not be repointed or called from CrewDesk CI without separately authorized packaging work. A hosted-minutes input does not authorize publication.
- `scripts/windows_installer.py`, related installer smoke/contract/local packaging sources and Inno definitions still require distinct CrewDesk product IDs/paths and all three binary/package expectations. Local packaging and lifecycle validation belong to their assigned owner; no old installer was run here.

Next owner: verify these four files/hashes, include the new CI guardian in one non-author review, integrate only this scope, and retain all NOT_RUN boundaries. A future explicit manual hosted run can validate CI execution after review; this handoff does not dispatch it or change repository rulesets.
