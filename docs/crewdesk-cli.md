# CrewDesk CLI reference

`crewdesk-cli` is a legacy compatibility alias for `crewdesk-hub`; use `crewdesk-hub` in new scripts.

This is the command reference for scripts, agents and humans. Concepts and isolation rules live in [CrewDesk Hub CLI and isolation](crewdesk-hub.md); the agent-facing recipe is [skills/crewdesk/SKILL.md](../skills/crewdesk/SKILL.md). The built-in help (`crewdesk-hub --help`, `crewdesk-hub pane --help`, `crewdesk-hub plugin --help`, ...) is always the final word on flags; this page maps the whole surface and states the output contract.

## 1. Binaries

| Binary | Role | Use it for |
|---|---|---|
| `crewdesk-hub.exe` (`crewdesk-hub` on portable Unix builds) | CLI and background daemon | Scripts, agents, CI, hooks. Always safe to capture output and exit codes. |
| `crewdesk.exe` | Desktop GUI | Humans. With no arguments it opens the desktop. With arguments (`doctor --json`, `pane list`) it runs the same CLI against the same endpoint. |
| `crewdesk-cli.exe` | Legacy alias of `crewdesk-hub` | Existing scripts only. Same code, no deprecation warning on stderr. |
| `crewdesk-shim.exe` | Pane PATH shim for `claude`/`codex`/`agy` | Not called by hand. See [agent-injection.md](agent-injection.md). |
| `crew.exe` | Refusal guard for the original Crew command name | Prints the new CLI name and exits **2**. Does not load the library, use IPC or start a daemon. |

GUI-subsystem caveat: `crewdesk.exe` is a Windows GUI-subsystem program. When cmd.exe or PowerShell runs it at a prompt, or assigns its output to a variable, the shell does not wait for it and exit codes are unreliable. Scripts and agents should call `crewdesk-hub.exe`. If `crewdesk.exe` must be used, pipe or redirect its output (`| Out-String`) or use `Start-Process -Wait`.

Keep `crewdesk.exe`, `crewdesk-hub.exe`, `crewdesk-cli.exe` and `crew.exe` from the same build in one directory.

`crewdesk-hub help <command>` is the same as `<command> --help`. `crewdesk-hub --version` (also `-V`, `version`) prints `crewdesk-hub X.Y.Z` and never connects to or starts a daemon. Add `--json` (`crewdesk-hub version --json`, `crewdesk-hub -V --json`) to get `{"version":"X.Y.Z"}` instead.

## 2. Output contract

This contract is frozen for the 0.x line. Hooks, skills and the desktop rely on it.

### Exit codes

| Code | Meaning |
|---|---|
| `0` | Success. |
| `1` | Runtime or server error: the request was valid but failed (pane not found, timeout, no server, daemon refused, a server-side config error such as `source-file` with a bad file). |
| `2` | Usage or environment error detected client-side, before any side effect: bad flag or flag value, missing or extra argument, unknown command or subcommand, or an interactive-only command run without a terminal. |

Argument errors exit 2 in every command group (an unknown top-level command also prints a `Did you mean` line naming the command when X is within edit distance 2 of a known command; valid tmux-style commands are never intercepted): the API groups, `doctor`, `attach-workspace`, `kill-session`, `api serve|schema`, `plugin`, `profile`, `account`, `lan`, `machine`, `federation`, `--machine`, `integration`, `orchestrator`, `workflow`, `decision` and unknown top-level commands. Checks that need the daemon or the file system (a missing pane or session, a plugin that is not installed, an invalid plan or workflow file, an unreachable machine) are runtime errors and exit 1. `integration subagent-hook` deliberately exits 0 even on bad input so an agent hook never fails.

### Stdout and stderr

- **API groups** (`pane`, `agent`, `api`, `session`, `server`, `workspace`, `tab`, `worktree`, `events`, `peer`, `msg`, `collab`, `task`, `guard`, `agent-session`) print `{"result": ...}` on **stdout** on success. Exceptions: `pane read`, `agent read` and similar text replies print raw text; `guard` prints human-readable output by default and `{"result": ...}` with `--json`.
- **Runtime failures** of the API groups print `{"error":{"code","message"}}` on **stderr**, one line, and exit 1.
- **Usage errors** of `pane`, `agent`, `api`, `session`, `server`, `workspace`, `tab`, `worktree`, `events`, `guard` and `agent-session` are plain text on **stderr** and exit 2: a `crewdesk-hub: <reason>` line, then a hint line ``Run `crewdesk-hub <group> --help` for usage.`` Nothing is printed on stdout.
- **Usage errors** of `peer`, `msg`, `collab` and `task` stay single-line JSON on stderr (`{"error":{"code":"invalid_argument","message":...}}`) and exit 2, so hooks can parse stderr as one JSON value.
- `--machine` keeps its JSON error shape (`{"error":{"code":"remote_error",...}}` on stderr); a usage error there exits 2, a remote or transport failure exits 1.
- Every other human-readable error line from the CLI is prefixed `crewdesk-hub: ` (for example `crewdesk-hub: usage: crewdesk-hub kill-session -t NAME`). Read the exit code first, then stderr.
- A one-shot command (`ls`, `kill-session`, `send-keys`, `split-window`, ...) exits 1 when the daemon's reply is missing or cut off.
- Tables use Unicode glyphs only on a terminal. When stdout is not a terminal, `NO_COLOR` is set to a non-empty value, or `TERM=dumb`, they fall back to ASCII (`doctor` today).
- Shell completion: `source <(crewdesk-hub completions bash)`; `crewdesk-hub completions powershell | Out-String | Invoke-Expression`. zsh and fish: redirect the script into your completions directory.
- Machine-readable shapes: `crewdesk-hub schema --list`, then `crewdesk-hub schema doctor`.
- Never parse human text when a JSON form exists. Read IDs (`pN`, `wN`, `tN`) from the JSON; do not guess them.
- Commands that accept `--json` print JSON only with that flag (see the command map: only commands whose help lists `--json`). There is no global `--json`.
- Pass `--` before text that starts with `-`, or use `--opt=value` for values that start with `--`.

### Interactive terminal requirement

These need an interactive terminal (TTY) and exit **2** with a hint when stdin/stdout is a pipe or redirect:

- bare `crewdesk-hub` (attach to the last session or create one)
- `crewdesk-hub new` without `-d`
- `crewdesk-hub attach`
- `crewdesk-hub attach-workspace wN`

A refused run has no side effect: it never starts a daemon, creates a session, registers a client or resizes a live session. When the command would only attach (not create), the daemon's answer comes first: no daemon is `server_not_running` (exit 1), and a missing target is `can't find session: NAME` / `can't find workspace: wN` (exit 1). Only an attach that would have succeeded is refused with exit 2. Bare `crewdesk-hub` with no daemon or no session falls back to creating one, so it is refused with exit 2 before anything starts.

Non-interactive alternatives: `crewdesk-hub new -d -s NAME` (create in background), `crewdesk-hub session list`, `crewdesk-hub pane list`.

### error.code

| `error.code` | Meaning and handling |
|---|---|
| `pane_not_found` | The pane id is gone. Run `pane list` and use the current id. |
| `agent_not_found` | The pane has not reported an agent yet (or the name is wrong). Wait for its hook to call `pane report-agent`, or check `agent list`. |
| `timeout` | A wait expired. The work may still be running; `read` first, then decide. A timeout does not mean input was not sent. |
| `agent_blocked` | The agent is waiting for approval or a question. Send no input; read the screen and ask the human. |
| `agent_prompt_stalled` | The prompt was sent but the agent did not start. `read` before resending. |
| `invalid_argument` | Fix the arguments and retry. Nothing was sent. |
| `pane_input_failed` | The pane did not accept the input within 2 s, or its input is gone. The input may be missing or partial, and a later Enter was not sent. `read` before resending. |
| `session_not_found` | There is no such session. Report it; do not create one implicitly. |
| `server_not_running` | No daemon is running. API commands print this JSON and exit 1; start one with `new -d -s NAME` only if that is your job. |
| `message_conflict` | `msg send` reused a `--key` with different content. |
| `remote_error` | A `--machine` / federation call failed on the remote side or transport. |
| `guard_paused` | Global input pause (`guard pause-all`) is active. Usually nothing was written; if the pause landed after a paste, the text stays in the pane without its Enter, so inspect the pane or composer before retrying. Wait for a human to run `guard resume-all`. |
| `pane_held` | The target pane is held for Human Takeover (`guard hold <pN>`). Usually nothing was written; if the hold landed after a paste, the text stays in the pane without its Enter, so inspect the pane or composer before retrying. Wait for a human to run `guard release <pN>`. |
| `command_blocked` | Sensitive-command guard refused a shell command (`guard-commands = block`). Nothing was written; ask a human or inspect with `guard check`. |
| `forbidden` | The caller is not permitted to perform this control action (for example `guard release` / `guard resume-all` or human-only `task` controls called from inside an agent pane with `CREWDESK_PANE_ID` set). |

Example failure:

```sh
$ crewdesk-hub pane get p999
# stderr: {"error":{"code":"pane_not_found","message":"pane not found: p999"}}   exit 1
```

## 3. Targets and identifiers

- Pane ids are `p<N>` (tmux-style `%<N>` is accepted). Workspaces are `wN`, tabs `tN`; they survive rename and restart (processes do not).
- Pane TARGET is one of `<id>`, `--pane ID`, or `--current` (the `$CREWDESK_PANE_ID` of the calling pane). An omitted pane target uses the caller's pane when set, else the focused pane of the most recently used session.
- Agent `<target>` is a pane id or an agent name matching `[a-z][a-z0-9_-]{0,31}` that does not look like a pane id.
- `--until S` is one of `idle|working|blocked|done|unknown`, repeatable (default: idle, done, blocked). `--timeout MS` is in milliseconds; omitted means wait without limit, so always pass one.

## 4. Command map

Authoritative sources: `API_COMMANDS` and the pane/agent parsers in [src/api/cli/](../src/api/cli/), the top-level dispatch in [src/lib.rs](../src/lib.rs), tmux-style commands in [src/commands.rs](../src/commands.rs). Square brackets are optional.

### 4.1 Pane (`pane`)

| Command | Purpose |
|---|---|
| `pane list [--session NAME]` | All panes with status. |
| `pane get <id>` / `pane current [--pane ID \| --current]` | One pane. |
| `pane split [TARGET] --direction right\|down [--ratio F] [--cwd PATH] [--focus \| --no-focus] [--command TEXT \| --profile NAME] [--account NAME \| --no-account]` | Create a worker pane. Returns `result.pane.pane_id`. The new pane keeps the source pane's account unless `--account` or `--no-account` is given. |
| `pane swap <a> <b>` | Swap two panes of one tab. |
| `pane focus <id>` / `pane focus --direction left\|right\|up\|down` | Move focus. |
| `pane zoom [TARGET] [--toggle \| --on \| --off]`, `pane layout <name> [--window N] [--session NAME]`, `pane auto-focus <id> on\|off` | View state. |
| `pane rename <id> <label>` / `--clear` | Label a pane. |
| `pane close <id> [--dry-run]` | Close a pane (destructive; `--help` never closes). |
| `pane read <id> [--source visible\|recent] [--lines N]` | Plain text. |
| `pane send-text <id> <text>`, `pane send-keys <id> <key>...`, `pane run <id> <command>` | Send text (no Enter), keys (`Enter C-c Up`), or command plus Enter. |
| `pane submit <id> <text> [--settle-ms N]` | Checked paste plus one Enter (settle 0..10000, default 2000). Never retry an `unconfirmed` result blindly; see the skill. |
| `pane wait-output <id> (--match TEXT \| --regex PAT) [--source S] [--lines N] [--timeout MS]` | Wait for output. |
| `pane report-agent <id> --source ID --agent LABEL --state idle\|working\|blocked\|unknown [--message TEXT] [--seq N] [-- RESUME_CMD...]` | Hooks report agent state. |
| `pane release-agent <id> --source ID --agent LABEL [--seq N]` | Release that report. |
| `pane report-metadata pN --source ID [--token K=V] ...` | Display metadata; see [metadata-display.md](metadata-display.md). |
| `pane ports [TARGET]` | Listening TCP ports of the processes in each pane; see [Listening ports](#listening-ports). No target = every pane. |

#### Listening ports

```sh
crewdesk-hub pane ports p3
# {"result":{"panes":[{"pane_id":"p3","ports":[{"pid":4242,"process":"node.exe","address":"0.0.0.0","addresses":["0.0.0.0","::"],"port":3000}]}]}}
```

- One entry per process and port. Its IPv4 and IPv6 sockets are merged: `addresses` has them all, `address` is the first (IPv4 before IPv6, the wildcard before specific addresses). `process` is the executable name (on Linux, the kernel's name of at most 15 characters).
- It reads the system when you run it; nothing polls or caches. Windows and Linux only; other platforms answer `not_supported`. A pane whose process tree cannot be established has an `error` field.
- Attribution follows parent process links from the pane's shell. A server whose parent process has exited (for example one started through a launcher that returned) may not be attributed to its pane. Ports opened on a pane's behalf by processes outside its tree are not listed either: Windows HTTP.sys (`HttpListener`, IIS; owned by PID 4), WSL and Docker relays, services. On Linux, sockets of other users' processes (`sudo`) are not visible.
- For a saved machine use `crewdesk-hub --machine ID pane ports`; the remote hub answers for its own panes and needs a version that has this command.

### 4.2 Agent (`agent`)

`agent list`, `agent get <target>`, `agent read <target> [--source visible|recent] [--lines N]`, `agent send-keys <target> <key>...`, `agent focus <target>`, `agent prompt <target> <text> [--wait [--until S]... [--timeout MS]]`, `agent wait <target> [--until S]... [--timeout MS]`, `agent rename <target> <name> | --clear`.

An agent that finished its turn while its subagents still run is `working`, so `--until done` waits for them. A subagent that has sent nothing for 30 minutes is no longer counted.

### 4.3 Session, server, snapshot

| Command | Purpose |
|---|---|
| `session list [--json]` | List sessions (JSON reply as with other API groups). |
| `server stop [--dry-run]` | Stop the daemon and every pane. Destructive; agents must not run it. `--dry-run` reports the sessions, panes and agents it would end. |
| `status [--attention] [--state S]... [--json]` | Read-only table of every agent, most urgent first; see below. |
| `api snapshot` | Whole-state JSON snapshot. |
| `api serve` | Newline-delimited JSON bridge on stdin/stdout; replies carry the request id. |
| `api schema` | Describe bridge methods and the `params.args` array. |
| `events list\|wait [--after N] [--epoch E] [--limit N] [--timeout MS] [--kind K]... [--pane pN]` | Bounded event journal (512 entries). `wait` defaults to a 30 s timeout. Filters: see below. |
| `completions <bash\|zsh\|fish\|powershell>` | Print a static shell completion script (top-level commands and group subcommands). Installs nothing. Unknown or missing shell exits 2. |
| `schema [NAME] [--list]` | JSON Schema (draft 2020-12) of the `--json` output of `status`, `doctor`, `events` (list and wait) and `version`. `--list` prints the names; an unknown name exits 2. Offline. |
| `mcp serve\|config [--client claude\|claude-desktop\|codex\|generic\|all] [--json]` | CrewDesk's own MCP server and print-only setup snippets; bare `mcp` prints help. See [mcp.md](mcp.md). |
| `ls --json` / `list-sessions --json` | Same as `session list --json`. |
| `help <command> [<sub>]` | Same as `<command> [<sub>] --help`, e.g. `help pane list`. |
| `doctor [--json] [--verbose]` (alias `--doctor`) | Health-check list that works without a daemon; exit 1 if any check fails. See 4.3b. |

### 4.3b `doctor`

`crewdesk-hub doctor` (also `crewdesk-hub --doctor`) runs a list of checks and never needs a running daemon. An unreachable daemon is one failed check, not an error that stops the rest. Each check has an `id`, a `status` (`pass`, `warn` or `fail`), a `summary` and, when not passing, a `hint` (also under `fix`) that says what to do.

| `id` | Checks | Fails when |
|---|---|---|
| `daemon` | The daemon answers on the endpoint | It does not (hint: `crewdesk-hub new -d -s main` or open the desktop app) |
| `version` | Client and daemon versions match | Never fails; warns on mismatch or when the daemon is unreachable |
| `paths` | Endpoint name, home, config path, this executable | The path overrides (`CREWDESK_*`) are invalid |
| `config` | The config file parses (a missing file means defaults) | The file exists but does not load |
| `shim` | `crewdesk-shim` sits beside the hub | Never fails; warns when missing |
| `shim_dir` | The injection shim directory is materialised and complete | Never fails; warns (hint: `integration inject-prepare`) |
| `injection_bundle` | The injection bundle exists | Never fails; warns |
| `agent.claude`, `agent.codex`, `agent.agy` | The CLI is on `PATH` (the CrewDesk shim directory is skipped, so the real CLI is shown); the resolved path is reported | Never fails; warns when missing |
| `mcp_registered` | Claude Code or Codex config registers CrewDesk's MCP server (read-only; see [mcp.md](mcp.md)) | Never fails; `pass` when registered, otherwise `skip` (with the fix command as a hint; panes get the server injected automatically) |
| `mcp` | `<this exe> mcp serve` answers `initialize` and `tools/list` over stdio within 5 s | It does not answer |
| `environment` | Color or terminal hazards (`NO_COLOR`, `TERM=dumb`, `CLICOLOR=0`, `FORCE_COLOR=0`) | Never fails; warns |
| `crashes` | Panic records of this CrewDesk home (see [Crash records](#crash-records)); paths are listed | Never fails; warns when a crash was recorded in the last 7 days |

Exit code: `0` when no check failed (warnings are fine), `1` when any failed, `2` for a usage error (`doctor --bogus`). `doctor help`, `doctor --help` and `doctor -h` print help and exit 0.

Text output is an aligned table with `✓`, `!`, `✗` and `-` (skipped) markers; when stdout is not a terminal, `NO_COLOR` is set and non-empty, or `TERM=dumb`, it uses `[ok]`, `[!!]`, `[xx]` and `[--]`. `--verbose` adds per-check details. When the daemon is reachable, the older daemon lines (`Client X / daemon Y (PID N)`, `Daemon executable:`, `Pane colors:`, ...) follow the table.

`--json` prints `{"result":{"ok":bool,"checks":[{"id","status","summary","hint","fix","details"}],...}}` on stdout, with the same exit code. `result` also keeps the daemon fields (`version`, `pid`, `socket`, `executable`, `started_at_unix_ms`, `environment_hazards`, ...) when the daemon answered, plus `client_version`, `client_executable` and `client_socket`. Not covered: `crewdesk-hub integration doctor` (per-agent detection) stays a separate command.

#### Crash records

A panic in the hub, the desktop or a CLI process writes one JSON file to `<CrewDesk home>/crashes/` (`%APPDATA%\crewdesk\crashes` by default on Windows): `time`, `time_unix_ms`, `version`, `role` (`hub`, `desktop`, `cli`, `mcp`, `remote-api`), `pid`, `thread`, `location`, `message`, `backtrace` and `handled`. Release builds are stripped, so there the `backtrace` has few names and `location` is the useful field.

- Nothing is sent anywhere. No environment variables, arguments or terminal contents are collected, but a panic message can quote data the program was processing: read a record before you share it.
- A record is at most 48 KiB. The newest 20 crashes (`crash-*.json`) and, apart from them, 10 handled panics (`handled-*.json`) are kept.
- `handled` panics are bugs the program survived (for example a failed API request, or a terminal parser failure that reset a pane); doctor lists them and does not warn. Known decoder failures on untrusted JPEG data are not recorded, and neither is the panic from writing to a pipe whose reader has left.
- `doctor` shows the newest five (`--json`: all, under the check's `records`). Delete the files to clear the warning.

### 4.3a `status` and event filters

`crewdesk-hub status` prints one table of every agent, sorted needs-input, done, working, idle, unknown. Columns: pane, workspace/tab, agent, state (ASCII glyph plus word), message, cwd. It ends with a summary such as `2 need input, 1 done, 3 working`.

- `--attention` keeps only blocked and done agents.
- `--state S` (repeatable) keeps `idle|working|blocked|done|unknown`.
- `--json` prints `{"result":{"agents":[...],"counts":{...}}}`; each agent is the same object as in `agent list`.
- Read-only; it never starts a daemon. With no daemon it prints `server_not_running` JSON on stderr and exits 1. A bad flag exits 2 with a hint and an example. `status --help` prints its own help.

`events list|wait` filters:

- `--kind K` (repeatable): an exact kind such as `agent.status`, or a prefix ending in `.` such as `agent.`.
- `--pane pN` (or `%N`): only events of that pane.
- `wait` returns only on a matching event or at `--timeout`, so unrelated pane output does not wake it: `crewdesk-hub events wait --kind agent.status --pane p1 --timeout 30000`.
- Coalescing: `pane.output` is kept once per pane (newest only). Lifecycle events (`agent.*`, `pane.closed`, `task.*`, ...) are never dropped for it.
- `events_lost` is `true` only when the 512-entry journal dropped an event newer than your `--after` cursor. A merged `pane.output` gap is not a loss.
- Replies include `"filter_applied": true`. The CLI checks it: when a filtered read (`--kind` or `--pane`) comes back without it, the running hub predates event filters, and the CLI exits 1 with `unsupported_by_daemon` instead of printing unfiltered events. Restart the hub with the new build.
- Bad filters (`--kind ""`, `--pane x`, more than 32 kinds, a kind over 64 bytes) exit 2 with an example. The daemon refuses the same lists with `invalid_argument`.

### 4.4 Workspaces, tabs, worktrees

`workspace list|get|create|rename|move|focus|close`, `tab list|get|create|rename|move|focus|close` (stable `wN`/`tN` ids, `--workspace ID|NAME`, `--cwd`, `--env K=V` repeatable, `--command TEXT|--profile NAME`, `--account NAME`, creation defaults to `--no-focus`). `tab move ... --to-workspace` transfers a live tab. See [workspace-move.md](workspace-move.md).

`worktree list|create|open|remove [--dry-run]` (`--repo PATH`, `create --path PATH --branch NAME [--base REF] [--no-open] [--command TEXT|--profile NAME] [--account NAME]`, `remove --path PATH [--discard-build-output] [--delete-merged-branch]`). Removal refuses active, dirty, ignored-file, locked and primary checkouts and keeps the branch unless the flags say otherwise; see [Opt-in cleanup on remove](automation.md#opt-in-cleanup-on-remove). `workspace close`, `tab close`, `pane close`, `worktree remove` and `server stop` accept `--dry-run`; see [Preview with `--dry-run`](#preview-with---dry-run).

### 4.5 Messages and tasks

- `peer list`; `msg send --from NAME --to NAME --key KEY --kind handoff|review|question|answer|done --summary TEXT [--reply-to ID] [--repo-root ABS --file REL ...]`; `msg list --to NAME [--open|--unread] [--after CURSOR] [--limit 1..100]`; `msg read ID`; `msg ack ID --by NAME --stage read|done [--result ok|failed] [--note TEXT]`. See [inbox.md](inbox.md).
- `collab schema|agents|register|heartbeat`; `task create|list|get|claim|accept|progress|complete|fail|approve|revise|pause|resume|takeover|cancel|done|reassign`. See [design/crew-car.md](design/crew-car.md) for the model.

### 4.5a Input guard (`guard`)

| Command | Purpose |
|---|---|
| `guard hold <pN> [--reason T] [--json]` | Hold one pane (Human Takeover). Refuses API input (`pane_held`) while human typing keeps working. Drops when the pane closes. |
| `guard release <pN> [--json]` | Release a held pane. Refused (`forbidden`) when `CREWDESK_PANE_ID` is set. |
| `guard pause-all [--reason T] [--json]` | Pause all API input across the daemon (Kill Switch, `guard_paused`). |
| `guard resume-all [--json]` | Resume all API input. Refused (`forbidden`) when `CREWDESK_PANE_ID` is set. |
| `guard status [--json]` | Show `paused_all`, `held` panes (`[{pane, reason, since_ms}]`), and `commands` (`block`\|`off`). |
| `guard check <text> [--json]` | Check whether `<text>` matches sensitive-command rules (`git-push-force`, `rm-rf`, `remove-item-recurse-force`, `rd-s`, `git-reset-hard`, `git-clean-force`). |

- Default output is human-readable; pass `--json` for `{"result": ...}` (usage errors exit 2).
- `hold` and `pause-all` are allowed from anywhere (fail-safe). `release` and `resume-all` check `CREWDESK_PANE_ID` so only a human outside an agent pane hands control back; this is a responsibility check, not cryptographic authentication.
- Command rules apply to `pane run`, and to `pane send-text` / `pane submit` on panes with no reported or detected agent. Agent prompts are never rule-checked. Configure with `guard-commands = block|off` (default `block`, runtime `set`).
- The guard is checked again under the lock that performs each write, so a hold or pause-all that lands between a paste and its delayed Enter stops the Enter (the pasted text is left uncommitted; `pane submit` reports `unconfirmed` / `guard_blocked_before_enter`). `pane resume` is refused like other input.
- `--command` on `pane split`, `workspace create`, `tab create` and the legacy `split-window` / `new-window` is refused during pause-all and rule-checked before anything is created. The legacy CLI `send-keys` obeys hold and pause-all (no command rules). Human input is never guarded: terminal and desktop typing, and the human `:` prompt, including `:` `new-window` / `split-window` with a command.
- Journal events: `guard.hold`, `guard.release`, `guard.pause_all`, `guard.resume_all`, `guard.blocked` (`{pane, rule}` — never the command text). `pane get` / `pane list` include `"held": {"reason", "since_ms"} | null`.

### 4.5b Agent sessions (`agent-session`)

| Command | Purpose |
|---|---|
| `agent-session start claude\|codex\|agy\|gemini [--cwd DIR] [--model NAME] [--approval read-only\|ask] [--allow-unenforced] [--pane pN] [--prompt TEXT]` | Start a structured protocol agent owned by the hub; returns `{"session":"sN"}` at once. |
| `agent-session list` | Snapshot of all sessions (`daemon_epoch`, `revision`, `sessions` with the transcript tail). |
| `agent-session read sN` | One session with every kept transcript entry. |
| `agent-session prompt sN TEXT [--epoch E]` | Start a turn; replies once the session is `working`. |
| `agent-session steer sN TEXT [--epoch E]` | Add input to the running turn (Codex only; others `unsupported`). |
| `agent-session respond sN REQUEST_ID (--option ID \| --answer [ID=]VALUE ... \| --deny [--message TEXT] \| --cancel) [--epoch E]` | Choose a permission option, answer questions, decline, or cancel. |
| `agent-session interrupt sN [--epoch E]` | Interrupt the running turn. |
| `agent-session stop sN [--epoch E]` | Stop a live session; remove an ended one. |
| `agent-session wait sN [--state S]... [--timeout MS]` | Wait for `idle`, `blocked`, `exited` or `failed` (default all four; 300000 ms). |

- Output is always `{"result": ...}`; `--json` is accepted and changes nothing.
- Find the request ID and its `questions` in `list` or `read`. Each question shows its ID,
  header, prompt, options, and whether it is secret. For example,
  `agent-session respond s3 r7 --answer color=blue --answer size=large` answers two questions.
  Give every ID. For multi-select, repeat `--answer` with the same ID. For one question,
  `--answer VALUE` also works. Secret answers appear as `(hidden)` in session history.
- On the local desktop card, click a listed option to answer one non-secret, single-select
  question when its text and choices fit. For other questions, click the terminal hint to
  copy the command, fill in the answers, and run it on the session's hub.
- Error codes: `session_not_found`, `session_ended`, `stale_epoch`, `read_only_unenforced`,
  `too_many_sessions`, `program_not_found`, `unknown_request`, `unknown_option`, `not_ready`,
  `agent_busy`, `unsupported`, `agent_unresponsive`, `outcome_unknown`, `agent_write_failed`,
  `timeout`, plus the
  guard's `guard_paused` / `pane_held` for `prompt`, `steer`, `respond --option`, `respond --answer` and
  `start --prompt`. See [automation.md](automation.md#hub-owned-agent-sessions).

### 4.6 Profiles

`profile list [--json]` (also remote). Local only: `profile add NAME --command CMD [--arg A]... [--env K=V]... [--cwd DIR] [--description TEXT] [--force]`, `profile remove NAME`. Prefer isolated tool directories such as `CODEX_HOME` over putting API keys in profiles.

### 4.6.1 Accounts

`account list [--json]` (also remote, names and descriptions only). Local only: `account add NAME [--description TEXT]`, `account remove NAME [--purge]`. An account keeps one person's tool sign-ins in `CREWDESK_HOME/accounts/NAME/` and is used with `--account NAME` on `workspace create`, `tab create` and `pane split`; it combines with `--profile` and `--command`. The hub sets `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GH_CONFIG_DIR`, `GEMINI_CLI_HOME`, `GCM_NAMESPACE` and the marker `CREWDESK_ACCOUNT` from the name; they win over every `--env` and profile value, and `CREWDESK_ACCOUNT` is a reserved `--env` key. Local `account list --json` returns `{"accounts":[{name, description, root, logins:{claude, codex, gh}}]}`, where each login is only whether the file exists. `remove` keeps the data and prints its path; `--purge` unregisters first, then is refused (and re-registers the name) while a live pane uses the account or the hub cannot be checked, and otherwise deletes the data. Names follow the profile rule except that the Windows device names (`con`, `prn`, `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`) are refused. An unknown name fails with `account_not_found`. A hub older than accounts ignores `--account`; the CLI then fails with `account_unsupported`, naming the pane that was already created with the default login. Pane JSON has `account` (name or null). See [accounts.md](accounts.md), including what is not isolated on Windows.

### 4.7 Plugins and integrations

- `plugin marketplace list|search|show`, `plugin inspect`, `plugin install`, `plugin link`, `plugin update`, `plugin list`, `plugin enable|disable|unlink|uninstall ID`, `plugin action list|invoke`, `plugin log list`. Install/link show the exact manifest and ask for approval. See [plugins.md](plugins.md).
- `integration list|doctor|explain|report|codex-progress|claude-compact|subagent ...|subagent-hook|inject-prepare|image-preview`, and `mcp serve|config` (CrewDesk's own stdio MCP server and its setup snippets for Claude Code, Codex and other clients). See [agent-injection.md](agent-injection.md) and [mcp.md](mcp.md).
- `image show PATH [--pane pN] [--title T]`: show a PNG in the pane's floating image card. See [image-preview.md](image-preview.md).

### 4.8 Machines, federation, LAN

- `machine add|list|rename|enable|disable|remove|status|reconnect|attach`, `federation [list|workspaces|agents|watch]`, and `--machine ID|LABEL [--timeout-ms N] <group> ...` to route one command to a remote machine. `--machine` never falls back to local and never retries a possibly delivered request. See [ssh-federation.md](ssh-federation.md).
- `lan enable --listen ADDR [--allow-cidr CIDR]... [--max-conns N]`, `lan disable`, `lan status [--json]`, `lan pair`, `lan devices [--json]`, `lan revoke DEVICE_ID|NAME`. An unknown `lan` or `profile` subcommand or wrong argument shape exits 2 before any config or LAN directory is read. LAN is off by default; pairing grants full local-user access including running commands.

### 4.9 Automation

`orchestrator propose|plan|run|status`, `workflow plan|advance|run`, `decision status|examples|route|skills|retrieve|recall|remember|compress`. Plans are explicit JSON files; execution, GitHub writes and hosted CI are opt-in (`--execute`, `--allow-ci`). See [automation.md](automation.md).

### 4.10 tmux-style session commands

`crewdesk-hub new [-d] [-s NAME]`, `attach [-t NAME]` (alias `a`), `ls`, `kill-session -t NAME`, `kill-server`, `keys`, `capture-pane -p [-t S]`, `send-keys [-t S] KEYS`, `source-file [PATH]`, `split-window [-h] [--command COMMAND]`, `attach-workspace wN`. Any other tmux-style word (for example `set mouse off`, `bind-key`) is sent to the running server as a command line. `kill-server` also deletes saved layouts.

`--help` / `-h` anywhere (except as a command payload or `split-window -h`) prints help before attaching, starting a server or mutating state. For destructive commands (`kill-*`, `pane|workspace|tab close`, `worktree remove`, `server stop`, `plugin uninstall|unlink`, `machine remove`) help always wins and nothing is executed.

## 5. Non-interactive use

Confirmed against the parsers; flags not listed here do not exist.

| Need | Flag |
|---|---|
| Approve plugin install/link/update/agentcmd without a prompt | `--yes` (`plugin install ID --yes`) |
| Pair a LAN machine without echoing the code | `machine add lan://HOST:PORT --code - --fingerprint sha256:... --label TEXT` reads the code from stdin |
| Pin the hub identity when pairing | `--fingerprint sha256:...` (verify it against `lan pair` output) |
| Replace an existing managed profile | `profile add NAME ... --force` |
| JSON instead of text | `--json` on `session list`, `profile list`, `account list`, `doctor`, `lan status|devices`, `machine list|status`, `federation`, `plugin ... list|show|inspect|search`, `integration list|doctor|explain` |
| Skip the connection probe | `machine add HOST --no-probe` |
| Read a decision input from stdin | `decision ... --input -` |

### Preview with `--dry-run`

`pane close`, `tab close`, `workspace close`, `worktree remove` and `server stop` accept `--dry-run` (place it before any `--`). The target is resolved and checked exactly as for the real command; nothing is closed, removed, stopped or recorded, and the daemon is never started.

```sh
crewdesk-hub pane close p3 --dry-run
# {"result":{"dry_run":true,"would":{"close":[{"pane_id":"p3","agent":"claude","state":"working",...}],"closes_tab":false,"closes_workspace":false}}}
```

- `worktree remove --dry-run` runs every removal check and reports `{"remove":{path,branch}}`; refusals keep their codes (`worktree_dirty`, `worktree_in_use`, ...). With `--discard-build-output` the plan adds `discarded` and `discarded_count`; with `--delete-merged-branch` it adds `branch_result.would_delete`.
- `server stop --dry-run` reports the sessions, panes and agents it would end.
- Every plan has `"stops_server"`: `true` when the hub would exit afterwards (`server stop`, or a close that ends the last workspace), `false` otherwise.
- A missing target exits 1 with the usual code. `--dry-run` on any other command, given twice, with a value, or after `--` is a usage error (exit 2).
- It is a separate request variant: an older daemon rejects it (unknown variant) instead of executing, so the real action never runs by mistake.

For other risky actions use the read-only forms: `orchestrator plan FILE`, `workflow plan FILE`, `plugin inspect`, `integration explain`.

## 6. Idempotency and safe retries

| Operation | Mechanism |
|---|---|
| `pane report-agent` / `release-agent` | `--seq N` must increase; an older report returns `applied: false` and changes nothing. Use one unique `--source` per agent process. |
| `msg send` | `--key KEY` deduplicates; resending the same key and content returns the stored message with `deduplicated: true`; changed content returns `message_conflict`. |
| `profile add` | Fails with `invalid_argument` if the name exists unless `--force`. |
| `account add` | Fails if the name exists; existing account data and `codex/config.toml` are never overwritten. |
| `pane report-metadata` | `--seq N` and `--ttl-ms N` bound stale updates. |
| `events list` | `--after CURSOR` with `--epoch E` resumes without duplicates; a changed epoch means the daemon restarted. |
| Waits (`wait-output`, `agent wait`, `agent prompt --wait`) | A timeout does not mean the input was not sent. `read` before re-sending. `pane submit` is never safe to retry blindly. |

## 7. Tracing and diagnostics

- `CREWDESK_LOG=/path/to/file` makes the daemon and CLI append timestamped lines (`[epoch ms] message`). The file rotates once to `<file>.1` above 8 MiB. Unset means no logging; a failing write is dropped silently.
- `crewdesk-hub events list|wait` (with `--kind`/`--pane`) is the structured, resumable stream of state changes.
- Panics leave local [crash records](#crash-records), which `doctor` reports.
- `crewdesk-hub doctor --json` returns `ok`, a `checks` list (see 4.3b), `version`, `pid`, `executable`, `socket`, `client_executable`, `client_socket` and `environment_hazards`. Compare `client_socket` with the daemon `socket` when a command seems to reach the wrong hub. It is diagnostic only; do not restart a running daemon because of it.
- Isolation variables: `CREWDESK_HOME`, `CREWDESK_SOCKET`, `CREWDESK_CONFIG`, `CREWDESK_STATE`, `CREWDESK_PLUGIN_HOME`, `CREWDESK_INBOX_STORE`, `CREWDESK_MACHINES`. See [crewdesk-hub.md](crewdesk-hub.md).

## 8. Examples

Orchestrate a worker pane (inside a CrewDesk pane):

```sh
test -n "$CREWDESK_PANE_ID" || { echo "not inside CrewDesk" >&2; exit 2; }
W=$(crewdesk-hub pane split --current --direction right --no-focus | jq -r .result.pane.pane_id)
crewdesk-hub pane run "$W" "cargo test"
crewdesk-hub pane wait-output "$W" --regex 'test result' --timeout 300000
crewdesk-hub pane read "$W" --source recent --lines 80
crewdesk-hub pane close "$W"
```

Start a session from a script and inspect it:

```sh
crewdesk-hub new -d -s ci          # not bare `new`: that needs a terminal
crewdesk-hub session list --json
crewdesk-hub doctor --json
```

Hook reporting and a peer handoff:

```sh
crewdesk-hub pane report-agent "$CREWDESK_PANE_ID" --source my-hook --agent codex --state working --seq 3
crewdesk-hub msg send --from builder --to reviewer --key pr-12-ready --kind handoff --summary "PR 12 ready for review"
```

Non-interactive plugin and profile setup:

```sh
crewdesk-hub plugin inspect owner/repo --json
crewdesk-hub plugin install owner/repo --yes
crewdesk-hub profile add reviewer --command codex --arg exec --env CODEX_HOME=C:/agents/reviewer --force
printf '%s' "$CODE" | crewdesk-hub machine add lan://10.0.0.5:7788 --label desk --code - --fingerprint sha256:ABCD...
```
