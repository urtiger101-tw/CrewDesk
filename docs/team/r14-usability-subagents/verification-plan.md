# R14 verification plan — pending integrated candidate

Status: **NOT_RUN**. This is a plan, not test evidence. Freeze the integrated candidate first; record `git rev-parse HEAD`, `git status --short`, the complete diff, untracked changed inputs, and SHA-256 hashes of changed source, tests, `Cargo.toml`, `Cargo.lock`, toolchain and test configuration. Any relevant later edit invalidates affected results. Record actual tool versions, commands, exits, positive test counts, ignored cases, logs and timestamps; pass them to the independent reviewer. Hosted CI and native acceptance are separate results.

## Boundaries and prerequisites

- `agents/tester/AGENTS.md` requires removal of inherited `CREW*`/`CREWDESK*`, private HOME, APPDATA and socket, and `CREWDESK_TEST_PACKAGE_BIN=target\debug` for the full suite. Keep the real Windows `USERPROFILE`: KnownFolder resolution requires it (`docs/team/crewdesk/w1/validation.md`). Disable real session discovery, agent configuration and credential access in the child environment.
- `target/r13-lead` is a Cargo target directory, not a self-contained runner. The existing `docs/team/codex-round9/ci_env_test.ps1` creates private home, app/config and temp directories, clears Crew/Tmuxlike variables, and points the package lookup at `target/debug`. It writes the suite log but prints `exit=...` rather than explicitly returning Cargo's status; the wrapper below propagates `$LASTEXITCODE` and the log must also be inspected.
- R14 brief specifically requires the repository guardian pattern. `scripts/crewdesk_guarded_checks.ps1` is the local W1 live-original-daemon identity observer, not an OS sandbox; it requires a verified original `crew.exe` and pinned hash and queries `crew-eda.sock`. Its document is a historical W1 authorization/status record, not independent evidence that the present candidate passed or a new blanket per-invocation approval requirement. Current brief and host permissions govern R14. `.github/workflows/ci.yml` explicitly says its disposable-host helper must not replace the local live-daemon guardian. Do not invoke the helper locally by fabricating GitHub environment variables.
- On 2026-11-10 an elevated read-only `Get-CimInstance Win32_Process` inventory showed no `crew.exe` process. It showed a separate CrewDesk GUI and hub server with pane children; preserve all of them. The original installed `C:\Users\eda\AppData\Local\Programs\Crew\crew.exe` exists, while `D:\Crew\target\releases` does not. The W1 guardian unconditionally resolves the latter path even for an installed executable (`scripts/crewdesk_guarded_checks.ps1`), so it cannot currently run as written. Do not fabricate the directory, executable identity, or doctor response.
- On that observation, W1's **live-original-daemon identity comparison is N/A**; this does not mean Crew is uninstalled. Recheck an authorized, complete process inventory immediately before and after each batch and record results. If original `crew.exe` appears or inventory is incomplete, stop and reassess rather than declaring absence. Private HOME/APPDATA/sockets, package guard and R14's guardian pattern remain required: lead must use a reviewed absence/owned-process observation method suitable for this host, retaining its observations and limitations; do not call it a W1 guardian PASS. The W1 guardian observes identity rather than protecting data and is not a sandbox.
- Build all four debug bins, particularly `crewdesk-hub.exe` and the refusal-only sibling `crew.exe`; `src/brand.rs` selects the hub or alias and requires the sibling guard, and `src/legacy_guard.rs` is the guard source. Review hashes/source and check no existing process uses files to be overwritten in `target/debug` before building; if occupied, do not terminate it. The listed runner fixes this package location; do not quietly substitute `target/r13-lead/debug`.

## Executable local gates (PowerShell 7, from D:\CrewDesk)

After confirming the prerequisites and the lead's resolution of the guardian pattern, choose a fresh run identifier and evidence parent under `target`. The commands below create no production settings. `cargo`, `pwsh` and Rust 1.96.1 rustfmt/clippy must already exist; check versions before execution and do not install tools implicitly. The following W1 commands are historical conditional documentation only: they cannot run on the observed host while the releases path is absent, and must not be represented as a PASS. The local alternative below still requires the lead's reviewed observation method and before/after process evidence.

```powershell
Set-Location D:\CrewDesk
rustup run 1.96.1 rustc --version
cargo +1.96.1 --version
rustup component list --toolchain 1.96.1 --installed
$cargoExe = (Get-Command cargo.exe -ErrorAction Stop).Source
$pwshExe = (Get-Command pwsh.exe -ErrorAction Stop).Source
$ev = 'D:\CrewDesk\target\r14-verification'
New-Item -ItemType Directory -Force -Path $ev | Out-Null
$originalExe = '<verified absolute original Crew executable>'
$originalHash = '<independently verified SHA-256>'
$prep = @(
  @{exe=$cargoExe; args=@('+1.96.1','fmt','--all','--check'); timeout_seconds=1800},
  @{exe=$cargoExe; args=@('+1.96.1','clippy','--locked','--workspace','--all-targets','--','-D','warnings'); timeout_seconds=3600},
  @{exe=$cargoExe; args=@('+1.96.1','build','--locked','--workspace','--bins'); timeout_seconds=3600}
)
$prep | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 (Join-Path $ev 'prep.json')
pwsh -NoProfile -File scripts/crewdesk_guarded_checks.ps1 -ProjectRoot D:/CrewDesk -CommandsJson "$ev/prep.json" -EvidenceRoot $ev -RunName prep-001 -OriginalExe $originalExe -OriginalExeSha256 $originalHash
```

Stop on any nonzero exit, failure, truncation that obscures results, guardian block, or missing package sibling. Check fresh hashes of the package binaries. Next use the actual post-integration test names: the sidebar namespace is known; discover the subagent lifecycle/adapter tests from the candidate diff and test listing rather than guessing a filter. Require positive counts and verify each acceptance property is exercised. Example known focused run and full suite (adjust the fresh run names and add candidate-specific test commands before execution):

```powershell
$bin = 'D:\CrewDesk\target\debug'
Get-Item "$bin\crewdesk-hub.exe", "$bin\crewdesk-cli.exe", "$bin\crew.exe"
Get-FileHash -Algorithm SHA256 "$bin\crewdesk-hub.exe", "$bin\crewdesk-cli.exe", "$bin\crew.exe"
$suiteLog = Join-Path $ev 'full-suite-001.log'
$suiteCommand = '& "D:\CrewDesk\docs\team\codex-round9\ci_env_test.ps1" -Root "D:\CrewDesk" -Out "' + $suiteLog + '"; exit $LASTEXITCODE'
$checks = @(
  @{exe=$cargoExe; args=@('+1.96.1','test','--locked','--lib','desktop_acme::sidebar'); timeout_seconds=1800},
  @{exe=$pwshExe; args=@('-NoProfile','-Command',$suiteCommand); timeout_seconds=7200}
)
$checks | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 (Join-Path $ev 'checks.json')
pwsh -NoProfile -File scripts/crewdesk_guarded_checks.ps1 -ProjectRoot D:/CrewDesk -CommandsJson "$ev/checks.json" -EvidenceRoot $ev -RunName checks-001 -OriginalExe $originalExe -OriginalExeSha256 $originalHash -PackageBin $bin
```

Inspect both guardian receipts and numbered stdout/stderr, full suite output and all `test result:` counts. Zero discovered, all ignored, skipped, missing tools or truncated evidence is NOT_RUN/BLOCKED, not PASS. Check no owned test descendants survived; preserve a retained guardian block for lead recovery. The full suite command is `cargo +1.96.1 test --locked --workspace --no-fail-fast` inside the private runner. Report failure details rather than rerunning unchanged. Capture scoped subagent and CLI integration test names and results separately, including duplicate events, correct parent/child association, unknown/idle/disconnect persistence, completion isolation, incremental/bounded content and text treated as data.

### Private local alternative after an absence preflight

Only after the lead reviews the absent-original observation and confirms it satisfies the current brief, run the following in a **new, disposable PowerShell 7 process**. Record actual source fingerprint, the complete read-only process inventory before/after, owned descendants, command logs and exit codes; stop on a changed inventory, unrelated survivors, failure or an ambiguous observation. Do not terminate any process that was not created for this run. The script resets environment only in its own shell, creates a unique private directory and leaves the actual Windows `USERPROFILE` intact. It does not itself implement the pre/post observer and cannot claim a guardian PASS.

```powershell
Set-Location D:\CrewDesk
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $HOME '.rustup' }
$private = Join-Path (Resolve-Path 'target').Path ('r14-private-' + [guid]::NewGuid().ToString('N'))
foreach ($n in 'home','roaming','local','plugins','tmp','xdg-config','xdg-data','xdg-cache','codex','claude','opencode') { New-Item -ItemType Directory -Force (Join-Path $private $n) | Out-Null }
Get-ChildItem Env: | Where-Object { $_.Name -match '^(CREW|CREWDESK|TMUXLIKE)' } | ForEach-Object { Remove-Item -LiteralPath "Env:$($_.Name)" }
$env:CARGO_HOME=$cargoHome; $env:RUSTUP_HOME=$rustupHome
$env:HOME=Join-Path $private 'home'; $env:APPDATA=Join-Path $private 'roaming'; $env:LOCALAPPDATA=Join-Path $private 'local'
$env:TEMP=Join-Path $private 'tmp'; $env:TMP=$env:TEMP; $env:TMPDIR=$env:TEMP
$env:XDG_CONFIG_HOME=Join-Path $private 'xdg-config'; $env:XDG_DATA_HOME=Join-Path $private 'xdg-data'; $env:XDG_CACHE_HOME=Join-Path $private 'xdg-cache'
$env:CODEX_HOME=Join-Path $private 'codex'; $env:CLAUDE_CONFIG_DIR=Join-Path $private 'claude'; $env:OPENCODE_DB=Join-Path $private 'opencode'
$env:CREWDESK_HOME=$env:HOME; $env:CREWDESK_SOCKET='crewdesk-r14-' + [guid]::NewGuid().ToString('N') + '.sock'
$env:CREWDESK_CONFIG=Join-Path $private 'config.toml'; $env:CREWDESK_STATE=Join-Path $private 'state.json'; $env:CREWDESK_PLUGIN_HOME=Join-Path $private 'plugins'
$env:CREWDESK_INBOX_STORE=Join-Path $private 'inbox.json'; $env:CREWDESK_MACHINES=Join-Path $private 'machines.json'; $env:CREWDESK_LOG=Join-Path $private 'crewdesk.log'
$env:CREWDESK_SESSION_ROOTS='[]'; $env:CREWDESK_NATIVE_NPM_BINS='[]'; $env:CREW_SOCKET='crewdesk-guard-' + ($env:USERNAME -replace '[^a-zA-Z0-9_-]', '_') + '.sock'
$env:CARGO_TARGET_DIR='D:\CrewDesk\target'; $env:CREWDESK_TEST_PACKAGE_BIN='D:\CrewDesk\target\debug'
$env:PATH=$env:CREWDESK_TEST_PACKAGE_BIN + ';' + $env:PATH
rustup run 1.96.1 rustc --version
cargo +1.96.1 --version
cargo +1.96.1 fmt --all --check *> (Join-Path $private 'fmt.log'); if ($LASTEXITCODE -ne 0) { throw 'fmt failed' }
cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings *> (Join-Path $private 'clippy.log'); if ($LASTEXITCODE -ne 0) { throw 'clippy failed' }
cargo +1.96.1 build --locked --workspace --bins *> (Join-Path $private 'build.log'); if ($LASTEXITCODE -ne 0) { throw 'build failed' }
Get-Item "$env:CREWDESK_TEST_PACKAGE_BIN\crewdesk-hub.exe", "$env:CREWDESK_TEST_PACKAGE_BIN\crewdesk-cli.exe", "$env:CREWDESK_TEST_PACKAGE_BIN\crew.exe" -ErrorAction Stop
cargo +1.96.1 test --locked --lib desktop_acme::sidebar *> (Join-Path $private 'sidebar.log'); if ($LASTEXITCODE -ne 0) { throw 'sidebar tests failed' }
& 'D:\CrewDesk\docs\team\codex-round9\ci_env_test.ps1' -Root 'D:\CrewDesk' -Out (Join-Path $private 'suite.log')
if ($LASTEXITCODE -ne 0) { throw 'full suite failed' }
```

Add separately identified positive-count focused controller/lifecycle tests and any relevant offline Node adapter tests from the final candidate and contract; fixture and support-matrix coverage is mandatory even if broad suite succeeds. Preserve the isolated shell's `$private` evidence location before closing it. Inspect test totals and raw outputs; do not infer GUI, external-controller, or hosted-CI results from local fixtures.

## Controller and fallback acceptance

- **Settings:** select and persist the validated model and effort; restart only the private fixture if needed and verify readback. Local/default and settings/status reads issue zero external model calls. Reject invalid configuration without storing secrets or changing global settings.
- **Plan then dispatch:** submit a natural-language task with explicitly selected agents, workspace and write scopes. Review the proposed assignments, dependencies and scopes before the explicit start action; verify no work dispatches before start. Reject unknown agents, invented commands/providers/scopes or out-of-scope assignments. Observe bounded concurrency, dependency ordering and scoped actual dispatch on deterministic offline fixtures.
- **Mediated communication:** structured reports reach only permitted dependent tasks. Inspect each message's task ID, source and target, and confirm no implicit cross-task delivery. Verify failure, pause and stop are visible, cannot silently approve agent prompts, and respect limits on time, rounds and message size. Text is data, never an executable instruction merely because it appears in a transcript.
- **Optional controller:** exercise no config, unavailable adapter, offline, timeout, malformed response, mid-run failure and recovery. Show the unavailable reason and fallback mode; verify existing direct terminal use, manual pane dispatch and agent communication still work with task ownership and execution state intact. An unknown dispatch outcome requires status inspection before any retry. Recovery requires explicit operator action and must not replay completed work. Confirm no silent paid provider/model fallback and no claim that an external controller ran when local routing handled the task.
- Record fixture command, test names/counts, exit, event/log evidence and status for each item. No actual paid inference, credential reads, global settings changes or dispatch into the owner's panes. Real external-provider behavior remains NOT_RUN unless separately authorized and observed.

## Native acceptance on Windows

After candidate binaries are built, use the documented `agent-desktop` and `agent-desktop-windows` skills and capability checks. Run a **separate** GUI and private daemon with fresh `CREWDESK_SOCKET=crewdesk-r14-<unique>.sock`, private HOME/APPDATA and empty agent/session roots. Pre-record the owned process identities and endpoint; never attach to, stop, restart or alter the owner's GUI/daemon. Use deterministic explicit lifecycle fixtures and no real credential reads or paid model calls. Close only owned GUI/daemon and check owned processes and endpoint after the exercise; retain any survivor for lead inspection.

1. Set the actual window to 720×440, capture actual native pixels and verify every sidebar action and empty state is reachable with relevant scrolling/keyboard/pointer input.
2. In a real terminal, start a supported deterministic child lifecycle; observe the floating read-only content and verify typing remains in the parent terminal. Start two distinguishable children, complete one, and observe only its view closes. Exercise duplicate event, idle, unknown and disconnect without completion. Confirm transcripts cannot execute or forward approval. Capture screenshots/trace and timings or event records sufficient to establish interactions, not screenshots alone.
3. Exercise the agent-facing explicit parent/child event path and record the actual adapter support matrix (automatic, explicit events, unavailable) with proof for each tested CLI. Source-level fixtures cannot establish universal live support. Record Human / Agent / Control separately. If safe native fixtures or supported GUI control are unavailable, mark the corresponding acceptance NOT_RUN and explain why.
4. In the isolated GUI, select controller model/effort, choose workspace and agents, enter a task, inspect the plan and explicitly start a deterministic fixture. Observe progress, routed messages and pause/stop. Repeat with unavailable controller and verify the visible fallback explanation plus direct manual workflow. Document how absence of duplicate dispatch and explicit recovery were observed.

## Handoff report

```text
Agent Role: Tester / verification
Instruction File: agents/tester/AGENTS.md
Assigned Task: R14 verification planning
Files Modified: docs/team/r14-usability-subagents/verification-plan.md
Tests Executed: None (planning only)
Verification Results: NOT_RUN; no candidate or live guardian action tested
Unresolved Issues: Fresh process preflight and approved absence observer, integrated candidate, package/process safety, scoped child/controller tests, actual GUI, independent review and hosted CI remain unverified.
Handoff Notes: Execute after integration; preserve isolated evidence and pass candidate-bound results to the nonauthor reviewer.
```
