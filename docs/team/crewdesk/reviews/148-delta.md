# Review148 disposition — CD-SPEC-2

This is a specification correction and source audit, not an implementation PASS. Reviewed r1 spec66BD669AB7CB3ADE6DCB7DD5660C43BB97413B3E89B5C73382BD414B36C6A29C; unchanged r1 archive is target/crewdesk-evidence/spec-r1-frozen with its manifest. Current source basea56b20d, no product source/manifests changed by this revision.

|Finding|Disposition in frozen r2|Executable acceptance|
|---|---|---|
|H1 HIGH|CLI/daemon crewdesk-cli.exe; GUI verified sibling only; package bin first in childPATH; CREW_SOCKET reserved guard retained after every nested env-clear; refusal-only crew.exe guard, skills/docs use newCLI; private fakelegacy-binary fixture|NOT_RUN; first W1 foundation task, no live endpoint as fixture|
|M1 MEDIUM|Protect endpoint+roaming/local data+exe tree, not PID. Every Windows test guarded by original read-only non-autostart doctor before/after pid+start+exe; fail/stop on change/absence. Explicit private plugin/catalog/inbox roots, profile-free fixtures and ownership-safe termination first|NOT_RUN; pre/post detection tested with synthetic doctor responses, never real stop/restart|
|M2 MEDIUM|Reactive repaint only; cursor blink off or<=2Hz, suspended unfocused/minimized; unchangedindexpoll no repaint|W1 scheduling tests and actual fourpane idle measurement|
|L1 LOW|W1 capped/chunked percell snapshot; W2 measured attribute-run minor capability evaluation|W2 transport size/CPU evidence|
|L2 LOW|Deleted Claude cwd between index/activation =>Unavailable,zero launch,no fallback|Explicit synthetic session fixture|

## M1 audit and evidence boundaries

Rust source audit: audits/a56-rust-tests.md (separate Solxhigh instance), Python/installer source audit: audits/a56-smokes.md (Terraxhigh instance; lead KnownFolder addendum). No tests were executed for these audits.

1. env_clear integration helpers restore their private SOCKET/STATE/CONFIG. USER/USERNAME defaults are used only if socket override is lost; changing username is not isolation.
2. Pinned executed creation_commands_reach_new_panes_on_server_paths (test.log153) starts bare powershell.exe with no-NoProfile and cwdNone. User profile behavior is uncontrolled. Host-lost fixtures exercise process cleanup. PASS is not zero-side-effect evidence.
3. agent_detection.rs313-339 adopts descendants using PPID without birthtime; host.rs138-151 can taskkill/PID/T/F adopted survivors. An older daemon may have a historical dead-parent PID reused by a newly created fixture root; missing age check can adopt it even though daemonPID itself was never reused. This is a concrete static route, NOT evidence it happened. portable-pty retained owned HANDLE weakens the different naive fixture-root-PID-reuse claim; report distinguishes them.
4. Plugin install/agentcmd build children clear original guard variables; configured build invoking barecrew can reach defaults. Source path exists, actual baseline external build execution not established. Independent Python smoke/installer/validator steps are not invoked by standalone Cargo test; do not blame them for this test window. Most have private socket/config/state, but defaultplugin KnownFolder/PATH reads remain a separate gap.
5. Windows dirs uses SHGetKnownFolderPath; overriding APPDATA/HOME does not prove private plugin/home roots. Explicit productpath overrides are required.

Timeline receipts: before-only originalCIM09:03:50; pinnedclippyfile09:06:52–09:07:22; pinnedtestlog09:07:22.7199877–09:09:31.0355975; report148 says originalabsentby09:10:06. Filtered Application events08:58–09:11 include26PowerShell records and zeroCrew WER records (target/crewdesk-evidence/m1-audit/wer-filtered.json). Exact termination trace and historical oldparent/testroot PID linkage are unavailable. NoCrewWER does not prove no process termination; no post-test guardian existed. Cause remains UNPROVEN and earlier broad survival/isolation claim is withdrawn.

Owner restart9 observed09:28 gave39928; later owner reboot makes it historical. New read-only doctor11:40:22 observes endpointcrew-eda.sock servingPID9096/start1793676791959/exeD:/Crew/target/releases/crew-0.6.0-a56b20d-windows-x64/crew.exe. This is an observation, not permanent identity and not a test. No CrewDesk daemon tests after review/reboot; no service control or test input on the live endpoint.

## W1 authorization and ownership

Review148 explicitly says foldH1/M1, postdelta149, thenstartW1 without another fullreview. Latest owner authorizes Sol/Terraxhigh collaboration and currentp3agy as extra boundedworker. Main assigns distinct namespace and guardian ownership/worktrees, keeps process-identity fix/integration. AGY owns only synthetic fixtures in D:/CrewDesk-fixtures/crates/crewdesk-sessions/tests/fixtures/** via dedicated02 CRL. OriginalOpenCode had exited; no silent model/provider switch was made. CurrentAGY was explicitly authorized later; brief delivered, generation observed. Lead reviews/integrates, no workerGit/Cargo/daemon actions. Claude is notified only for thisH1 delta or blockers going forward.
