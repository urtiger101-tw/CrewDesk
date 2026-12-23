# CrewDesk agent injection

CrewDesk ships its **own** hooks, MCP server and skill, and gives them to Claude Code,
Codex and Antigravity (`agy`) **per session**, only for agents started inside a CrewDesk
pane. CrewDesk never writes any provider's configuration: not `~/.claude`,
`~/.claude.json`, `~/.codex` (hooks.json, config.toml, skills), `~/.gemini`, and not any
project `.claude`, `.codex` or `.agents` directory.

## How it works

1. Before it spawns panes, the hub materialises, under CrewDesk's own home
   (`CREWDESK_HOME`, the `home` shown by `crewdesk-hub integration doctor`):

   ```text
   <home>/shims/<sha16>/claude.exe, codex.exe, agy.exe, .crewdesk-shims
   <home>/integrations/<sha16>/inject.json
   <home>/integrations/<sha16>/claude-plugin/{.claude-plugin/plugin.json, hooks/{hooks,recent}.json, .mcp.json, skills/crewdesk/SKILL.md}
   <home>/integrations/<sha16>/agy-root/.agents/plugins/crewdesk/{plugin.json, hooks.json, mcp_config.json, skills/crewdesk/SKILL.md}
   <home>/integrations/<sha16>/skills/crewdesk/SKILL.md
   <home>/integrations/active.json
   ```

   The three shim executables are one copy of `crewdesk-shim.exe` plus hard links, in a
   directory named after the shim's hash. Directories are never rewritten in place. Old
   ones are removed when the hub starts, and any errors are ignored. `crewdesk-hub
   integration inject-prepare` runs the same step by hand.
2. The shim directory goes at the front of each pane's PATH. (The pane's UTF-8 bootstrap
   then puts the CrewDesk package directory back in first place; that directory holds no
   agent CLIs.) `CREWDESK_INJECT_MANIFEST` points at `inject.json`.
3. When you type `claude`, `codex` or `agy` in a pane, the shim finds the real CLI further
   down PATH x PATHEXT. It skips its own directory and every directory that contains
   `.crewdesk-shims`. It then runs the real CLI with inherited stdio and returns the
   child's exit code unchanged. If it cannot find the real CLI, it exits with 127.
   The shim ignores Ctrl+C and Ctrl+Break itself, because the CLI handles them. When the
   console closes, it waits briefly for the CLI to exit. While the CLI runs, the shim and
   the CLI's process tree share a kill-on-close job, so killing the shim kills the tree.
   After a normal exit, the shim lifts that limit, so processes the CLI left running (dev
   servers, daemons) survive just as they would without the shim.
4. The shim adds the manifest's flags only when all of these hold:
   - `CREWDESK_PANE_ID` is set (inside a CrewDesk pane);
   - `CREWDESK_NO_INJECT` is not set (set it to opt out);
   - `CREWDESK_INJECTED` is not set (no double injection in nested sessions);
   - the manifest is readable;
   - the invocation is an agent session, not a management subcommand or flag (see below).

   An injected child gets `CREWDESK_INJECTED=1`.
5. npm `.cmd` wrappers are read and always run as `node <script>`, injected or not. This
   way the flags reach the CLI, and no argument goes through cmd.exe quoting. A batch file
   the shim does not recognise runs through cmd.exe unchanged, without injection.

`CREWDESK_SHIM_DRY_RUN=1` makes the shim print the final argv, the extra environment and
its decision as JSON instead of starting the CLI.

## Per CLI

| CLI | Session flags | Hooks | MCP | Skill | Not injected for |
| --- | --- | --- | --- | --- | --- |
| Claude Code | `--plugin-dir <bundle>/claude-plugin` | SessionStart, SessionEnd, UserPromptSubmit, PermissionRequest, Stop, SubagentStart, SubagentStop, PreToolUse, PostToolUse, PostToolUseFailure; PostToolBatch, StopFailure, Interrupt, PostCompact (manual) | `crewdesk` | `crewdesk:crewdesk` | `mcp plugin plugins config update doctor install setup-token auth agents`, `--version -v --help -h` |
| Codex | `-c mcp_servers.crewdesk.*`, `-c hooks.<Event>`, `-c hooks.state` | SubagentStart, SubagentStop, PreToolUse | `crewdesk` | pointer in the MCP server instructions | every subcommand except `exec`/`e`, `resume`, `fork`, `review`; `--version --help` |
| agy | `--add-dir <bundle>/agy-root` | PreToolUse/PostToolUse (`invoke_subagent`) | `crewdesk` | `crewdesk` | `acp agent agents changelog help install mcp mic-serve models plugin plugins remote-control update` |

Notes:

- **Claude** runs plugin hook commands through Git Bash, so the command is the quoted
  forward-slash hub path: `"C:/…/crewdesk-hub.exe" integration subagent-hook claude`.
- **Codex** runs hook commands through PowerShell on Windows, so the command is
  `& 'C:\…\crewdesk-hub.exe' integration subagent-hook codex`. Codex does not run a hook
  until it is trusted. CrewDesk passes the trust for exactly its own three session hooks in
  the same session flags (`-c hooks.state={…trusted_hash=…}`), using the hash format of
  codex 0.169. That table merges with your own `hooks.state`, so your trust records are
  kept, and nothing is saved. If a future codex changes the hash format, the CrewDesk hooks
  show as modified and do not run; MCP and the skill pointer still work. CrewDesk never
  passes `--dangerously-bypass-hook-trust`. If the hub runs with
  `CREWDESK_CODEX_HOOK_TRUST=off`, codex gets MCP only. Codex filters MCP server
  environments, so `env_vars` forwards the CrewDesk pane variables. CrewDesk sets no
  `developer_instructions`, because a `-c` value would replace your profile or project
  value. Only when the trusted hooks are injected does the codex child get
  `CREWDESK_CODEX_HOOKS_ACTIVE=1`. The doctor reports this as `hook_trust`.
- **agy** `--settings` rejects hook and MCP keys, so CrewDesk adds a plugin root with
  `--add-dir`. That root also appears in the session's workspace paths. agy writes no
  settings, trust or workspace registry entry for it. The root does show up in agy's own
  history of that conversation (its `workspace_uris`) and in agy's log. agy has no
  subagent lifecycle events: `integration subagent-hook agy` treats an `invoke_subagent`
  PreToolUse as the child's start and its PostToolUse as completion (failed when `error`
  is set).

The skill pointer for all three CLIs also travels in the `instructions` that the
`crewdesk` MCP server returns at initialize: the path of the bundle's
`skills/crewdesk/SKILL.md`. The MCP tool `crewdesk_report_status` updates the pane's
existing agent record in place, keeping its label, name and resume command, and it never
reports `blocked`, so it cannot raise a notification. A record the tool created itself is
released when the MCP client disconnects.

## Claude's own status

The same hook command also reports the state of the Claude session that owns the pane, so
`blocked` and `done` no longer depend on reading the screen. The pane's agent record then
has source `crewdesk-claude-hooks`, agent `claude` and the resume command
`claude --resume <session_id>`, which is saved with the layout for `pane resume`.

| Hook | Pane state |
| --- | --- |
| SessionStart | `idle`; records the session for resume |
| UserPromptSubmit | `working` |
| PermissionRequest; PreToolUse of `AskUserQuestion` | `blocked` |
| PostToolUse, PostToolUseFailure | ends the wait of that call only |
| PostToolBatch | ends every wait of that agent's batch, including denied calls |
| Stop | `idle` (shown as `done` while unseen); `working` if `background_tasks` lists unfinished work |
| StopFailure, Interrupt, PostCompact (manual) | `idle` |
| SessionEnd | releases the record |

- Events with an `agent_id` come from a subagent. They never change the parent's
  working/idle state, but a subagent's permission request shows `blocked`.
- Each event is stamped when its hook process starts. Events of an ended session or turn,
  and events older than the latest turn boundary, are ignored.
- The background hooks (below) can be delivered in any order. A `PreToolUse` of a call
  already reported over is ignored, as is one stamped less than a second after the `Stop`
  of its turn. A permission request that arrives before its `PreToolUse` is joined to it.
  The subagent view likewise drops a child's tool line that its `SubagentStop` overtook,
  so a stopped child stays stopped.
- A compaction is not a new prompt: `SessionStart` with `source: compact` keeps the state,
  and the continuation prompt is ignored.
- If Claude is killed before `SessionEnd`, process detection releases the record after two
  scans without it. This needs `agent_detection` on.
- Hooks are ignored in a pane where process detection shows another agent on top (for
  example a `claude -p` that Codex started).
- Your own reporter comes first. While another source (for example
  `integration report claude ... --source my-hook`) holds the pane's Claude record, the
  injected hooks do not overwrite it, and no resume command is recorded from them.
- The hook command always exits 0 and writes nothing to stdout, so it cannot approve,
  deny or add anything. It sends the hub ids, the tool name and a hash of the tool input,
  never prompt text or tool input.
- `CREWDESK_NO_INJECT` turns all of this off, like the rest of the injection.

### Cost, and which hooks Claude waits for

Every hook starts Git Bash, which starts `crewdesk-hub`: about 98 ms on a Windows
development machine, of which the hub's start is about 21 ms. Four events run around
tool calls, so they are registered with `"async": true` and Claude does not wait for
them: PreToolUse, PostToolUse, PostToolUseFailure and PostToolBatch. Claude starts them
and carries on, so a tool call does not wait for them.

The other events happen a few times a turn, and Claude waits for them, because losing or
reordering one can leave a wrong state that nothing later corrects:

| Hook | A lost or late delivery would |
| --- | --- |
| Stop, StopFailure, Interrupt, PostCompact | leave the pane `working` |
| SessionEnd | leave the record and resume command of a closed session |
| SessionStart, UserPromptSubmit | lose the session, or the turn that later events are ordered by |
| PermissionRequest | show `blocked` after the answer, or not at all |
| SubagentStart, SubagentStop | leave a child running in the subagent view |

(`Interrupt` ignores `async`.) Claude Code does not apply a hook's `timeout` to a
background hook, so the hook process limits itself: it waits at most one second for the
hub, then exits 0. That also keeps it inside the 1.5 seconds plugin `SessionEnd` hooks
share.

Limits:

- If another `Stop` hook of yours blocks the stop, the pane can show `done` until Claude's
  next tool call. A tool call within a second of the stop does not count.
- `claude -p` cancels background hooks still running when it exits.
- A hub too busy to accept a hook within a second loses that event.
- A long-lived background command (a dev server, a monitor) keeps the pane `working`.
  It returns to `idle` at the next `Stop` that lists no unfinished work.
- `PostToolBatch`, `StopFailure`, `Interrupt` and `PostCompact` need a recent Claude Code
  (`Interrupt`: 2.1.335). Without them an interrupted or denied turn can keep its last
  state until the next prompt.
- MCP elicitation dialogs are not reported.

## Hooks installed by older builds

Earlier builds asked you to run `scripts/install_codex_subagent_hook.py`, which edited
`~/.codex/hooks.json`. That script now refuses. If those entries are still there,
`scripts/adapters/codex_hook.cmd` exits without publishing whenever
`CREWDESK_CODEX_HOOKS_ACTIVE` is set, so you do not get duplicate events. To remove them,
edit `~/.codex/hooks.json` yourself (CrewDesk will not).

## Diagnose

`crewdesk-hub integration doctor --json` reports `crewdesk_injection.status`: the shim
directory, the bundle, the manifest, the prepend arguments and notes for each agent, and
whether the current pane has the shim on PATH. It always reports
`third_party_config_written: false`.
