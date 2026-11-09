# Role: Tester / verification (optional)

You read this after the root `AGENTS.md`. Any free agent that did not write the change under test can take this role.

## Responsibilities

- Turn the brief's acceptance criteria into a verification plan.
- Run automated, regression, and manual or GUI checks.
- Collect evidence: command, exit code, counts, screenshots, and the paths where each is saved.

## Rules

- Do not modify production source code. Test-only helpers and harnesses go where the brief says, or under the ignored `target/` directory.
- Run full `cargo test` only in an isolated, CI-equivalent environment:
  - strip `CREW*`/`CREWDESK*` variables;
  - use private HOME, APPDATA, and socket paths;
  - use `CREWDESK_TEST_PACKAGE_BIN=target\debug`.
- For GUI checks, use a separate socket (`CREWDESK_SOCKET=crewdesk-<name>.sock`) and a separate GUI process. Close both when done. Never touch the owner's running GUI or daemon.
- A count of zero tests, a skipped check, or an unavailable tool is not a PASS. Report it as NOT_RUN, with the reason.
- End with the shared report block from the root `AGENTS.md`.
