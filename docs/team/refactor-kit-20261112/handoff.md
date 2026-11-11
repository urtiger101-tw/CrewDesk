# CrewDesk refactoring and fixes — handoff

Completed source work on base `8ae8a243df93df70f47b0fd38ea9d65c505a3a11`. Target: existing `origin/main` of `urtiger101-tw/CrewDesk`; commit and push authorized by the owner. Release, install, service restart and merge were not part of this delivery.

## Changes and commits

```text
ba0e329 refactor: share autofocus policy construction
0c99a1a fix: allow verified Codex 0.167.1 session resumes
04fdec3 fix: preserve desktop launch directory for initial workspace
```

- Initial Local desktop workspace receives the GUI launch directory; existing workspaces and LAN defaults remain unchanged.
- Indexed Codex sessions can use the verified installed 0.167.1 native package. Exact identity/version/architecture checks and source/cwd/nonce protection remain in place; no arbitrary future-version support or shell fallback.
- Approved technique **026 Extract Function** shares three autofocus Policy constructions through one internal function. Timing, guards and ordering are unchanged; pure-refactor diff is +12/-18 across two files.

## Evidence

- Root gate: fmt, locked workspace Clippy with warnings denied, build all bins and complete isolated workspace suite all exit 0. **1614 passed, 0 failed, 6 ignored; 26 nonempty suites.**
- Independent Terra xhigh Rust review: **APPROVE**, same six source hashes; its independent check/Clippy/fmt/full suite also passed. [Review](rust-review.md).
- Two bugs reproduced before fixes. Native desktop cwd smoke confirms the first PowerShell and a native child use a Chinese/space-containing GUI launch directory, while the old build used user home. [Native evidence](native-verification.md).
- Refactor baseline and candidate each passed 17 focused tests; 81 test/fixture hashes unchanged within that isolated refactor slice. Bugfix regressions are separate. [Refactor report](autofocus-implementation.md).
- Three implementers used the owner's requested GPT-6.1 Sol/Terra xhigh in isolated worktrees, with disjoint source ownership. Source scope is six files; dependencies/public protocols/schemas are unchanged. [Plan](refactor-plan.json) · [Full verification](final-verification.md).

## Limits and retained state

Actual physical sidebar click, interactive vendor model sessions, remote hosted CI and a release installation are NOT_RUN. The native UIA tree has no actionable sidebar refs; pointer-action unit testing and native process integration testing are reported separately. Hosted workflows require manual/budget opt-in or a PR gate and were not dispatched.

The user's installed GUI/hub/wrappers were preserved. Owned test GUI/daemons exited and the desktop-control session ended. Existing untracked `scripts/cleanup-d-drive-20261108.ps1` is excluded. Isolated worktrees, patches and verbose evidence remain under ignored `target/refactor-kit-20261112/` for traceability. Rollback is per-domain revert of the listed source commits; no rollback was executed.

The final source content was hash-checked after the commits against the tested candidate. The documentation commit adds only this task's reports and does not change the tested source. Remote HEAD verification follows the authorized push and is reported separately.
