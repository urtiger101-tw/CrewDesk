# Security follow-up independent review

Disposition: **APPROVE for this bounded follow-up**. No open concrete correctness or security finding was identified. This is one independent review of the fixes requested by the final security BLOCK in `lead-codex.md` and `review-sonnet-security.md`, not a new whole-project review. The reviewer authored none of the production changes.

Scope: `src/net/permissions.rs`, its module export, devices/locking/storage, pairing reads, LAN watcher/admission/CLI, TLS protocol selection on both ends, profile command validation and managed-file locking, their added regressions, the authorized Cargo feature, and F4/S1/S3/S5 documentation. The preceding eight rename assertions and earlier D/E/C behavior were not reviewed again. Production and Cargo files remained read-only; only this report was written. No Cargo/test process, live daemon, Git operation, external model or reviewer chain was started.

## Previous findings: disposition

| Item | Current source and concrete acceptance evidence | Status |
| --- | --- | --- |
| F1 disabled I/O and runtime writes | `server/mod.rs:234–356,452–477` stats configuration on the one-second reload schedule, reuses the unchanged mtime/length configuration, and parks for one second with no listener or active worker. An absent configuration returns the disabled default before acquiring the LAN lock. Only enabled mode enumerates devices/expires pairing. Runtime bytes include PID and connected count; the in-memory count gate plus `write_runtime:223` comparison prevents unchanged atomic writes. Pairing/device absent reads return empty without creating storage; CLI status reports zero without creating LAN state. Actual disabled-before/after-Drop, absent status, and unchanged-runtime timestamp regressions pass. | RESOLVED |
| F2 Windows private storage | `permissions.rs:5–58,142–275` creates/restricts only the LAN directory or requested private file, applies a protected DACL with full access for the current user and SYSTEM, and verifies owner, protected DACL, allowed ACE types/principals/masks and directory inheritance flags. Unexpected owners/principals/inheritance fail closed. `devices.rs:50–62,90–128` validates LAN storage and read files, restricts a new temporary file before writing bytes, then syncs and renames it. `cli.rs:64–65` verifies and reapplies the LAN ACL on enable. Profile writes use `with_profile_lock` and protect only the atomic managed file (`profile.rs:252–271`); no profile-parent ACL operation exists in this path. Windows ACL creation, private profile creation/replacement with unchanged parent SDDL, unsafe-existing-ACL enable refusal and listener shutdown regressions pass. Unix owner/mode 0700/0600 paths remain present; Unix execution NOT_RUN. | RESOLVED |
| F3 pairing consumed on Busy | `server/mod.rs:570–614` reserves capacity and connects local IPC before calling the serialized authentication transaction. Every worker exit releases the appropriate reservation. Capacity Busy and missing IPC return before a pairing code or device registry is changed. Both real-TLS regressions verify unchanged bytes/absence of device state. | RESOLVED |
| F5 revoked retries block shared IP | `devices.rs:288–299` computes the token hash and constant-time comparison but marks missing/revoked IDs as non-counting rejection metadata. Existing-ID wrong tokens and failed pairing remain counting failures. `server/mod.rs:609–624` uses this internal flag while preserving the wire rejection code. Actual revoked-device repeated retries leave another device on the same IP usable; existing five-failure block regression also passes. | RESOLVED |
| F6 ambiguous device names | `devices.rs:213–239` prioritizes an exact device ID; multiple matching names return an error requesting a device ID before saving anything. Regression verifies exact unchanged registry bytes and one-device removal by ID. | RESOLVED |
| F7 shell quoting inputs | `profile.rs:73–89` rejects all `char::is_control` characters and U+2018–U+201B in command and args. Managed/config profiles run through `validate_all`; profile CLI validates before persisting. Existing ASCII-apostrophe escaping is retained for PowerShell and POSIX. New command/arg control and smart-quote regressions and valid ASCII-apostrophe regression pass, alongside existing resolution/quoting tests. | RESOLVED |
| F8 firewall path | `cli.rs:81–99` converts verbatim drive and UNC executable spellings to ordinary Windows path text for the manual firewall hint. Actual CLI firewall-hint regression passes. No firewall command is executed by the feature. | RESOLVED |
| S2 TLS 1.3 only | Server `tls.rs:78–82` and client `client/mod.rs:184–190` explicitly select only TLS13. Actual TLS1.2-only peer denial tests pass on both ends, while normal TLS bridge tests pass. | RESOLVED |
| S7 last_seen writes | `devices.rs:14,302–306` writes last_seen/last_ip only after at least 60 seconds since the saved timestamp. Regression authenticates repeatedly inside the minute, compares exact bytes and mtime, then verifies the boundary update. | RESOLVED |
| S8 hung storage lock | `devices.rs:15,64–86` uses `try_lock` with a one-second deadline, returning a timeout instead of waiting indefinitely. Watcher load failure closes the listener and active controls. Actual held-lock connection/listener shutdown and serialization/timeout regressions pass. The initial 250 ms contention failure was fixed to one second and is not relabeled as a passing run. | RESOLVED |
| F4/S1/S3/S5 accepted limits | `docs/crewdesk-hub.md:40–48` explains that pairing can succeed only on submissions 1–4 and the fifth invalidates the code, rogue first-fingerprint offline brute-force risk, paired-device access to profile env through commands, and the unverified local-relay ACL/Linux abstract-socket exposure. | DOCUMENTED |

## Verification and provenance

The reviewer directly read source, tests, red/green logs and the unchanged isolation harness; no independent test execution is claimed. Main owns all Cargo execution. Red logs inspected include ACL, profile input, profile ACL wrong-parent-lock, Busy pairing/revoked retry, and TLS/client/firewall failures. They establish failing regressions; an intermediate file called `security-lib-green.log` actually ends **FAILED: 1182 passed / 1 failed / 5 ignored** at the superseded 250 ms lock limit. Its 11 profile tests passed, including parent-ACL preservation. Its overall status remains FAIL in this review.

Current evidence:

- `evidence/security-net-green.log`: 40 passed, 0 failed, 0 ignored; includes the corrected lock serialization/timeout and client TLS denial. Main observed exit 0.
- `evidence/security-server-green.log`: 22 passed, 0 failed, 0 ignored, 11.08s. Main observed exit 0.
- `evidence/security-fmt.log`: empty successful formatter output; exit 0 is main-observed, not inferred from file emptiness.
- `evidence/security-clippy.log`: final successful build, 23.34s; main reports the exact `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings` invocation and exit 0.
- **`evidence/full-suite-3.log`: reviewer independently summed all 30 completed result blocks: 1307 passed, 0 failed, 6 ignored, 0 filtered.** Main lib is 1183 passed / 5 ignored in 27.44s, sessions lib 16 passed, and LAN server 22 passed in 10.46s. Both doc-test groups have zero tests and add no behavioral evidence. Main directly observed session 7440 return `exit=0`, outer exit_code=0. The ignored tests remain ignored, not PASS. Command: unchanged `ci_env_test.ps1`, invoking `cargo +1.96.1 test --locked --workspace --no-fail-fast` under private home/config/data/temp roots and a unique socket.

The candidate is a shared uncommitted working tree, not an immutable review commit. The previously recorded base HEAD is `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; no Git query was run for this follow-up. The reviewer independently computed current hashes and then matched **all 17 entries** in `evidence/security-candidate-sha256.txt` against disk (read-only hash-check exit 0). That manifest includes all scoped source, tests, Cargo files, docs and the preserved rename assertions. Manifest SHA256: `ea5935bc29d6ea0c27069ad4fc69a0d9e7aab461b523a3af1db28f455feca41e`.

Selected exact SHA256 anchors:

```text
1649ae89038174e6409635a45eed6a651bf34e48045a7eb3b7768dbeee0d819f  src/net/permissions.rs
cd4b754bcd83dfc905cb38f86346b9ecfa95da61de8c853b64ecd713c225c6c9  src/net/devices.rs
f0f2193ccbe1b5e9e8af8a05d90f2eb9e02b8e08e42dbeb140d002e071848440  src/net/server/mod.rs
76b531eb7f2edbf761e918381377d1c75e62800de87c0a79371edc8935afb5ad  src/profile.rs
76d8be221d5cab832fdfa23ba94b1bbc64b2e8d23242ede929b5b2dee151feb0  Cargo.toml
2d68686508f6811fcdec12f1463a45582c2184aea942b416e374aae08074a2d0  Cargo.lock
40feeac1e76e8d124facd89c7b15cffba4c7cf73e0287768c95d0948524fee6f  evidence/full-suite-3.log
505e249148b5c0150b1f5765ece836194f1a0ca8f290cb1be4a0f05597784ada  evidence/security-net-green.log
1751e206f06503bb7ceabb0198217a3f1d7b747649c2617d0b351b3f263abfc5  evidence/security-server-green.log
65852b55fef5524ef581f26daee7f159f25d04f3a9dcf4936a8addbbfe42bdf0  evidence/security-clippy.log
```

Cargo.lock matches the supplied unchanged hash. The only authorized Cargo.toml follow-up change is the `Win32_Security_Authorization` feature; the current 0.7 version, Acme revision and pre-existing vt100 vendor patch remain untouched by review.

## Odin calls and limitations

1. `find_referencing_symbols(crewdesk, src/net/permissions.rs, verify_private)` — returned `LockedLan::read_optional`, `ensure_lan_dir` and `restrict_private` references; trace `e7a00e51-540b-46e3-b950-deffe5863e71`.
2. `find_referencing_symbols(crewdesk, src/net/devices.rs, authenticate_for_server_at)` — returned the public wrapper reference only; trace `ae6933b2-96cb-4f2e-bbd0-748693cd8379`. This result is not claimed as a complete caller graph; the server caller/order was verified directly in source.
3. `find_referencing_symbols(crewdesk, src/profile.rs, AgentProfile/validate)` — BACKEND_ERROR, expected exactly one symbol, found 0. Corrected the name using the following lookup.
4. `find_symbol(crewdesk, src/profile.rs, validate, limit=10, include_body=false)` — real LSP returned `impl AgentProfile/validate` and `validate_all`, backend_errors=[], not truncated; trace `f44dcd08-0839-4201-acc3-091eba240bba`.
5. `find_referencing_symbols(crewdesk, src/profile.rs, impl AgentProfile/validate)` — returned CLI run, validate_all and schema-test references, not truncated; trace `7548ffbf-c1c9-46fc-8560-30a354017e83`. Source inspection independently traced config/managed loading and resolution.
6. `call_hierarchy(crewdesk, src/net/server/mod.rs, position={line:510,character:3}, outgoing)` — BACKEND_ERROR `External path is not authorized`; no call graph result was available and none is claimed. No configuration or authorization change was attempted.

No live same-machine hostile-user attack was executed. Unix/Linux/Armbian/aarch64 runtime, native GUI interaction, real account logins, hosted CI, and packaging/deployment are NOT_RUN by this reviewer. Human: scoped CLI guidance and documented trust limits checked. Agent: source/test/log/hash review PASS within the authorized scope. Control: permission/fail-closed paths and independent read-only boundaries checked; accepted relay/account limits remain explicit. No new findings file was authorized; findings.json equivalent is `[]` in this report.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; lead-codex.md final security BLOCK; review-sonnet-security.md; bounded parent assignment
Assigned Task: One scoped independent review of the security follow-up fixes and regressions
Files Modified: docs/team/r11-hub-titlebar/review-codex-security-fixes.md only
Tests Executed: None by reviewer; independently inspected red/green/full-suite evidence and verified 17 candidate hashes, hash-check exit 0
Verification Results: PASS bounded source/evidence review; current full suite 1307 passed, 0 failed, 6 ignored; main observed exit 0, fmt and full clippy exit 0
Unresolved Issues: No open scoped finding; six ignored tests and unrun native GUI/other-platform/hosted-CI/real-account checks remain separate
Handoff Notes: Main/lead owns final author report and overall acceptance; no production/Cargo/Git/live-daemon changes or external model use by reviewer
```

APPROVE
