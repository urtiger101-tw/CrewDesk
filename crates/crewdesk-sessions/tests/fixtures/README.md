# CrewDesk Synthetic Session Index Fixtures

## 1. Overview & Ownership

- **Author Worktree**: `D:/CrewDesk-fixtures`
- **Branch**: `work/session-fixtures`
- **Exclusive Write Scope**: `crates/crewdesk-sessions/tests/fixtures/**`
- **Task ID**: `CD-W1-FIXTURES`
- **Review Revision**: `03-codex-agy-review`
- **Contract Baseline**: `D:/CrewDesk/docs/design/inputs/session-index-contract.md` (Proposal `CD-1-UX`) & `D:/CrewDesk/docs/design/crewdesk-spec.md`

This directory provides small, pure, deterministic synthetic test fixtures and generator recipes for testing the CrewDesk read-only session indexer, title sanitizer/redaction filter, and resume launcher specification.

---

## 2. Upstream Pinned Source References

All fixture profiles are derived strictly from version-pinned upstream source evidence, not guessed implementations:

1. **Claude Code**:
   - Pinned Anthropic SDK `sessions.py` @ `e0da9b95223d3d112bfbccad41d2a32bad923bb5` (`src/claude_agent_sdk/_internal/sessions.py`)
   - Summary fold implementation @ `e0da9b95223d3d112bfbccad41d2a32bad923bb5` (`src/claude_agent_sdk/_internal/session_summary.py`)
   - SDK test session fixtures @ `e0da9b95223d3d112bfbccad41d2a32bad923bb5` (`tests/test_sessions.py`)
2. **Codex**:
   - Pinned OpenAI Codex rollout recorder tests @ `dec38fc9bb8304f3e34d00d7cee77f5c0488584f` (`codex-rs/rollout/src/recorder_tests.rs`)
   - Rollout recorder implementation (`codex-rs/rollout/src/recorder.rs`)
   - Session index append-only model (`codex-rs/rollout/src/session_index.rs`)
3. **OpenCode**:
   - v1.19.3 SQLite `session` schema @ `e3c4eb242585dcd77be1a867391b7c25fd47ce52` (`packages/core/src/database/schema.sql.ts` & `packages/core/src/session/sql.ts`)
   - Current dev `session_v2` schema @ `1bf08ae46a91f7793c756e4ee521e37b6b554064` (`packages/core/src/session/sql.ts`)
   - Legacy file storage migration @ `e3c4eb242585dcd77be1a867391b7c25fd47ce52` (`packages/opencode/src/storage/storage.ts`)

---

## 3. Fixture Inventory & Case Catalog

### A. Claude Code Profile (`claude/`)

| File | Purpose & Verification Point |
|---|---|
| `00000000-0000-4000-8000-000000000001.jsonl` | Valid session with initial user prompt and explicit `summary` row containing `customTitle`. Proves `customTitle` takes precedence over first prompt. |
| `00000000-0000-4000-8000-000000000002.jsonl` | Valid session without summary row. Proves fallback extraction of genuine first user text prompt as title. |
| `00000000-0000-4000-8000-000000000003.jsonl` | Mixed Traditional Chinese (繁體中文) and English single-line title. Proves UTF-8 retention, CJK alignment, and no multi-byte garbling. |
| `00000000-0000-4000-8000-000000000004.jsonl` | Contains `isMeta: true` user prompt, `tool_result` content block with Bearer token secret marker, and unverified `ai-title` row. Proves meta/tool/secret exclusion and fallback to localized `Conversation / 對話`. |
| `00000000-0000-4000-8000-000000000005.jsonl` | Filename UUID (`...00005`) conflicts with internal `sessionId` (`...99999`). Parser yields `IdMismatch` diagnostic and marks entry `Unavailable(IdMismatch)`. |
| `00000000-0000-4000-8000-000000000006.jsonl` | **Finding F2**: Contains truncated JSON line at row 2. Bounded reader skips malformed line with diagnostic. The malformed file itself is nonresumable (`Unavailable(MalformedSource)`), resulting in zero process/pane launches and no fallback. |
| `00000000-0000-4000-8000-000000000007.jsonl` | **Review148 L2 requirement**: Recorded project directory was deleted before resume activation. Parse yields `PendingValidation`, but resume activation yields `Unavailable(MissingCwd)`, exactly zero process launches, and no fallback to app cwd or home. |

### B. Codex Profile (`codex/`)

| File | Purpose & Verification Point |
|---|---|
| `rollout-...-10.jsonl` | Current Codex rollout format with matching `id` and `session_id`, user `response_item` `input_text` extracted as title. |
| `rollout-...-11.jsonl` | Supported legacy rollout missing `payload.session_id`. Identity defaults to `payload.id`. Embedded `ghost_snapshot` record is ignored. |
| `rollout-...-12.jsonl` | Contains both `response_item` and duplicate `event_msg` user prompt. Proves deduplication without double-counting; message count remains unknown by default. |
| `rollout-...-13.jsonl` | Rollout containing only `function_call` and `function_call_output` records. Proves tool records never become title; falls back to generic title. |
| `rollout-...-14.jsonl` | User prompt contains `api_key=synthetic_secret_token_12345`. Proves credential masking / redaction fallback, zero secret leakage in logs or UI state. |
| `rollout-...-15.jsonl` | **Finding F2**: Malformed JSON record in rollout stream. Reader skips corrupted row safely with diagnostic. The malformed file itself is nonresumable (`Unavailable(MalformedSource)`), yielding zero process/pane launches and no fallback. |

### C. OpenCode SQLite & Storage Profiles (`opencode/`)

| File | Purpose & Verification Point |
|---|---|
| `session_v1_19_3.sql` | Static synthetic test DDL + INSERT for OpenCode 1.19.3 6-column `session` table (`id`, `directory`, `title`, `version`, `time_created`, `time_updated`). Test data includes CJK title. |
| `session_v2_dev.sql` | **Finding F1**: Static synthetic test DDL + INSERT for dev 6-column `session_v2` table. Includes test entry with `NULL` title to verify fallback. Resume eligibility explicitly requires installed support for the dev schema profile; stock 1.19.3 cannot resume a dev store. |
| `missing_directory_schema.sql` | Corrupt OpenCode schema missing required `directory` column. Fails closed with `UnsupportedSchema` diagnostic; never mutates or migrates database. |
| `legacy_storage_json/ses_legacy_001.json` | Pinned `storage/session/<project>/<id>.json` format with only `id`. Candidate recognized as unsupported legacy shape without verified cwd. |

---

## 4. Boundary Recipes in `cases.json`

To keep committed repository data well under the 100 KiB budget, large or edge-condition test streams are specified as compact deterministic recipes in `cases.json` rather than huge committed files:

1. **`recipe_huge_file_budget_exhaustion`**: Generates a 2 MiB synthetic JSONL file to test the 1 MiB aggregate parse budget. Verifies cooperative termination and partial snapshot emission without whole-file allocation.
2. **`recipe_oversized_line_discard`**: Generates a single 128 KiB line to test the 64 KiB record limit. Verifies that bounded line reading discards the line without allocating an unbounded buffer.
3. **`recipe_invalid_utf8_byte_sequence`**: Injects invalid byte sequences (`0xC0, 0xAF, 0xFF, 0xFE`) to verify UTF-8 validation and error containment without panics.
4. **`recipe_candidate_scan_cap`**: Generates 500 candidate session descriptors to test the 256 candidate scan limit and continuation cursor.

---

## 5. Pure Parsing vs. Runtime Resume Expectations

The indexer enforces a strict two-stage boundary between pure metadata parsing and runtime activation:

### A. Stage Distinction & Activation Preconditions (Finding F1 & F2)

1. **Parse-Stage (`SessionEntry.resume`)**:
   - Pure metadata parsing **cannot authorize launching**.
   - Parse expectations yield `PendingValidation` (not unconditional `Eligible`) for parsed entries.
   - Files containing unrecoverable malformed syntax (`claude_malformed_json`, `codex_malformed_rollout`) are marked `Unavailable(MalformedSource)` with safe diagnostics. A partial snapshot may retain other distinct valid files, but **never authorizes the malformed source file itself for resume** (Finding F2).
2. **Activation-Stage (`ResumeAvailability`)**:
   - Resume eligibility is evaluated only upon activation by checking synthetic preconditions:
     - `verified_cwd_exists`: Target directory must exist as an accessible local directory.
     - `native_executable_resolved`: Executable must be resolved to a validated direct binary (no `.cmd`/`.ps1` wrappers).
     - `compatible_installed_profile`: Installed CLI binary must match the profile expected by the database/store (e.g., `session_v2` requires dev profile support; stock OpenCode 1.19.3 cannot resume a dev store).
   - Only when all activation preconditions hold does resume become `Eligible` and authorize exactly 1 pane launch (`process_launch_count: 1`).
   - If `verified_cwd_exists` is false (e.g., **Review148 L2** deleted cwd): returns `Unavailable(MissingCwd)`, executes **zero process/pane launches**, and performs **no fallback** to app cwd, home, or another project.

### B. Representation: Full Argv Display vs. `ResumeSpec.args` (Finding F3)

The system clearly distinguishes full display vectors from programmatic process creation arguments:

- **`ResumeSpec` (Rust Process Spawning Structure)**:
  ```rust
  struct ResumeSpec {
      executable: ExecutableId,
      args: Vec<OsString>,
      cwd: VerifiedDirectory,
  }
  ```
  `ResumeSpec.args` **excludes** the program name at index 0, because `executable` is passed as a dedicated parameter to the OS process creation API (`CreateProcessW` / ConPTY), and `cwd` is set directly as the OS working directory property.
- **Full `argv` Display (Logging & UI Representation)**:
  `full_argv_display` includes the executable program name at `argv[0]`.
- **Inert Arguments & Shell Independence**:
  All arguments (IDs, flags, paths) are passed as distinct inert array elements. They are **never** composed, concatenated, or formatted into a shell string (PowerShell/cmd), preventing shell injection and escaping vulnerabilities.

| Agent | `ResumeSpec.executable` | `ResumeSpec.args` (Excludes Program) | `full_argv_display` (Includes Program) | `ResumeSpec.cwd` |
|---|---|---|---|---|
| **Claude** | `"claude"` | `["--resume", "<session-id>"]` | `["claude", "--resume", "<session-id>"]` | Verified local directory |
| **Codex** | `"codex"` | `["resume", "<session-id>", "-C", "<verified-cwd>"]` | `["codex", "resume", "<session-id>", "-C", "<verified-cwd>"]` | Verified local directory |
| **OpenCode** | `"opencode"` | `["--session", "<session-id>"]` | `["opencode", "--session", "<session-id>"]` | Verified local directory |

---

## 6. Safety & Verification Statement

- **100% Synthetic Data**: All session IDs, project paths, prompts, timestamps, and usernames are entirely synthetic. No live session databases, user transcripts, or secrets were copied or accessed.
- **Static Test SQL**: `.sql` files are static text definitions for future isolated temporary test databases. They are **never executed** against live databases or systems.
- **Size Budget**: Total size of all fixtures in this directory is ~43 KiB, well below the 100 KiB budget limit.
- **NOT_RUN Status**:
  - `cargo build`, `cargo test`: **NOT_RUN** (no Rust code or dependencies modified)
  - Database execution (`sqlite3`, `rusqlite`): **NOT_RUN**
  - Agent CLI launches (`claude`, `codex`, `opencode`): **NOT_RUN**
  - Live daemon / socket interactions (`crew-eda.sock`): **NOT_RUN**
  - Git mutation commands (`commit`, `push`, `branch`): **NOT_RUN**

---

## 7. Review & Integration Handoff

In accordance with rule `OWN who=agy` and `RULE id=NO-RUNTIME`:
- All deliverables are confined to `D:/CrewDesk-fixtures/crates/crewdesk-sessions/tests/fixtures/**`.
- Author self-approval is forbidden.
- The updated deliverables are handed off to the Lead Agent for independent review and integration.
