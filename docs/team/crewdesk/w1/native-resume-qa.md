# Native resume probe handoff

Status: **SOURCE_ONLY; Windows runtime NOT_RUN**. This fixture is intended for
the lead's guardian-controlled Windows x64 test run. Its source and assertions
are not evidence of a passing run.

`tests/crewdesk_native_resume.rs` creates unique private temporary roots and a
private endpoint. It builds `tests/fixtures/native_resume_probe.rs` with the
configured Rust compiler into a synthetic Codex 0.166.0 Windows x64 npm package.
Only explicit fake roots and fake npm bins are configured; no real agent session
store, executable, account, or network service is used. The test starts a private
daemon with a no-profile PowerShell initial pane, sends actual Grid Resume
requests, and stops that endpoint on normal cleanup. Failed cleanup retains the
fixture directory and reports its path. A timeout can leave descendants: inspect
the guardian receipt and process identities before recovery; never use a broad
process-name kill.

The probe writes length-prefixed UTF-16 values atomically in its owned directory,
then waits for release so a short-lived pane cannot change the target of the
following request. The test checks the OS cwd by canonicalized path identity,
the complete received argv (`resume`, UUID, `-C`, canonical cwd) as exact OS
strings, private endpoint and guarded legacy environment, and synthetic
side-effect sentinels. The input cwd includes spaces, Unicode, `'`, `&`, `$()`;
Windows does not permit `"` in a path component. The strict Codex UUID format
does not permit quoting characters in the ID. The duplicate-nonce assertion
checks its original pane receipt and that only two probe records appear after
one duplicate and one fresh request, within a 500 ms observation window. The
deleted-cwd case is indexed first, removed before activation, and must return
`ResumeUnavailable` with no probe record. No claim is made about other native
profiles, arbitrary delayed process creation, installed-agent compatibility, or
provider readiness.

Run only under the reviewed `scripts/crewdesk_guarded_checks.ps1` using a fresh
evidence directory and the lead's verified original executable and SHA-256.
Set `RUSTC` to the absolute rustc.exe from the pinned 1.96.1 x64 MSVC toolchain
in the guardian's parent environment. The selected toolchain and MSVC linker/SDK
must be usable by child processes; a missing compiler or link failure fails the
test rather than silently skipping it. Include this trusted command as an entry
in the guardian command JSON (replace the absolute Cargo path):

```json
[{"exe":"C:\\Users\\eda\\.cargo\\bin\\cargo.exe","args":["+1.96.1","test","--locked","--test","crewdesk_native_resume","--","--nocapture"],"timeout_seconds":600}]
```

Use the same guardian inputs and verified `OriginalExe`, `OriginalExeSha256`,
and private evidence rules as [guardian.md](guardian.md). If this fixture fails,
record the guardian decision and child output; do not report a pass from source
inspection, compilation, a receipt alone, or a successful OS spawn.
