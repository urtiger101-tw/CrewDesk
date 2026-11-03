# W1-A validation and recovery record

The safety foundation is implemented locally; full product/UI acceptance remains NOT_RUN. Source base a56b20d, foundation commits c5a6945 and 579f96d. The private CrewDesk origin is the only authorized push target. Original Crew protection remains endpoint crew-eda.sock plus original data/executable roots; every Windows runtime check is wrapped with read-only before/after doctor identity.

## Preserved failures and fixes

- Windows windows-w1a-579f96d: fmt and clippy passed; library tests 614 passed /22 failed /3 existing ignored. The failed paths could not resolve Windows roaming data because the guardian had faked USERPROFILE. That also hid real protected roots. Native KnownFolder diagnostics isolated this behavior; no original daemon cause is inferred.
- Linux w1a-579f96d: fmt/build/clippy passed; tests failed in two plugin help assertions still expecting the old CLI name. Three obsolete assertions now name crewdesk-cli; side-effect checks remain.
- knownfolder-fresh-08 is overall FAIL: native nested-child measurements completed, but the parent diagnostic had an exit$exitCode spelling error. Its raw data and first error are preserved. Lead acknowledgment confirms unchanged original identity; no product daemon test ran in that diagnostic.
- Profile repair validates USERPROFILE against OS FOLDERID_Profile before protected KnownFolder discovery. Children preserve OS identity; HOME and explicit CREWDESK paths isolate product data. Guardian derives protected roots through KnownFolder and precreates private roaming/local directories. Native-startup regression covers missing and redirected USERPROFILE before command dispatch.
- profile-build-09 PASS: synthetic guardian selftest plus CLI/guard build. Each before/after original identity remained PID9096, start1793676791959, a56b20d release executable.
- profile-focus-10: 637 library tests passed /1 failed /3 ignored. All prior KnownFolder failures resolved. Remaining fixture compared D:\... and extended canonical \\?\D:\... PATH spellings literally; it now compares canonical directory identities, preserving the guard and success assertions. First failure and recovery acknowledgment retained.

## Independent reviews

The previous whole Rust/process/namespace source review remains valid for unchanged files. Narrow profile Rust review approved 0 CRITICAL/HIGH (w1-profile-rust-review.md); separate guardian delta review approved 0 CRITICAL/HIGH, frozen script SHA D547C4AB33F56EA49FBBAEDA74B4BBCCB26AB34C020E186CC73C98791D6BC25C. Reports and exact source hashes are in target/crewdesk-evidence. Mechanical or test-only deltas receive only affected checks, without restarting full reviews.

## Remaining wave evidence

Pinned Rust1.96.1 Windows fmt/clippy/test and WSL portable build/test on the profile-fix commit are pending at this record's source commit. No push or GUI acceptance is inferred. Subsequent exact receipts and results are appended to log147. Session index, versioned grid and GUI/sidebar authors work in disjoint worktrees; none executes the original daemon, real sessions, paid providers or Sigma prompts.

Follow-up: windows-w1a-9e51a39 fmt/clippy and all638 library tests passed; client_nesting stale-restart fixture then failed because absent process capture was treated as uncertain nesting. The narrow process_descends_from correction distinguishes absent PID (false) from unreadable present identity (None), retaining pinned ancestry/birth checks. Non-author affected review approved 0CRIT/HIGH. nesting-focus-11 passed both client nesting cases,6 namespace cases and7 plugin/path cases under unchanged original9096 guardian. Linux9e51a39-2 fmt/build/clippy/fulltests all PASS; the first Linux launch only lacked Cargo PATH and is retained as a preflight failure. Final whole-wave gates follow on the stale-nesting fix commit.

Follow-up hostlost-focus-12 PASS: all3 enabled host-loss tests passed,1 pre-existing ignored. The absolute profile-free PowerShell fixture path now uses forward slashes because the existing command tokenizer consumes backslash escapes. Its failure was before pane creation, not a loss of the protected daemon. Windows full wave a56f5a4 retained FAIL; Linux full wave a56f5a4 all4 gates PASS. Final Windows tests use --no-fail-fast to collect remaining failures in one complete pass without weakening assertions.
