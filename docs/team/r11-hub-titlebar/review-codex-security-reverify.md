# Security re-verification independent review

Scope: one bounded review of N1–N4 from the final `lead-codex.md` section and `review-sonnet-security.md` Re-verification. The preceding security approval predates N1 and is not used as evidence that N1 was fixed. Reviewed production: `src/net/{devices,pairing,limits,permissions,cli}.rs`, `src/net/server/mod.rs`; reviewed regressions: `tests/lan_server.rs` and in-module tests; documentation: `docs/crewdesk-hub.md`. Cargo files remain unchanged. No production edits, Git operations, Cargo/test execution, live-daemon actions, external model calls, tool-configuration changes or reviewer chain were performed by this reviewer. Only this report is writable.

Disposition: **APPROVE for this bounded N1–N4 follow-up**. Scoped source, affected fixes and completed central evidence are reviewed below; no open scoped finding remains.

## N1–N4 disposition

| Item | Current behavior and evidence | Disposition |
| --- | --- | --- |
| N1 credential check before admission/IPC | `devices.rs:285–334` computes a constant-time token comparison or calls the read-only pairing-proof check under the existing LAN lock. It does not touch last_seen, decrement a pairing budget, save credentials or create a device. `server/mod.rs:575–643` rejects failed/error preflight before `limits.authenticate`, authenticated-slot marking and `connect_local`. Bad token/proof paths therefore cannot receive the authenticated-capacity/IPC `Busy` result or enter the local bridge. Actual TLS tests inspect the IPC fixture's connection count and test invalid credentials while authenticated capacity is full. | RESOLVED |
| N1 failed-proof accounting | `pairing.rs:99–151` separates proof verification from `record_rejection_at`. The rejection-accounting path cannot issue a credential; it only records a failed attempt/expiry and preserves a proof that became valid before accounting. `serve` invokes it only on failed preflight; the public `authenticate_at` convenience wrapper retains accounting for direct callers. Actual TLS regression verifies attempt counts decrease with zero IPC connections and a later correct proof succeeds. | VERIFIED |
| N1 commit race and F3 preservation | After successful preflight, `serve` reserves capacity and proves local IPC availability before `authenticate_for_server_at` rechecks the token/current pairing under the storage lock. A revoked token or consumed/replaced/expired pairing rejects before credential creation. Rejected stale pairing commit is read-only, including replacement-code attempts. Existing registry save/pair-removal rollback remains in the committed transaction. Tests verify preflight exact bytes/mtime, one winning commit, no orphan device on the losing commit, revocation recheck, and unchanged replacement-code bytes. Existing actual-TLS capacity/missing-IPC tests retain strict unchanged pairing/device-file assertions. | VERIFIED |
| N2 separate looser budget | `limits.rs:137–177` keeps separate known-failure and unknown/revoked-ID queues per IP: five known failures within 60s produce a 300s block; 30 unknown/revoked failures within 60s produce a 60s block. Later connections are closed by the existing begin gate. Both unknown/revoked IDs retain Unauthorized wire rejection. Known-bad and unknown counters do not merge. Threshold/window-expiry, actual 30-retry throttling and healthy-device-after-old-five-revoked-retries tests pass. The discovered block-shortening issue is resolved below. | RESOLVED |
| N3 actionable safe manual repair | `permissions.rs:63–94` reports the exact affected path, exposure/rotation/re-pair guidance and an explicit System32 Windows PowerShell command. The command replaces only the selected file/directory DACL with protected current-user/SYSTEM rules; it contains no owner operation and is never executed by the error path. Path data is now emitted as decimal UTF-16 units and reconstructed with `-join [char[]]@(...)`, so apostrophes/smart quotes/semicolon text never enter script syntax. The actual fixture executes the printed command on directory and file paths containing that text, verifies current-owner/private ACL acceptance, unchanged parent SDDL and unchanged file bytes, and asserts no injected marker was executed. | RESOLVED |
| N3 empty unsafe directory | Author found that `lan enable` wrapped an unsafe empty LAN directory's error with a context that hid the actionable cause. `cli.rs:64–65` now includes the complete permission error text. Real CLI regression requires failure, exact path/PowerShell/re-pair guidance, and no lan.toml/key.pem creation. No automatic ACL/owner repair is added. | RESOLVED |
| N4 elevated ownership limit | `docs/crewdesk-hub.md:33,50–52` instructs normal, non-elevated enable/repair, explains Administrators-owned objects may later be refused, and states owner logic is not changed automatically. Existing ownership verification remains fail-closed. This does not claim the DACL-only repair changes an incorrectly owned object's owner. | DOCUMENTED |

## Findings returned to implementation and affected recheck

| Finding | Concrete trigger, author reproduction and fix | Final result |
| --- | --- | --- |
| R1: unknown threshold shortened a stronger block | Initial `record_failure` unconditionally replaced blocked_until. Sequence: 29 unknown rejections, five known-bad failures setting 300s, then one request accepted before the block reaches the unknown threshold and replaces it with 60s. `evidence/reverify-limit-red.log` fails the exact shortening assertion. Current code uses `existing.max(Some(proposed))`; deterministic regression models that in-flight sequence and verifies the block remains through 300s and expires at 301s. | RESOLVED; affected source rechecked; regression PASS in net-complete |
| R2: manual repair path became PowerShell code | Initial path quoting doubled only ASCII apostrophes. The valid fixture component `repair's lan’; Write-Output N3_INJECTED; #` closes the printed string at U+2019 and executes the marker when pasted. `evidence/reverify-repair-red.log` fails `repair path executed as code`. Numeric UTF-16 reconstruction now excludes all path characters from script syntax; the fixture tests both directory and file repair and retained parent/owner/data safeguards. | RESOLVED; affected source rechecked; regression PASS in net-complete |

Both findings were sent directly to main; no review restart or second reviewer was used. The additional empty-directory context fix was reviewed only in its affected CLI/error/test path. Findings.json equivalent for the final scoped candidate: `[]`.

## Evidence and limits

All execution below belongs to main's isolated runner. This reviewer directly inspected source, tests, logs and hashes; no independent test execution is claimed.

- `reverify-red.log`: three original N1/N2 regressions fail, including two invalid local IPC connections, invalid credentials receiving Busy and 30 unknown retries remaining unthrottled.
- `reverify-acl-red.log`: original unsafe-ACL error omitted the exact path.
- `reverify-server.log`: intermediate **FAIL**, 25 passed / 1 failed, because the authentication-event marker was missing; the source marker was restored and the assertion retained.
- `reverify-limit-red.log`, `reverify-repair-red.log`, `reverify-enable-red.log`: exact R1/R2/empty-directory defects reproduced before their fixes. These remain FAIL evidence, not passing runs.
- `reverify-net-complete.log`: **46 passed / 0 failed / 0 ignored**, 1.17s, including final R1/R2 fixes; main reports exit 0. The sessions filtered group contains zero tests and is not additional behavioral evidence.
- `reverify-server-complete.log`: **27 passed / 0 failed / 0 ignored**, 11.11s, including the empty-directory CLI error; main reports exit 0.
- `reverify-fmt.log`: main-observed exit 0 for `cargo +1.96.1 fmt --all --check`; empty output alone is not treated as proof.
- `reverify-clippy.log`: successful completion in 12.90s; main-observed exit 0 for `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`.
- **`full-suite-4.log`: reviewer independently summed all 30 completed result blocks: 1318 passed / 0 failed / 6 ignored / 0 filtered.** Main lib is 1189 passed / 5 ignored in 28.82s; LAN server is 27 passed in 10.51s. Main directly observed session 92683 return `exit=0`, outer exit_code=0. The unchanged isolated `docs/team/codex-round9/ci_env_test.ps1` invokes `cargo +1.96.1 test --locked --workspace --no-fail-fast` under private home/config/data/temp roots and a unique socket. Both doc-test groups have zero tests and add no behavioral evidence. Ignored tests remain ignored, not PASS. This is direct log inspection, not a reviewer rerun.

The candidate is a shared uncommitted working tree. The previously recorded base HEAD is `e9def560c43eac0738d21d6de1911dd59b4e9f2f`; no Git query was run for this follow-up. The reviewer independently matched all **10 entries** in `evidence/security-reverify-candidate-sha256.txt` against disk (read-only hash check exit 0). Manifest SHA256 `426f237995913d13da01d83294dec3d13a16f59e5070651d71c53dd4ed140e90`. Both Cargo hashes match the preceding security candidate.

```text
ac41c30096edf449d526f1af1a60cc0c4b5c596db40d1752fc57d2b9049bf420  src/net/devices.rs
78c943d9f7dca94a9126ffb020a958ddfbf7c6aed0d4751257f2c36e282fc895  src/net/pairing.rs
ab25d813728c25193de7d34b990d89a2c83fdfb6779e984b2744b0268cb8b8b3  src/net/limits.rs
32d05d64d31cdab8b4aead38306d1048c0f37e78b8164f8a2f9c5cbf153bd3cd  src/net/permissions.rs
2e7e8683a898ce9bfd088cdd8159755f0fb3fc25bc13fabf80d72d279dc07123  src/net/server/mod.rs
8301a0d8c59b2ffe4e29f57f17e8dff717b35fcab0acf35b5e9a99b6f62c26a2  src/net/cli.rs
4d7d2b7ecd1435f467c154d3f3797e0e404f9c8f4b9210bcf1e20cecbde3b0c6  tests/lan_server.rs
9b99800cc1d37a72405135a5b59b671ee215e3b5ef98307924f5daf376cc69d6  docs/crewdesk-hub.md
76d8be221d5cab832fdfa23ba94b1bbc64b2e8d23242ede929b5b2dee151feb0  Cargo.toml
2d68686508f6811fcdec12f1463a45582c2184aea942b416e374aae08074a2d0  Cargo.lock
1b7382decc77c938fc288ef51b9d6bb295ef1b6d6f3f2fae5789b34a38903f6d  evidence/reverify-net-complete.log
8a58e4fffed7ee4c1441da85fb599d2dbdf501d0fc28d2a2030ca2e5bfd0c999  evidence/reverify-server-complete.log
1e94cc3dd409d280178df08d9c14df5df9c31fc9b89ec57668e799ab42aea017  evidence/full-suite-4.log
```

Odin calls for this scoped follow-up (before the affected fixes; final code was rechecked directly):

1. `find_symbol(crewdesk, src/net/devices.rs, verify_at, limit=5, include_body=false)` — real LSP returned verify_at, successful_documents=1, backend_errors=[], not truncated; trace `3df4fba0-1bd4-4074-86c0-f62e3a1cf8ad`.
2. `find_symbol(crewdesk, src/net/permissions.rs, private_error, limit=5, include_body=false)` — real LSP returned private_error with the same success/error/truncation status; trace `8485d8af-9087-4df2-9c8a-4756f4f7ae10`.
3. `find_symbol(crewdesk, src/net/limits.rs, record_failure, limit=5, include_body=false)` — real LSP returned impl Limits/record_failure with the same status; trace `6a25492c-8293-4647-8658-796add858836`.

Human: manual error/recovery text and normal-shell ownership guidance reviewed. Agent: credential-order, commit-race, budgets and final candidate hash review PASS. Control: no unauthorized production/ACL/owner/service/Git changes by reviewer. Native GUI, live user daemon, real account logins, hostile-user live attack, Unix/Linux/Armbian/aarch64 runtime, hosted CI and packaging/deployment are NOT_RUN by this reviewer. Prior accepted relay limitations remain documented and are outside N1–N4.

```text
Agent Role: Reviewer (independent, read-only)
Instruction File: AGENTS.md; agents/reviewer/AGENTS.md; lead-codex.md re-verification section; review-sonnet-security.md Re-verification; parent scoped assignment
Assigned Task: One N1–N4 security candidate review and affected recheck of confirmed findings
Files Modified: docs/team/r11-hub-titlebar/review-codex-security-reverify.md only
Tests Executed: None by reviewer; independently inspected isolated evidence and verified 10 candidate hashes, hash-check exit 0
Verification Results: PASS bounded review; net 46 and server 27 PASS; full-suite-4 1318 passed, 0 failed, 6 ignored; main observed runner/fmt/clippy exit 0
Unresolved Issues: No open scoped finding; ignored tests and unrun native GUI/other-platform/real-account/hosted-CI checks remain separate
Handoff Notes: Main/lead owns final author report and overall acceptance; no additional reviewer or production changes needed by this review
```

APPROVE
