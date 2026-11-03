# W2 bounded session service and native resume resolver

Owner: `cd_session_service`. Worktree: `D:/CrewDesk-w2-sessions-service`; supplied base `0bad2ff`. Exclusive changes: `src/desktop_sessions.rs` and this handoff. The lead owns manifests/module exports, background runner, GUI adaptation, daemon requests, native process creation and guarded verification. No Git command was run by this worker.

## Integration API

`SessionConfig::from_environment() -> Result<SessionConfig, SafeReason>` reads only documented root settings when explicitly requested. `SessionService::new(config)` is inert: constructing it does not discover directories, read conversations, resolve installed agents or start a worker. `SessionService::with_resolver(config, Box<dyn NativeResolver>)` supplies the synthetic native resolver boundary. The public service is independent of desktop UI types.

`refresh(&mut self, RefreshRequest { force, privacy }, &dyn crewdesk_sessions::Clock, &dyn crewdesk_sessions::Cancel) -> SessionSnapshot` belongs on a worker. Mutable access serializes scans; a force request during a scan continues its existing generation. Normal continuation is due after 500 ms; completed scans poll after 10 s. `SystemClock` and `NeverCancel` are available for production callers. The lead owns the worker wait/coalescing/cancellation and repaint callback; publish when safe rows or visible source status change. Do not call this from ordinary CLI/library initialization.

`snapshot(privacy)` reads only in-memory metadata. Rows carry a 64-character hex digest in `id`, safe title, fixed agent label, sanitized project basename, activity plus `ActivitySource` provenance, optional cheap count, initial cwd availability and a stale flag. It does not expose source paths, raw session IDs, source objects, transcript records or executable configuration. Rows/snapshots intentionally omit Debug and serialization. `SessionRow::matches` searches exactly the displayed safe values; privacy uses `Conversation / 對話` and `Project`. No title, search text or transcript cache is persisted. Fixed `SourceStatus` agent/profile/category values keep absent/unsupported sources visible.

Snapshots expose `generation`, `rows`, `sources`, `partial`, `scanning`, `changed_ids`, `removed_ids` and category/count `diagnostics`. Store identity includes the configured source profile, so same-ID `session` and `session_v2` records are not merged merely because they share a database path. Stable row comparison excludes unchanged generations. An incomplete source retains previous rows as stale; another completed source can remove its own disappeared rows. Native availability is resolved at activation, so an initial candidate does not assert an installed agent is ready.

`prepare_resume(&self, opaque_key, clock, cancel) -> Result<NativeResumePlan, SafeReason>` validates the selected opaque key, resolves the trusted installed native target and delegates source fingerprint/ID/profile/canonical existing local cwd revalidation to the core. A missing cwd never receives a fallback. `NativeResumePlan` contains lossless `program: PathBuf`, `args: Vec<OsString>`, `cwd: PathBuf`; it intentionally has no Debug/serialization. No shell command is assembled.

`prepare_default(opaque_key: &str) -> Result<NativeResumePlan, SafeReason>` is the lazy server activation helper. Only this explicit call constructs root config and scans. It attempts at most eight bounded refresh ticks and stops after a cooperative two-second scan budget. A large store whose selected key is not reached returns Stale instead of guessing. The server owns activation nonce deduplication, epoch/workspace/target revalidation, pane creation, launch receipts and safe fixed UI error mapping. The service never spawns a process. OS spawn is not agent readiness, and no uncertain resume is automatically retried.

## Synthetic root configuration

Set `CREWDESK_SESSION_ROOTS` before starting the private test process to an absolute local JSON file:

```json
{
  "roots": [
    { "agent": "claude", "path": "C:/private-fixture/claude", "profile": "claude_sdk" },
    { "agent": "codex", "path": "C:/private-fixture/codex", "profile": "codex_rollout" },
    { "agent": "opencode", "path": "C:/private-fixture/opencode.db", "profile": "1.19.3" }
  ]
}
```

The environment value can alternatively be the JSON array itself. A direct `SessionConfig::explicit(Vec<SessionRoot>)` accepts injected paths. Empty explicit roots disable every default. Invalid explicit JSON/path/profile returns Configuration and never falls back to real stores. Files are capped at 64 KiB and reject unknown configuration fields. `session_v2` selects the verified dev schema; `legacy` remains explicitly unsupported.

Without an explicit override, documented path-only discovery is `$CLAUDE_CONFIG_DIR/projects` or `~/.claude/projects`, `$CODEX_HOME/sessions` or `~/.codex/sessions`, and `$OPENCODE_DB` or `$XDG_DATA_HOME/opencode` or `~/.local/share/opencode`. No CLI is invoked for indexing. Relative/network/reparse/uncertain-volume roots are rejected by the owning boundary. Default OpenCode is the 1.19.3 profile; dev stores need explicit `session_v2` configuration. Legacy JSON candidates yield visible unsupported status; no migration or guessed legacy fields.

## Bounds and native target trust

Per refresh: 250 ms cooperative deadline, 1 MiB aggregate parser/fingerprint bytes, 64 KiB lines, 4,096 directory/metadata records, 256 source/candidate turns, 100 displayed rows. Memory retains at most 100 current candidates plus 100 stale metadata entries while a new generation completes, so deleted recent entries cannot evict older valid current candidates. There are at most 16 roots, depth five and 256 buffered candidates/directories per root. Each source gets a 64-record discovery quantum before rotation; candidate parsing also rotates. Existing core parsers stream JSONL and read only profiled OpenCode metadata. Large sources that cannot be fingerprinted/read under a tick budget are skipped with safe partial status. No OS I/O hard wall-time guarantee is claimed. SQLite progress interrupts on the remaining real tick duration; injected cancellation is checked by the core between metadata records. Active SQLite WAL remains Unsupported until the lead proves the read-only WAL path and explicitly changes the core policy.

Production native resolution is deferred to activation. It tries explicit direct native paths or bounded PATH `.exe` candidates, then only active fixed npm package roots adjacent to PATH shim directories. It never reads/executes `.cmd`/`.ps1`, searches a session cwd, recurses npm trees, reads wrapper content, runs `--version`/package scripts, or uses a shell fallback. Backup/staging components, including `.codex-*`, are rejected. At most 64 PATH directories/direct candidates/npm bins are examined; package metadata is capped at 64 KiB. An explicit `InstalledNativeResolver::explicit` fully replaces environment discovery for fixtures.

Native PE targets require approved local paths, `.exe`, MZ/PE signatures, executable-not-DLL characteristics, a PE32+ optional header and the configured machine type. Canonical npm targets must remain inside their trusted platform/package root. Direct installs additionally require recognizable agent identity and FileVersion in a bounded PE resource section (2 MiB maximum). This supports only verified profile versions: Claude 2.x numeric versions, Codex 0.166.0, OpenCode 1.19.3 or explicit dev profile. Unrecognized direct metadata/version returns unavailable; it is not inferred from filename existence.

For private process integration, set `CREWDESK_NATIVE_NPM_BINS` to a JSON array, for example `["C:/private-fixture/npm"]`. This completely replaces both direct native discovery and PATH probing; an empty array disables all production native targets. Every supplied bin root must already be an approved absolute local directory, with no backup/staging component. More than 64 roots, oversized/non-JSON/non-string/invalid paths fail Configuration without fallback. Populate only synthetic active metadata under that root: `node_modules/@openai/codex/package.json` with `name="@openai/codex"`, `version="0.166.0"`, `optionalDependencies={"@openai/codex-win32-x64":"0.166.0"}`; the child `node_modules/@openai/codex-win32-x64/package.json` has matching name/version and `os=["win32"]`, `cpu=["x64"]`, plus the fake native PE at `vendor/x86_64-pc-windows-msvc/bin/codex.exe`. The root can build a private argv-echo native executable into that fixed target; a dummy PE validates resolver structure only and must never be described as an executed agent. Claude fixtures use the injectable resolver API rather than a fictitious supported npm package.

Codex supports fixed active `@openai/codex` platform child/sibling and official legacy vendor paths. Metadata validates parent name/version, declared `@openai/codex-win32-x64` optional dependency, matching platform identity/version plus exact win32/x64 metadata; the official npm alias identity is tied to its declared `npm:@openai/codex@VERSION-win32-x64` value. OpenCode supports active `opencode-ai/bin/opencode.exe` and its fixed `opencode-windows-x64` child/sibling layout with the same exact metadata checks. Current package layouts are Windows x64 only; other architectures visibly fail closed pending an approved package contract. Direct native machine validation also supports Arm64.

`SafeReason` variants: Configuration, Unavailable, Denied, Unsupported, Budget, Cancelled, Stale, MissingCwd, NativeUnavailable, NativeVersion, NativeArchitecture. Display implementations use fixed English text only. No raw parser error, path, private ID, raw title or transcript diagnostic is formatted. The UI may localize categories.

## Evidence and remaining acceptance

PASS: source inspection of the supplied spec/architecture/session contract, core candidate and GUI types; rustfmt source parsing/formatting. Only the two owned files were written. No manifests or exports were changed.

Authored synthetic tests: inert/empty/relative configuration; stale source and deleted cwd; exact separate Codex argv/cwd with spaces/CJK/apostrophe/metacharacters; generation/debounce/unchanged rows/privacy/deletion; busy versus quiet source progress; legacy and unknown SQLite source status; package-native PE resolution, architecture mismatch, 1.19.3 versus dev profile; wrapper/backup/platform-metadata rejection; credential-marker and assistant-text exclusion from display/search; injected cancellation. Test cleanup removes only each generated synthetic temporary root.

NOT_RUN by this worker: Cargo/build/clippy/tests, GUI/daemon execution, native argv-echo process observation, real installed agent metadata/resume, actual cancellation timing, read-only active-WAL compatibility, privacy/accessibility/caption acceptance, network, Git, credentials/provider changes. The lead owns guarded compile/tests and one nonauthor/privacy review. Unit argv tests inspect lossless plan values and do not claim process-library argv serialization or native ConPTY acceptance. Filtering does not establish universal secret detection.
