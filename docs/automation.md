# Crew automation

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

> CrewDesk fork: use `crewdesk-hub`, `CREWDESK_*` and private `crewdesk-*.sock` endpoints. Original Crew data is never discovered or migrated. See [CLI isolation](crewdesk-hub.md).

For named agents exchanging persistent handoffs, see [durable peer messages](inbox.md).

## Workspace and Git isolation

```sh
crewdesk-hub workspace create backend --cwd /path/to/project --env ROLE=backend
crewdesk-hub tab create tests --workspace backend --command "cargo test"
crewdesk-hub worktree create --repo /path/to/project --path /path/to/project-review --branch review
crewdesk-hub workspace list
crewdesk-hub tab list --workspace backend
crewdesk-hub pane list
```

Each create returns JSON containing the allocated ID and pane. Creation defaults to no-focus.
Use the returned IDs instead of guessing numbers. `--command` intentionally executes text in
the configured shell; ordinary arguments are never reparsed as a shell command.
Workspace and tab names are exact; `name:NAME` disambiguates legacy ID-shaped names.

On Windows, a configured `powershell(.exe)` or `pwsh(.exe)` executes a workspace/tab
startup command through its native `-NoExit -Command` arguments, after shell
initialization. Quotes, Unicode and multiline text remain one command argument.
The shell stays available for subsequent input. Configurations already selecting
a command, script or server execution mode are rejected before creating the pane
when `--command` is supplied. Other shells retain their existing input submission.
Startup commands are one-time launch options; splits and cold restore do not
replay them. Wait for the application's actual readiness before sending more input.

Close the associated workspace before removing its checkout. Remove refuses modified,
untracked and ignored files and does not delete the branch. A failed terminal launch preserves
the created worktree and reports its path. Check `git status` and preserve desired files before
retrying; there is no force removal option.

### Start an agent in a new worktree

```sh
crewdesk-hub worktree create --path ../review --branch review --profile reviewer
crewdesk-hub worktree create --path ../fix --branch fix --command "codex" --account work
```

`--command`, `--profile` and `--account` start the new workspace's pane exactly as
`workspace create` does (`--command` and `--profile` are mutually exclusive, and none of them
combines with `--no-open`). The worktree path is the pane's directory, even when the profile
sets its own `cwd`. An unknown profile or account is refused before anything is created. A
launch that fails afterwards (`agent_launch_failed`: command guard, pause-all, shell start)
keeps the worktree; `worktree open --path PATH` opens it. A command that starts and then fails
is visible only in the pane.

### Opt-in cleanup on remove

```sh
crewdesk-hub worktree remove --path ../review --discard-build-output --delete-merged-branch --dry-run
crewdesk-hub worktree remove --path ../review --discard-build-output --delete-merged-branch
```

`--discard-build-output` lets ignored files go when they are regenerable or have a copy:

- Always build output: `node_modules`, `__pycache__`, `.pytest_cache`, `.mypy_cache`,
  `.ruff_cache`, `.tox`, `.nox`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo`, `.parcel-cache`,
  `.angular`, `.dart_tool`, `.gradle`; the files `.DS_Store`, `Thumbs.db`, `.eslintcache`,
  `*.pyc`, `*.pyo`, `*.tsbuildinfo`.
- Only with evidence: `target` beside `Cargo.toml` or `pom.xml`; `build` beside
  `package.json`, `pyproject.toml`, `setup.py` or a Gradle build file, or holding
  `CMakeCache.txt`; `dist` beside `package.json`, `pyproject.toml` or `setup.py`; `out` beside
  `package.json` or holding `CMakeCache.txt`; `coverage` beside `package.json`; `bin` and `obj`
  beside a .NET project file; `.venv` and `venv` holding `pyvenv.cfg`; any directory holding
  a signed `CACHEDIR.TAG`.
- A file byte-identical to the same path in the main checkout.

Everything else still refuses, including `.env` with its own content, unknown links, a
repository (`.git`) inside build output, and a directory that holds tracked files. Modified and
untracked files always refuse. A refusal names up to ten blocking paths. The check is bounded
(file count, compared bytes, 60 seconds); when it cannot finish, nothing is removed
(`worktree_unverified`). Symlinks and junctions are never followed: with or without the flag
they are removed as links, and one that replaces a tracked directory refuses the removal. If
build output cannot be deleted (for example a running executable), `worktree_discard_failed`
is returned and the worktree stays registered.

`--delete-merged-branch` deletes the local branch after the worktree is gone, only when it is
proven merged into the default branch or its `origin` tracking ref: by ancestry
(`merged_ancestor`), because merging it would change nothing (`merged_tree`), or because a
squash commit among the newest 200 has the same patch (`merged_patch_id`). The deletion
requires the object ID that was proven, so a branch that moved stays. Default branches
(`main`, `master`, `init.defaultBranch`, every remote's HEAD) and branches in use by another
worktree, rebase or bisect are never deleted. Nothing is fetched, and remote branches are
never touched. The reply keeps `branch_deleted` and adds
`branch_result: {deleted, reason, detail, head, into}`; a kept branch is not an error. Other
`reason` values: `not_merged`, `default_branch`, `default_unknown`, `checked_out`,
`detached_head`, `no_commit`, `ref_moved`, `check_failed`. A dry run reports `would_delete`.

## Layout selection and snapshots

```sh
crewdesk-hub pane layout even-horizontal --session main --window 0
crewdesk-hub pane layout tiled
```

The five names are `even-horizontal` (equal side-by-side columns), `even-vertical`
(equal rows), `main-horizontal` (first pane above a row of other panes),
`main-vertical` (first pane left of a column of other panes), and `tiled` (near-square
rows, longest rows first). Main layouts give the first pane a 60% share. Existing
leaf order is retained. `--window` is a zero-based index and `--session` an exact
session name. With no explicit target, the caller's `CREWDESK_PANE_ID` selects its
window; otherwise the most recently used session's current window is selected.
An explicit session overrides the caller pane without moving focus.

The JSON reply contains `session`, `window`, `layout`, `changed`, `active_pane`,
`zoomed` and `panes`. The JSON-lines bridge accepts method `pane.layout` with
the same CLI arguments in `params.args`. A one-pane window returns `changed:false`
without changing zoom or cycle state. Unknown names fail as usage errors before
connecting. Multi-pane selection unzooms once, then runs the existing PTY resize
path at most once per affected pane. No pane is respawned and no input is sent.
Pane identity, root PID, active pane and the parser/history stay owned by the
same objects. Tight dimensions may omit separators so six rows still have
nonzero pane bodies in a 40x10 pane area; dimensions too small even for the pane
cells cannot show every pane simultaneously.

`api snapshot` keeps its existing `layout` binary tree (`pane` leaves;
`split:"right"|"down"`, `ratio`, `a`, `b` branches). Windows additionally expose
`layout_name`, the last selected preset or null. `select-layout NAME` and prefix
M-1..M-5 choose presets in the order above; prefix Space / `next-layout` advances
in that order and wraps. New windows start with no selected preset, so their first
cycle chooses `even-horizontal`. Custom bindings still take precedence.

State snapshots remain version 1. Their optional `layout_preset` field preserves
the cycle position; old snapshots omit it and remain readable. Trees use balanced
strips and retain the existing depth limit of 64. Cold restore rebuilds shells as
before: persistence does not preserve processes across a server restart. Live
relayout does preserve them. Installing a new binary does not update an already
running daemon; restart remains an explicitly authorized operation.

## Explicit agent lifecycle

### Optional automatic focus

Auto-focus defaults to off. Configure `auto_focus = "off"|"blocked"|"on"`,
`auto_focus_scope = "window"|"session"|"all"` (default session),
`auto_focus_idle_ms = 2500`, and `auto_focus_dwell_ms = 4000`.
The corresponding `set auto-focus`, `set auto-focus-scope`,
`set auto-focus-idle-ms`, and `set auto-focus-dwell-ms` options take effect at
runtime. Config files also accept the hyphenated spellings. No owner config is
changed automatically. `prefix F` toggles off/on; `prefix a` invokes manual
next-attention, `prefix ;` / `last-pane` returns to the previous pane, including
across sessions. Studio uses `prefix b` for the sidebar; Aurora retains
`prefix b` for the workspace tree and uses `prefix B` for the sidebar. The former
`prefix a` sidebar binding now selects attention. Custom bindings override defaults.

Only transitions into the existing effective Blocked or Done state enqueue work.
Done requires a reported or detected agent; ordinary shell/build output never
creates an automatic focus target.
Mode blocked accepts Blocked only; mode on accepts both. For quiet detected-agent
panes without an explicit report, the tier-3 prompt heuristic (`attention-heuristic`,
default on) may infer `Blocked` from a confirmation prompt in the last 6 non-empty
visible rows; plain shell panes are never classified, so plain shell output never
creates a focus target. Repeated levels, enabling the mode, opting a pane back in, or attaching
after a headless event do not replay old edges. Each queued item pins an occupant
and generation; changes of status/occupant, closure, opt-out or scope remove stale
items. Priority is Blocked, then same-window preference, then oldest edge. A
queued notice reuses attention text and shows the `prefix a` manual action.
It waits for any existing message's normal timeout (3 seconds, 5 for errors)
instead of replacing it. Manual next-attention selects the queued AF target
first, then falls back to the existing attention cycle.

Keyboard presses/repeats, paste and mouse activity reset the client's idle guard;
resize and key-release events do not. Copy mode, prefix mode, chooser, popup,
prompt/confirmation and active drag gestures defer automatic jumps. The dwell
clock starts after a successful automatic jump. A focused target is ignored.
Jumps switch focus/session and unzoom the target window; no keys or text are
sent, no process is respawned, and scrollback remains owned by its pane. Manual
next-attention/last-pane are explicit requests and bypass automatic guards.

Crew's current pane/window focus is shared by a session, not an independent
viewport per client. Decisions and queues are per client, but a proposed jump
also checks typing, dwell and view-mode guards on **every other attached client
whose shared view would change**. Otherwise the proposal waits. A jump updates
the affected clients' dwell/prior-pane state together. A client in an unrelated
session is not disturbed. Without clients the scheduler changes no focus and
stores no pending jumps.

`crewdesk-hub pane auto-focus p2 off` opts a noisy pane out; `on` opts it back in. The
setting appears as `auto_focus` in pane JSON and persists as an optional
`auto_focus_disabled` field in version-1 leaf snapshots; absent means enabled.
The bridge method is `pane.auto-focus` with the same CLI arguments. Runtime
queues, clocks and prior-pane pointers are not persisted. Status bars in both
studio and Aurora show AF / AF:blocked (自焦 / 自焦:待回應 in zh-TW). Existing
status/event API semantics remain unchanged; no new protocol events are added.

Workspace and tab ordering is available through `workspace move TARGET --index N`
and `tab move TARGET --index N [--workspace TARGET]`. `N` is a slot in the original
ordered list, from zero through its length. The operation preserves IDs and live
processes; it does not transfer a tab to another workspace. See
[ordering](workspace-move.md) for examples, focus and event semantics.

Display-only progress is separate from lifecycle reports:

```sh
crewdesk-hub pane report-metadata p1 --source task:hook --token "task=review changes" --seq 1 --ttl-ms 60000
crewdesk-hub workspace report-metadata w1 --source build:ci --token build=running --seq 1
```

These bounded patches appear in `tokens` maps and metadata update/expiry events.
They do not complete agent waits or change agent state. See [metadata](metadata.md)
for expiry, clearing, source sequencing and restart behavior.

Inside a Crew pane, a hook can use:

```sh
crewdesk-hub integration report claude start --current --source my-hook --seq 1
crewdesk-hub integration report claude blocked --current --source my-hook --seq 2 --message "Review requested"
crewdesk-hub integration report claude idle --current --source my-hook --seq 3
crewdesk-hub integration report claude exit --current --source my-hook --seq 4
```

Use `crewdesk-hub integration --help` for the complete contract. Events are generic and must be wired
to the provider's actual supported lifecycle. These examples do not install provider hooks.
Doctor checks PATH files; explain shows explicit-report versus output-activity evidence.

`agent wait` and `agent prompt` require a reported agent. They pin its instance: replacement
or release fails the old wait. Prompt checks the same identity while pasting and again before
Enter. If the occupant changes or becomes blocked between these steps, Enter is cancelled.
Text already pasted cannot be recalled. Use one prompt producer per agent.

## Hub-owned agent sessions

`agent-session` runs a coding agent through its structured stdio protocol (Claude
stream-json, Codex app-server, ACP for agy and gemini) instead of a terminal pane. The hub
owns the process; its state comes from protocol events, never from output going quiet.

```sh
crewdesk-hub agent-session start codex --cwd /path/to/repo --pane p3
crewdesk-hub agent-session wait s1 --state idle --timeout 60000
crewdesk-hub agent-session prompt s1 "Summarize the failing test"
crewdesk-hub agent-session wait s1 --state idle --state blocked
crewdesk-hub agent-session respond s1 REQUEST_ID --deny --message "not now"
crewdesk-hub agent-session read s1
crewdesk-hub agent-session stop s1
```

- `start` returns `{"session":"sN"}` at once; the handshake continues in the hub. Ids are never
  reused within one hub run. Without `--cwd` the CLI sends its own working directory (a
  relative `--cwd` is taken from it); the hub requires an existing absolute directory.
  `--prompt` is sent once the handshake finishes; the session stays `starting` until then.
- States: `starting`, `idle`, `working`, `blocked` (a permission request is pending), `exited`,
  `failed`. `wait` polls without holding the hub lock and returns the session (the transcript
  tail) once it is in one of the `--state` values (default idle, blocked, exited or failed);
  `timeout` after `--timeout` (default 300000 ms, 0 checks once); `session_ended` when the
  session ended in another state. `prompt` replies only after the session is `working`, so a
  `wait --state idle` sent right after it cannot see the previous idle.
- Approval defaults to `read-only` (Codex read-only sandbox, Claude plan mode). ACP agents
  cannot enforce it: `start agy|gemini` fails with `read_only_unenforced` unless
  `--allow-unenforced` is given, and the session then shows `enforces_read_only: false`.
- `respond --option ID` must name an option of a pending approval. For a question request,
  use the IDs from `pending[].questions`, for example
  `respond s1 REQUEST_ID --answer color=blue --answer size=large`.
  Repeat an ID for multiple selections. A single question also accepts `--answer VALUE`.
  An invalid answer set leaves the request pending. `prompt`, `steer` and both positive responses are refused
  while `guard pause-all` or a hold on the session's pane applies (`start --prompt` too);
  `respond --deny`, `respond --cancel`, `interrupt` and `stop` always work.
- Actions take `--epoch E` (the `daemon_epoch` of `list`); a different hub run fails with
  `stale_epoch`. A command the session's pump does not pick up within 5 s is withdrawn and
  fails with `agent_unresponsive` (it is never applied later). One the pump already started
  but that does not finish within a further 25 s fails with `outcome_unknown`: read the
  session before retrying.
- `stop` ends a live session's process tree; on an ended session it removes it from the list.
  Closing the session's pane stops it; hub shutdown stops all. At most 16 sessions: `start`
  drops the oldest ended one, else fails with `too_many_sessions`.
- `list` is the snapshot the desktop gets (the last 80 entries per session, about 256 KiB in
  all, `truncated` set); `read sN` returns every kept entry (400 entries, 512 KiB of text).
- Journal events include
  `agent_session.started`, `agent_session.state` (`{session, state}`),
  `agent_session.permission` (`{session, request_id, tool}`),
  `agent_session.permission_answered` (session, request ID and decision, with an additional
  `text` field for question answers that shows `(hidden)` for secret questions),
  `agent_session.turn` (`{session, outcome}`), `agent_session.ended`.

## JSON lines

Launch `crewdesk-hub api serve` as a subprocess. Write one JSON object per line to stdin, and read
one JSON object per line from stdout. Do not assume response order; correlate by `id`.
All live operations use Crew's local daemon; `ping` only verifies the bridge itself.

```json
{"id":"create","method":"workspace.create","params":{"args":["worker","--cwd","/path/to/repo"]}}
{"id":"list","method":"agent.list"}
{"id":"read","method":"pane.read","params":{"args":["p1","--source","recent","--lines","80"]}}
```

Responses have either `result` or `error: {code,message}`. Text reads return a JSON string.
Unknown methods/params return explicit errors. `crewdesk-hub api schema` lists all supported methods.
The bridge permits 16 concurrent in-flight requests and a maximum 1 MiB input line. Further
requests return `busy`; oversized input returns `request_too_large`. EOF waits for pending
requests, so always set a finite `--timeout` on wait operations. Terminating the bridge does
not stop the daemon. This bridge is not a drop-in replacement for Herdr's socket protocol.

## Events and recovery

```sh
crewdesk-hub events list --limit 100
crewdesk-hub events wait --after 42 --epoch SERVER_EPOCH --timeout 30000
```

Carry forward the returned `cursor`, not `latest_cursor`, while paginating. Each server run
has a new `epoch`. `--kind K` (repeatable; exact like `agent.status` or a prefix ending in `.`) and `--pane pN` filter both `list` and `wait`; replies carry `filter_applied: true` (absent means an older daemon ignored the filter). `pane.output` is coalesced to the newest per pane; lifecycle events are never dropped for it. `events_lost: true` means the 512-entry journal dropped an event newer than your `--after` cursor (merged `pane.output` gaps are not losses); obtain
a fresh `api snapshot` and resume from the current event position. `server_restarted` requires
a fresh snapshot and epoch. Events are in memory and do not survive restart. `pane.output`
contains a byte count, not terminal text. Workspace/tab/pane lifecycle and accepted agent
reports are recorded; this is not a log of every keystroke or every UI state change.

## Running tests safely

> CrewDesk: the upstream smoke/installer validation commands below are historical and **NOT_RUN for this fork**. Do not execute or merely retarget them: their old binary/environment assumptions require migration. Use the reviewed [Windows guardian](team/crewdesk/w1/guardian.md) and private CrewDesk test roots; namespace/cleanup prerequisites and a built CLI+refusal guard are required. Full local packaging/installer validation is tracked for W4.

> CrewDesk：以下舊版 smoke／installer 指令屬歷史參考，不能直接執行或僅替換 binary；請先使用 guardian 與獨立測試根目錄。


The smoke tests clear inherited `CREW*` environment variables, then use their own
socket and temporary config/state/Git paths. They do not connect to the caller's pane server.
Run `cargo build --bins`, then pass `target/debug/crew` (Windows: `crew.exe`) to each script.
