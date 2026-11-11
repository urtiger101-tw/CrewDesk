# Report: Pane-Bound Image Preview CLI Supplemental Binding

- Task: Supplemental assignment: pane-bound image preview CLI (Implementer 2)
- Brief: `docs/team/sigma-generated-image-pane/pane-binding.md`
- Parent Brief: `docs/team/sigma-generated-image-pane/brief.md`
- Role: Implementer (`agents/implementer/AGENTS.md`), second agy instance
- Date: 2026-11-11

---

## 1. Plan

1. **Security Goal**: Address executable shadowing where Sigma could execute an untrusted binary named `crewdesk-hub` or `crewdesk-cli` found via `PATH`. The host resolves the canonical executable path directly via `crate::brand::cli_executable()` and binds it to `CREWDESK_IMAGE_PREVIEW_CLI` in the spawned pane's environment.
2. **Implementation Scope**:
   - In `src/server/spawn.rs` inside `State::spawn_pane_with_shell`, invoke helper `bind_image_preview_cli` right after setting `CREWDESK_PANE_ID` and `CREWDESK_SOCKET` (lines 88–90).
   - Ensure the call happens strictly **after** `apply_pane_env(...)` and `plugin_paths::apply(...)` so it supersedes inherited environment variables and pane/workspace configuration.
   - Encapsulate the resolution, normalization, fallback, and logging logic in a clean private helper:
     `fn bind_image_preview_cli(cmd: &mut CommandBuilder, resolved: anyhow::Result<std::path::PathBuf>)`.
   - Normalize the path using `crate::process_path::for_child(&path)` so Windows verbatim canonical prefix (`\\?\`) is stripped.
   - On resolution or normalization failure, call `cmd.env_remove("CREWDESK_IMAGE_PREVIEW_CLI")`, log once via `crate::log!("pane {id}: ...")`, and allow pane spawn to continue safely without bare-name or `PATH` fallback.
3. **Verification**:
   - Add hermetic unit tests in `#[cfg(test)] mod tests` in `src/server/spawn.rs` testing all 4 required conditions without spawning real PTYs.

---

## 2. Files and Functions Changed

### `src/server/spawn.rs`
- **`State::spawn_pane_with_shell`**:
  - Added line:
    ```rust
    bind_image_preview_cli(&mut cmd, crate::brand::cli_executable());
    ```
    placed immediately after `cmd.env("CREWDESK_SOCKET", ipc::base_name());`, superseding any previously configured values.
- **`bind_image_preview_cli`** (new private helper):
  - Normalizes the resolved `PathBuf` via `crate::process_path::for_child`.
  - On `Ok(path)`: sets `CREWDESK_IMAGE_PREVIEW_CLI`.
  - On `Err(err)`: calls `cmd.env_remove("CREWDESK_IMAGE_PREVIEW_CLI")` and logs `crate::log!("pane {id}: image preview CLI unavailable: {err}")` extracting pane id from `CREWDESK` env if present.
- **`tests` module** (new `#[cfg(test)] mod tests`):
  - `inherited_value_is_replaced_by_resolved_path`: asserts pre-existing environment variable on `cmd` is overwritten.
  - `pane_configured_value_is_replaced_by_resolved_path`: asserts variable configured via `apply_pane_env` is overwritten.
  - `bound_value_is_absolute_and_matches_normalized_cli_executable`: asserts path is absolute, matches `for_child`, and contains no `\\?\` prefix on Windows.
  - `resolution_error_removes_variable_with_no_fallback`: asserts resolution failure and normalization failure remove the variable completely (`get_env` returns `None`).

---

## 3. How Each Item Is Fixed, With Test Names

1. **Inherited environment replaced**:
   - *Fix*: `bind_image_preview_cli` calls `cmd.env("CREWDESK_IMAGE_PREVIEW_CLI", path)`, overwriting any prior value in `CommandBuilder`.
   - *Test*: `server::spawn::tests::inherited_value_is_replaced_by_resolved_path`
2. **Pane-configured value replaced**:
   - *Fix*: Invoked after `apply_pane_env(&mut cmd, env)` and `plugin_paths::apply`, ensuring runtime resolution takes precedence over user/workspace configuration.
   - *Test*: `server::spawn::tests::pane_configured_value_is_replaced_by_resolved_path`
3. **Absolute normalized path without Windows verbatim prefix**:
   - *Fix*: Passed through `crate::process_path::for_child(&path)` before assigning to `cmd`.
   - *Test*: `server::spawn::tests::bound_value_is_absolute_and_matches_normalized_cli_executable`
4. **Resolution/normalization failure safety**:
   - *Fix*: On error, `cmd.env_remove("CREWDESK_IMAGE_PREVIEW_CLI")` is called and logged once; `spawn_pane_with_shell` does not fail and never searches `PATH`.
   - *Test*: `server::spawn::tests::resolution_error_removes_variable_with_no_fallback`

---

## 4. Exact Command Outputs

From `target/sigma-float-qa/spawn-bind-tests.log`:

```text
   Compiling crew v0.9.0 (D:\CrewDesk)
warning: unused import: `image_previews_update`
  --> src\server\desktop.rs:26:33
   |
26 | pub(crate) use attach::{attach, image_previews_update, withhold_unfit_image_previews};
   |                                 ^^^^^^^^^^^^^^^^^^^^^
   |
   = note: `#[warn(unused_imports)]` (part of `#[warn(unused)]`) on by default

warning: `crew` (lib test) generated 1 warning (run `cargo fix --lib -p crew --tests` to apply 1 suggestion)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 22.65s
     Running unittests src\lib.rs (target\debug\deps\crew-4b1bc51de782caec.exe)

running 4 tests
test server::spawn::tests::inherited_value_is_replaced_by_resolved_path ... ok
test server::spawn::tests::pane_configured_value_is_replaced_by_resolved_path ... ok
test server::spawn::tests::resolution_error_removes_variable_with_no_fallback ... ok
test server::spawn::tests::bound_value_is_absolute_and_matches_normalized_cli_executable ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 1429 filtered out; finished in 0.01s

     Running unittests src\lib.rs (target\debug\deps\crewdesk_proto-f422a96d2e7fda84.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 26 filtered out; finished in 0.00s

     Running unittests src\lib.rs (target\debug\deps\crewdesk_sessions-8f09ee676eda3f9c.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 20 filtered out; finished in 0.00s
```

---

## 5. Anything Not Done & Current Limitations

- **Sigma Side**: Reading and consuming `CREWDESK_IMAGE_PREVIEW_CLI` inside Sigma without searching `PATH` is outside this assignment's scope (owned by Sigma agent).
- **First Implementer Scope**: The main preview float UI, preview store, API handler, and wire messages are owned by Implementer 1 per `brief.md` §5 and were left untouched.
- **Hermetic Testing**: Tests verify `CommandBuilder` environment configuration directly without spawning interactive PTY processes.

---

## 6. Standard Report Block

```text
Agent Role: Implementer (Implementer 2)
Instruction File: agents/implementer/AGENTS.md
Assigned Task: Supplemental pane-bound image preview CLI binding (docs/team/sigma-generated-image-pane/pane-binding.md)
Files Modified: src/server/spawn.rs, docs/team/sigma-generated-image-pane/report-pane-binding.md
Tests Executed: cargo +1.96.1 test --locked --lib server::spawn (target/sigma-float-qa/spawn-bind-tests.log)
Verification Results: 4 passed; 0 failed; 0 ignored; 1429 filtered out; finished in 0.01s
Unresolved Issues: None within the assigned scope.
Handoff Notes: CREWDESK_IMAGE_PREVIEW_CLI binding and normalization in src/server/spawn.rs are complete and verified. Ready for supervisor integration.
```
