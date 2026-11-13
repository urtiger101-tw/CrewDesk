# Pane right-click copy review

Independent review by `review_copy` for the CrewDesk supervisor. I did not author either Rust change. The reviewed candidate was the working tree over `bbc9f49a463680ec078d496d8485fa4deb28fe15` on Windows. These are the exact working-tree inputs.

| Reviewed path | SHA-256 |
|---|---|
| `src/desktop_acme/host/pointer.rs` | `5f3da3bef98a83cb352ae7e12ec6b32f1e13d13bdf964704104f22200d78c7f7` |
| `src/desktop_acme/host/tests/chrome_menu.rs` | `fc0458dcf63ed58cac1bccd7360e3cac7513b4f39b6a846411c29677e04488c3` |

## Findings and acceptance

No actionable findings. This is the initial review.

- **Human.** The native pointer event supplies Shift to the Host. A plain right click over a mouse-reporting body with no nonempty local selection for that pane falls through to `pane_press`. The Host records the pressed pane and button for release. `App::pointer` clamps the coordinates, constructs the pane-addressed `GridTarget`, and retains application gesture ownership if Shift changes before release. The daemon encodes the event according to the negotiated protocol. `Press` mode intentionally emits no release bytes. [Native event dispatch](../../../src/desktop_acme/host.rs#L379), [menu routing](../../../src/desktop_acme/host/pointer.rs#L176), [pane press](../../../src/desktop_acme/host/panes.rs#L255), [release routing](../../../src/desktop_acme/host/pointer.rs#L41), [application gesture ownership](../../../src/desktop_acme/app.rs#L524), [terminal mouse encoding](../../../crates/crewdesk-proto/src/desktop_protocol.rs#L2314).
- **Human.** Shift and a nonempty local selection on the clicked pane route to its context menu. An empty selection and a selection on another pane allow application routing. Copy uses the same selection-emptiness check as the menu's enablement. Pane chrome uses its own hit actions, and tabs and plain terminal bodies retain their menu handling. The three new tests exercise ordinary press and release, Shift override, and local Copy after a Shift drag. Host already consumes Shift alone on pointer events, so Ctrl and Alt follow the same route as a plain right click. [Menu enablement](../../../src/desktop_acme/host/layout.rs#L208), [pane hit regions](../../../src/desktop_acme/terminal.rs#L75), [focused regressions](../../../src/desktop_acme/host/tests/chrome_menu.rs#L5).
- **Control.** Copy and paste shortcuts continue through `App::key` and their existing requests. The daemon still validates the target and geometry, and application clipboard requests still require the existing OSC 52 configuration, a focused window, and a visible pane. [Shortcut handling](../../../src/desktop_acme/app.rs#L251), [pointer validation](../../../src/server/desktop/action/input.rs#L60), [OSC 52 configuration](../../../src/server/pane_io.rs#L69), [clipboard focus and visibility](../../../src/desktop_acme/app.rs#L160).
- **Agent.** N/A for a new automation surface. This change reuses the existing pane input path.

## Verification evidence

| Status | Command and result | Evidence under `target/refactor-kit-20261112/runs/` |
|---|---|---|
| PASS | Reviewer ran isolated `cargo +1.96.1 check --locked --offline --workspace`, exit 0 | `right-click-review-check-33d74ac5/` |
| PASS | Reviewer ran `git diff --check bbc9f49 -- src/desktop_acme/host/pointer.rs src/desktop_acme/host/tests/chrome_menu.rs`, exit 0. Git reported LF-to-CRLF working-copy warnings. | Direct shell output |
| PASS | Supervisor ran isolated `cargo +1.96.1 fmt --all --check`, exit 0 | `right-click-format-5e675740/` |
| PASS | Supervisor ran isolated `cargo +1.96.1 clippy --locked --workspace --all-targets -- -D warnings`, exit 0 | `right-click-clippy-cc175d5a/` |
| PASS | Supervisor ran isolated `cargo +1.96.1 build --locked --workspace --bins`, exit 0 | `right-click-debug-binaries-89e93128/` |
| PASS | Implementer ran isolated `cargo +1.96.1 test --locked -p crew --lib desktop_acme::host::tests::chrome_menu`, exit 0, 21 passed | `right-click-green-6d84acd6/` |
| RUNNING | Supervisor ran isolated `cargo +1.96.1 test --locked --workspace --no-fail-fast`. Reviewer observed all three new regressions pass and the main library report 1448 passed, 0 failed, 5 ignored. The workspace process had no final exit code at review cutoff. | `right-click-workspace-tests-aa07666a/` |
| NOT_RUN | Native clipboard and live Codex GUI acceptance in this review | Supervisor owns runtime verification |
| NOT_RUN | Hosted CI in this review. Merge assumes any applicable CI requirements are satisfied and merge conflicts resolved. | `.github/workflows/ci.yml` requires explicit dispatch authorization |

Odin ran against read-only project `crewdesk`. These are all calls and their results.

| Call | Observed result |
|---|---|
| `project_analysis` with `max_evidence=3`, `sample_files=3` | Read live project structure and reported a configured Rust backend. No backend probe in this call. Trace `1e50d416-164b-422e-a97e-3d9f3ff86734`. |
| `find_symbol` for exact `press_at` in `pointer.rs` | LSP returned no symbols for one successful document. Trace `eb3f46e5-8db3-4556-a7a0-29bbdbefcc0f`. |
| `get_diagnostics_for_file` for `pointer.rs` | Current hash, zero findings from Rust LSP. Trace `a1b53fcd-7ef0-466f-be76-1119139db63a`. |
| `find_referencing_symbols` for `Host/press_at` in `pointer.rs` | `BACKEND_ERROR`, expected one symbol and found zero. |
| `call_hierarchy` incoming at zero-based line 122, UTF-16 column 20 in `pointer.rs` | Current document with empty hierarchy. Trace `42395568-f602-4102-9c3a-449f740e92cc`. |
| `get_diagnostics_for_file` for `chrome_menu.rs` | Current hash, zero findings from Rust LSP. Trace `79fd389a-3f33-48aa-8100-1f9ed41f38ea`. |

The routing conclusions come from direct source tracing. Odin did not resolve the symbol graph or establish a clean build.

```text
Agent Role: Reviewer
Instruction File: D:/CrewDesk/agents/reviewer/AGENTS.md
Assigned Task: Independent review of pane right-click copy over bbc9f49.
Files Modified: docs/team/pane-right-click-copy/review.md
Tests Executed: Reviewer ran isolated offline cargo check and scoped git diff --check. Supervisor and implementer Cargo evidence is attributed in the table.
Verification Results: Checks passed as recorded. No actionable source findings.
Unresolved Issues: Workspace process was running at review cutoff. Native clipboard, live Codex GUI and hosted CI were NOT_RUN by reviewer.
Handoff Notes: Supervisor owns final workspace, GUI, CI and merge checks. Reviewed source hashes appear above.
```

APPROVE
