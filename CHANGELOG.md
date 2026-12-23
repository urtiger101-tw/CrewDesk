# Changelog

## Unreleased

- Fixed a hang of the whole hub that could follow closing a pane, tab or workspace while a
  program in it was still printing.
- The desktop and hub do much less work per screen update. The desktop repaints only what
  changed, the hub sends screens in a compact form to a desktop that supports it (older ones
  keep the previous messages), and unchanged state is no longer rebuilt or re-read. Scanning
  large Claude and Codex conversation stores for the sidebar walks them once per scan.
- Claude Code panes report working, blocked and done from Claude's own hooks, which CrewDesk
  injects as before. The hooks that run around each tool call run in the background, so Claude
  does not wait for them. A parent stays `working` while its subagents run. See
  `docs/agent-injection.md`.
- Desktop: agents that need you are listed first and flash the taskbar button; errors stay until
  read and open in full; dialogs work from the keyboard and a held Enter cannot confirm one;
  Ctrl+Shift+P opens the menu; a workspace is renamed from its sidebar row; the sidebar folds in
  narrow windows; the IME composition stays on the grid.
- Updated AcmeUI-Native to `1fc19f7`: the IME candidate window follows the caret after each repaint
  instead of lagging one step behind or opening at the mouse.
- `pane ports` lists the TCP ports a pane's processes listen on. Crashes are recorded locally and
  shown by `doctor`; nothing is sent anywhere.
- Scripts can trust the CLI more: a failed pane write is reported as `pane_input_failed`, a
  missing or cut-off reply exits non-zero, `pane submit` accepts CRLF, and waits no longer miss
  a turn that ends between two polls.
- `attach` no longer refuses an unrelated terminal as nested while a pane process is starting. A
  split too deep to be restored after a restart is refused. Pairing a LAN hub no longer times
  out while you confirm its fingerprint.
- Worktrees can be finished as well as started. All of it is opt-in:
  `worktree remove --discard-build-output` lets regenerable build output (and files identical to
  the main checkout's) go with the worktree, `--delete-merged-branch` deletes the local branch
  once it is proven merged, including squash merges, and
  `worktree create --command|--profile|--account` starts an agent in the new worktree. A refused
  removal now names the blocking paths. Symlinks and junctions are removed as links, never
  followed. See `docs/automation.md`.
- Agent sessions can answer an agent's questions, one answer per question (as t3code does).
  Codex `requestUserInput` and Claude `AskUserQuestion` requests now list their questions in
  `agent-session read` and on the desktop card. Answer with
  `crewdesk-hub agent-session respond sN REQUEST_ID --answer ID=VALUE` (repeat for each
  question, or for each choice of a multi-select question); a bare `--answer VALUE` works only
  when there is exactly one question. A missing, unknown or invalid answer is refused and the
  request stays pending, so you can correct it. The desktop card answers a single, non-secret,
  single-choice question with one click and otherwise shows the command to copy. Answers to
  secret questions never reach the journal, transcript or recordings.
- A program in a pane can report its own status with OSC 7501, as in herdr:
  `ESC ] 7501 ; state=working|blocked|idle|done|error|clear [:app=NAME] BEL`. CrewDesk uses it
  for the pane's status, below an explicit `pane report-agent` and above process detection and
  screen heuristics. `pane get` shows it as `program_status`, and `ESC ] 7501 ; ?` gets a reply
  listing the supported states. It is not saved and ends with the pane's root process; see
  `docs/agent-detection.md`.
- A terminal client that stops reading no longer stalls the hub. Each attached terminal client
  now has its own writer. A client that falls behind keeps only the newest screen and gets a
  full repaint when it reads again. Other clients and the panes keep running meanwhile, and
  shutdown still delivers the final exit message.
- A quiet GitHub Copilot CLI pane waiting on a permission or choice prompt now shows as blocked.
- Agent sessions are sturdier, following t3code: a stray or oversized stdout line no longer ends
  a Claude, Codex or ACP session, a malformed reply can no longer consume a pending handshake,
  and shortened summaries and stderr tails never split an emoji, flag or accented character.

- New accounts: several people or subscriptions can be signed in to the same agent CLIs side by
  side, each pane using its own login. `crewdesk-hub account add NAME` creates a private
  `CREWDESK_HOME/accounts/NAME/` with folders for Claude Code, Codex, gh and Gemini CLI; a pane
  opened with `--account NAME` (`workspace create`, `tab create`, `pane split`, or **Default
  shell · @NAME** in the desktop new-tab menu) gets `CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
  `GH_CONFIG_DIR`, `GEMINI_CLI_HOME` and `GCM_NAMESPACE` pointing there. The account wins over
  profile and `--env` values, a split keeps it unless `--no-account`, and the title shows
  ` · @NAME`. Only the name is saved; a pane whose account was removed restores as a plain shell
  marked `[account unavailable]`, never as the default login, and an unreadable `accounts.toml`
  never costs the rest of the layout. `account list` shows which sign-ins exist without reading
  them; `account remove` keeps the data unless `--purge`, which is refused while a pane uses the
  account. Against a hub older than accounts, `--account` fails with `account_unsupported`
  instead of silently opening the default login. Panes without an account are unchanged, also
  when the hub itself was started from an account pane. Antigravity
  (`agy`) keeps one shared login, and a gh token is separated only with
  `gh auth login --insecure-storage`; see `docs/accounts.md`.

## 0.19.0

- Image links are shown by themselves: when a link to a PNG or JPEG (an `http://` or `https://`
  URL, or a local path) appears on a pane's screen, the image opens in that pane's floating card
  with no command needed. Set `image_links` (also `image-links`) in the config to `all` (the
  default: URLs and local paths), `local` (local paths only, no network request) or `off`. JPEG
  is now supported by `crewdesk-hub image show` as well. The hub downloads only from public
  internet addresses, over http or https only, with no proxy, cookies or credentials, at most 3
  redirects, 16 MiB and 15 seconds, and the response must be a real PNG or JPEG. With `all`,
  printed text can make the hub send a GET request to a public server, which then learns the
  machine's IP address; use `image_links = "local"` or `"off"` to avoid that. See
  `docs/image-preview.md`.

## 0.18.0

- `ls` in PowerShell 7 reads normally: directory names (bold on ANSI blue) showed as light
  text on a light-blue band that looked like a selection. ANSI red to cyan backgrounds now use
  darker shades of the same hues, so default text keeps at least 5:1 contrast on them, as in
  Windows Terminal; text colours are unchanged. On Windows, new panes default to PowerShell 7
  (`pwsh -NoLogo`) when it is installed: Windows PowerShell 5.1 counts a CJK character as one
  cell on a UTF-8 console, so `ls` rows with 下午 timestamps overflowed and wrapped into blank
  rows. A `shell` set in the config still wins.
- New `crewdesk-agent-protocol` crate and `crewdesk-hub agent-protocol capabilities|probe`:
  independent adapters for each provider's structured stdio interface (Claude Code stream-json,
  Codex `app-server`, ACP for `agy acp` and Gemini). Each adapter maps its protocol to one shared
  event model (text, tool calls, permission requests, turn end with usage). It never approves a
  permission by itself and never reports a turn as done unless the agent did.
  `probe` runs only the handshake unless `--prompt` is given, asks for read-only mode, and denies
  every permission request. See `docs/design/agent-protocol-adapters.md`.
- New `crewdesk-hub agent-session start|list|read|prompt|steer|respond|interrupt|stop|wait`: the
  hub runs a Claude Code, Codex or ACP (agy, Gemini) agent through its structured protocol
  instead of a terminal pane. Its state (starting, idle, working, blocked, exited, failed) comes
  only from protocol events, never from screen silence, and `wait` lets scripts and other agents
  drive it. Sessions start read-only; agy and Gemini cannot be held read-only, so starting one
  needs `--allow-unenforced`. Every permission request waits for an explicit answer, and deny,
  cancel, interrupt and stop always work, also while `guard pause-all` or a hold applies. Each
  agent runs in a Windows job object, so stopping a session, closing its pane or shutting the hub
  down ends the agent and every tool it started. Sessions live in hub memory only.
- Desktop: an agent session started for a pane shows as a card over that pane, with the
  transcript, a prompt field, Interrupt and Stop, and the pending permission request with its full
  detail. Only "allow once" and "reject once" are offered as buttons. No button is the default,
  no key presses one, and each is disabled for 300 ms after a request appears and while the
  prompt field has focus. "Allow once" is withheld when the detail does not fit on the card. On a
  LAN hub the card is read-only. Older desktops and hubs are unaffected (new optional
  `agent_sessions` capability).
- Desktop: a dropped local hub connection reconnects by itself. The window used to stay on its
  last frame with `disconnected` until it was closed and reopened, so tab clicks did nothing.
  It now retries after 1 s, doubling to at most 15 s, and shows "reconnecting in N s" in the
  status bar; the wait resets once a connection has stayed up for 30 s, so a hub that drops
  every new connection is not hammered. A reconnection only attaches to a hub that is already
  running: it never starts a hub or creates a workspace. A Hub restart started from the window
  still owns its own reconnection. A new connection (a reconnect or a Hub restart) now gets the
  window's viewport again; before, the window remembered the size it had sent and the new hub
  kept its default size.
- Desktop: minimizing the window no longer resizes every pane to 20×5. The empty client area of a
  minimized window was taken as the new pane area, so every PTY shrank and grew back on restore.
  Windows PowerShell's PSReadLine 2.0 keeps the prompt row it saw before such a resize, so text
  typed afterwards was echoed at a stale row far from the prompt.

## 0.17.0

- Panes: a startup command for a new pane (`split-window`/`new-window` with a command, a
  desktop create with a command) waits up to 5 s for the shell's first output before it is
  typed. ConPTY could drop text typed while cmd.exe or a POSIX shell was still starting, so on
  a slow machine the command was sometimes lost. PowerShell already started its command natively.
- Desktop: holding Up/Down for shell or agent history no longer lags. Pane output used to
  cost one full-screen frame per update: the hub copied every visible pane's scrollback (up to
  10,000 rows) under its state lock, encoded the frame with a loop whose cost grew with the
  square of the row count, and validated and fingerprinted it several more times. Now the hub
  reads only the visible rows in place, the encoder is linear (byte-identical output), each
  frame is validated once, and a desktop that offers the new optional `patch` capability gets
  row diffs against the frame it last acknowledged, so a one-line echo is a few KB. Older
  desktops and older hubs keep receiving full frames; the grid protocol version is unchanged.
- Desktop: panes with a long scrollback no longer drop the desktop connection. The old capture
  preflight counted the whole history against the 32 MiB staging budget, so roughly 4,300
  retained 120-column rows across the visible panes returned `LimitExceeded`, which forced a
  resync and reconnect. The history page export reads in place too.
- Desktop: a terminal key that changes nothing on screen yet (no selection to clear, caret
  already on, view at the live bottom) no longer repaints the window before the echo arrives,
  and text runs are cached per row, so unchanged rows skip glyph classification. A slow
  `prepare_frame` (over 5 ms) is logged when `CREWDESK_LOG` is set.
- CLI: `crewdesk-hub completions <bash|zsh|fish|powershell>` prints a shell completion script.
  `crewdesk-hub schema [NAME] [--list]` prints JSON Schema (draft 2020-12) for the `--json`
  output of `status`, `doctor`, `events` and `version`. `ls --json` / `list-sessions --json`
  give the `session list --json` output, and `help pane list` works like `pane list --help`.
- MCP: bare `mcp` prints help and exits 0; unknown `mcp` subcommands and flags get the
  standard usage line, a did-you-mean and exit 2; `mcp config --json` errors use the standard
  `{"error":{"code","message"}}` shape. The server answers `resources/list`,
  `resources/templates/list` and `prompts/list` with empty lists (clients that probe them no
  longer get -32601), rejects an invalid `tools/list` cursor with -32602, and says batches are
  unsupported. `mcp config --client claude-desktop` prints the Claude Desktop snippet and
  config path. See [docs/mcp.md](docs/mcp.md).
- Doctor: new read-only `mcp_registered` check reports whether Claude Code (`~/.claude.json`)
  or Codex (`~/.codex/config.toml`) has the CrewDesk MCP server for agents started outside
  CrewDesk panes (panes get it automatically). It never writes config, never echoes config
  text on parse errors, and is `skip` rather than `warn` when not registered. Doctor gains a
  `skip` status. NO_COLOR / non-TTY detection is now one shared helper.
- Code: `agent_inject`, `image_preview` and `net::devices` are split into submodules, and the
  inline tests of `desktop_acme::{app,terminal,paint}`, `api::agent` and `plugins::agentcmd`
  moved to their own files, with no behaviour change.

## 0.16.0

- Terminal: box drawing (light, heavy, double, dashed), block elements, shades and braille are
  now drawn procedurally on whole device pixels, so frames and bars join without gaps at 100%,
  125%, 150% and 175% scaling. Arcs, diagonals and Powerline glyphs stay on the font.
- Terminal: glyphs that the atlas dropped when it was full are repainted on the next frame
  instead of staying blank. A page eviction that would leave stale glyph pixels (black blocks)
  now re-uploads the atlas. Hangul, CJK extension B+ and emoji get script-specific fallback
  fonts (Malgun Gothic, MingLiU-ExtB, Segoe UI Emoji); width-2 cells always use a CJK face.
- Terminal: the default font size is now 16 (was 14). Desktop prefs gain a `version`; an
  unversioned prefs file that still holds the old default 14 moves to 16, any other saved size
  is kept.
- Desktop: clipboard reads and writes run on one background worker, so a clipboard held by
  another program (Win+V history, RDP) no longer freezes the window after copy or paste.
  Selection-drag repaints are capped at about 60 Hz, the glyph atlas is reset on focus only
  after the window was away for 2 s, the PowerShell image decoder has a 30 s timeout, and
  operations over 50 ms are logged. Shaped text layouts are shared instead of cloned per run.
- Image float: the floating image card can be dragged by its header, resized from the corner,
  zoomed with the wheel (1x-4x around the cursor), panned while zoomed and reset by
  double-click. The header shows the image title (file name by default). New
  `crewdesk-hub image show PATH [--pane pN] [--title T]` shows a PNG in the current pane;
  previews may now be up to 1600 px on the long edge (the 600 KiB PNG cap is unchanged). See
  [docs/image-preview.md](docs/image-preview.md).
- Subagents: a Codex child with no event for 3 minutes and no stop report is marked stale
  ("No activity for 3 min; assumed finished"), so its float can be dismissed and folds away
  instead of staying "running" forever. Any later event for the child revives it. Claude and
  agy children, which report completion, are unaffected.
- MCP: the server now advertises protocol `2025-11-25` (it still accepts 2024-11-05,
  2025-03-26 and 2025-06-18 and echoes a supported client version). Every tool has a `title`,
  `annotations` (`readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`) and
  an `outputSchema`; results carry `structuredContent` plus a text block. Arguments are
  validated against `inputSchema` (unknown properties, types and ranges); `pane_read` `lines`
  outside 1-500 is now an error instead of being clamped. New tool `crewdesk_image_show`.
  `mcp serve --version` works and help lists tools from the live tool table.
- MCP: `crewdesk-hub mcp config [--client claude|codex|generic|all] [--json]` prints ready-to-
  paste setup for Claude Code (`claude mcp add`), Codex (`~/.codex/config.toml`) and other
  stdio clients. It never writes config. The injected `.mcp.json` now includes
  `"type":"stdio"`. See [docs/mcp.md](docs/mcp.md).
- CLI: `crewdesk-hub doctor` (also `--doctor`) is now a pass/warn/fail check list that works
  when the daemon is down: daemon and version, paths, config, shim, injection bundle, claude /
  codex / agy on PATH, an MCP self-test and environment hazards, each with a fix hint. It
  exits 1 when any check fails; `--json` gives `{"result":{"ok","checks":[...]}}`.
  `help <command>` works, `doctor help` exits 0, and an unknown command suggests the closest
  one ("Did you mean ...?").
- Code: `api/pane/submit.rs` and `desktop_acme/sidebar.rs` are split into modules and the
  geometry tests moved to their own file, with no behaviour change.

## 0.15.0

- Guard: `crewdesk-hub guard hold|release|pause-all|resume-all|status|check`. A held pane, or
  every pane after `pause-all` (Kill Switch), refuses programmatic input with `pane_held` /
  `guard_paused`: `pane send-text|send-keys|run|submit|resume`, `agent send-keys|prompt`, the
  legacy CLI `send-keys`, and automatic Claude compact submits. The check is repeated at every
  write, so a hold that lands between a paste and its Enter stops the Enter and leaves the text
  uncommitted. During pause-all, `--command` on `pane split`, `workspace create`, `tab create`
  and the legacy `split-window`/`new-window` is refused before anything is created. Human input
  (terminal, desktop, the `:` prompt) is never blocked. Release and
  resume-all are refused from inside an agent pane (`forbidden`); this is a responsibility
  check, not authentication. Holds are in memory and drop when the pane closes. `pane_json`
  gains `held`.
- Guard: API shell input is checked against sensitive-command rules (`git-push-force` but not
  `--force-with-lease`, `rm-rf`, `remove-item-recurse-force`, `rd-s`, `git-reset-hard`,
  `git-clean-force`) and refused with `command_blocked`. Rules apply to `pane run`, to
  `--command` on the create commands above, and to `send-text`/`submit` only on panes with no
  reported or detected agent. **Behaviour change:**
  scripts that ran e.g. `pane run pN "rm -rf build"` are now refused; set `guard-commands = off`
  to restore the old behaviour. Events `guard.*` never carry command text.
- Collab: a task that has been offered `MAX_HANDOFFS` (6) times since creation or its last
  human resume is paused and emits `collab.task.guard {reason: "max_handoffs"}`, ending endless
  offer/requeue loops. `task resume` grants a fresh budget. Stores without the new
  `handoff_base` field load unchanged.
- Attention: quiet detected-agent panes without an explicit report whose last visible rows
  show a confirmation prompt (`[y/N]`, `Allow?`, `Do you want to proceed`, `Press Enter to continue`,
  `❯ 1. Yes`) now show as `blocked`, with `attention_hint` in `pane_json` and an
  edge-triggered `pane.attention` event. An explicit report always wins; plain shell panes are
  never affected. Config `attention-heuristic = on|off` (default on) and `attention-quiet-ms`
  (default 3000).
- Panes: OSC 133 shell-integration marks (`A`/`B`/`C`/`D;code`) are parsed into `pane_json`
  `shell {phase, exit_code}` and a `pane.command_finished` event. Delivery depends on the shell
  emitting them and ConPTY passing them through.

## 0.14.0

- CLI: `crewdesk-hub status` shows who needs you: one table, sorted needs-input, done, working,
  idle, with a summary line. `--attention` keeps blocked and done agents, `--state S` filters,
  and `--json` prints `{"result":{"agents":[...],"counts":{...}}}`. It is read-only, never starts
  a daemon, and strips terminal control characters from table output.
- Events: `events list|wait` accept `--kind K` (exact, or a prefix ending in `.`) and `--pane pN`.
  `wait` wakes only on a matching event, so pane output no longer wakes a waiting agent.
  `pane.output` is kept once per pane (newest only), so output floods no longer evict
  `agent.*`, `pane.closed` or `task.*` events. `events_lost` now means an unread event was
  dropped. Replies carry `filter_applied`; the CLI exits 1 with `unsupported_by_daemon` when an
  older hub ignored a filter. At most 32 kinds of at most 64 bytes each.
- CLI: `pane close`, `tab close`, `workspace close`, `worktree remove` and `server stop` accept
  `--dry-run`. It runs the same lookups and checks and reports what would close, including
  `stops_server`, but changes and records nothing. It is a new request variant, so an older hub
  rejects it instead of executing it.
- Desktop: the LAN devices dialog pages five devices at a time, so every paired device can be
  revoked from the GUI.
- CLI: `lan` and `profile` report unknown subcommands and bad arguments (exit 2) before they
  read any configuration.
- Build: fixed the Unix build of the LAN relay and server (`as_fd().as_raw_fd()`).
- Code: `src/desktop_sessions.rs` (3,500 lines) is split into service, parse, native, activity
  and tests modules with no behaviour change.
- Release: a `v*` tag now publishes only after fmt, clippy, the library tests and the CLI
  contract suites pass on Windows. The workflow can also be dispatched by hand to run only
  that gate.

## 0.13.0

- CLI: client-side usage errors exit 2 (bad flags, missing arguments, unknown commands,
  `doctor` with bad arguments, `kill-session` without `-t`, `api serve`/`attach-workspace`
  arity, and argument errors in `plugin`, `lan`, `profile`, `machine`/`federation` and the
  automation commands); runtime and server errors still exit 1. API JSON output is unchanged.
- CLI: `attach`, `new` without `-d` and a bare `crewdesk-hub` refuse to run without an
  interactive terminal and exit 2 with a hint (`new -d -s NAME`, `session list`, `pane list`).
  A piped call no longer spawns a daemon, creates a session, resizes an attached session or
  hangs in raw mode.
- CLI: error lines start with `crewdesk-hub: ` instead of the old `crew: ` prefix; plain-text
  API usage errors add ``Run `crewdesk-hub <group> --help` for usage.`` `version --json` prints
  `{"version":"x.y.z"}`. The help text documents exit codes and non-interactive use (en, zh-TW).
- Docs: `docs/README.md` indexes the documentation into authoritative, reference and
  historical tiers, with the build and test gates. `docs/crewdesk-cli.md` is now the full CLI
  reference: binaries, output contract, exit codes, `error.code` table, command map, idempotency
  and tracing.
- Repo: removed 478 evidence logs, screenshots, diffs and patches (about 13 MB) from
  `docs/team/` and `docs/collab/`. They remain in history under the tag
  `archive/pre-prune-20261120`; see `docs/team/README.md`. `.gitignore` now covers local
  evidence, logs and build output.
- Proto: `crewdesk-proto`'s 2,400-line `desktop_protocol.rs` is split into ten domain modules
  (handshake, grid, frame, action, message, error, codec, transaction, outbox, input). The wire
  format and public paths are unchanged.
- Tests: the collab contract fixture moved to `tests/fixtures/collab/b-v1.fixtures.json`.
- Release: pushing a `v*` tag runs `.github/workflows/release.yml`, which builds the Windows
  portable zip and source archives and publishes a GitHub Release with `SHA256SUMS` and
  generated notes.

### Also included (0.12.0, not released separately)

- Desktop: the sidebar can collapse to a 52 DIP icon rail (agent icons with state dots,
  "+N" overflow chip, Settings). The titlebar button and Ctrl+Shift+B toggle Expanded and
  Rail; a `«` button in the sidebar header collapses it; the `⋯` menu adds Hide / Show
  sidebar. Preferences gain `sidebar_mode` ("expanded" | "rail" | "hidden"); the old
  `sidebar_open` is still written, and `sidebar_open: false` alone loads as Hidden.
- Agents: CrewDesk now injects its own hooks, MCP server (`crewdesk-hub mcp serve`) and
  skill per session into Claude Code, Codex and Antigravity (`agy`) started in a CrewDesk
  pane. A new `crewdesk-shim.exe` sits first on pane PATH as `claude`/`codex`/`agy`, finds
  the real CLI and adds session-only flags: Claude `--plugin-dir`, Codex `-c` overrides with
  session-trusted hooks, agy `--add-dir`. CrewDesk never writes `~/.claude`, `~/.codex`,
  `~/.gemini` or project agent configuration. Set `CREWDESK_NO_INJECT=1` to opt out. See
  `docs/agent-injection.md`.
- Agents: agy subagents (`invoke_subagent`) appear as subagent floats.
- Codex: `scripts/install_codex_subagent_hook.py` is retired and refuses to run. Hooks it
  installed earlier stay inert in CrewDesk panes, so events are not duplicated.
- MCP: answer agy's `server/discover` probe with "method not found", and accept protocol
  `2025-11-25`.
- Desktop: a parent agent's unfinished children stop counting as running when the agent
  is released or its process exits, so the parent no longer stays "Working · N sub". The
  float pill shows the running count whenever a child is running.
- Doctor: `integration doctor` reports the injection status (shim directory, bundle, the
  flags for each agent); `integration inject-prepare` materialises it by hand.
- Desktop: keep terminal subagent floats visible after a stop report until dismissed,
  and show newly running agents on the first page of their pane.

## 0.11.0

- Claude Code: opt in from a specific Windows pane to submit `/compact` once
  per session and five-hour quota window at 95% usage, with Claude HUD output
  and PostCompact evidence.
- Claude Code: auto `/compact` at 95% usage also recognises a Claude prompt that
  separates `❯` from the text with a non-breaking space.
- Desktop: restart the local Hub from the ⋯ menu (**Restart CrewDesk Hub…**) after
  confirmation. The window reconnects to the new Hub, and the status bar reports
  the result.
- Hub: a restart requested from the desktop stops only the Hub that was confirmed,
  and the Hub refuses to stop when it cannot save an enabled layout.
- Terminal: back-tab (`CSI Z`) moves the cursor to the previous tab stop, so the
  AGY composer input stays intact during status repaints.

## 0.10.1

- Desktop: show the installed CrewDesk version in the status bar.
- Desktop: open Codex 0.168.0 sessions from the sidebar in a new pane at the
  session's project directory.
- Desktop: route right-click copy to mouse-aware terminal applications.

## 0.10.0

- Desktop: optional controller with a task composer and agent assignment, plus live
  subagent views. Child agents open as floating cards that can be moved and scrolled,
  and close when their parent confirms completion.
- Desktop: images generated by an agent are previewed in the pane that produced them.
- Desktop: terminal panes have vertical scrollbars.
- Desktop: session list, autofocus and pane controls were reworked.
- Scripts: `scripts/adapters/codex_subagent_bridge.py` and `agy_subagent_bridge.py`
  attach an already running Codex or agy session to a pane and publish its child
  agents without restarting it or changing global hooks.
- Internals: protocol types moved to the `crewdesk-proto` crate; server, hub grid and
  GUI backend split by domain; state files get a migration chain and the logger
  rotates; hub lock holds around replies, config reload and autosave are shorter.

## 0.9.0

- Desktop: resize panes. Drag the boundary between two panes to change their width or
  height, in normal and snap layouts. Double-click a boundary to reset it to 50/50.
  Ctrl+Alt+Shift+Arrow resizes the focused pane. Sizes are kept by the daemon and
  survive a restart. Older hubs without this capability simply do not offer it.
- Windows release builds link the C runtime statically, so `crewdesk.exe` starts on
  a computer without the Visual C++ runtime.

## 0.8.0

- Desktop: set up LAN access without the command line. Settings → LAN access turns it
  on with one click (the private IPv4 address, port 7420 and its /24 are detected),
  creates a one-string connection code, lists paired devices with Revoke, and on
  Windows can open the firewall through the normal UAC prompt. On the other computer,
  paste the code into Add machine and press Connect. The code carries the full
  certificate fingerprint, so pinning needs no manual comparison.
- Connecting to a hub whose certificate changed is refused until the machine is
  removed, in both the desktop and `machine add lan://`.

## 0.7.0

- Desktop (Windows): Windows Terminal style title bar. The native caption is gone;
  tabs sit in the top bar with a close button, `+` and a `▾` new-tab menu listing
  "machine › profile" rows, a `⋯` menu holds the secondary actions, and CrewDesk
  draws minimize, maximize and close. Drag, double click, edge resize and the
  system menu are handled by the app. Other platforms keep the native caption.
- Desktop: close a tab from the tab `×` or a middle click, after a confirmation.
  Closing the last tab warns that the background service stops and saved sessions
  are cleared. New shortcut Ctrl+Shift+Space opens the new-tab menu.
- The main binary is now `crewdesk-hub`. `crewdesk-cli` still works as an alias for
  this release and will be removed later. The SSH machine default stays
  `crewdesk-cli` so older remote hosts keep working.
- LAN hubs (off by default). `crewdesk-hub lan enable --listen ADDR` serves this
  machine over TLS with a pinned self-signed certificate. Devices pair with a
  one-time 6-digit code and receive a token the hub stores only as a hash; `lan
  devices` lists them and `lan revoke` disconnects one. A paired device has the
  same power as the local user, including running commands.
- `crewdesk-hub machine add lan://HOST:PORT` adds a LAN hub, and the desktop can
  hold several hubs in one window with one active at a time.
- Agent profiles: named command, arguments, environment and working directory
  (`crewdesk-hub profile add|list|remove`, or `[[profiles]]` in `config.toml`),
  selected with `--profile` or from the new-tab menu, so one machine can run the
  same CLI under different accounts. Environment values stay on the hub machine and
  are not written to session snapshots.
- Known limits: agy multi-account isolation is unverified. LAN catalogs are not
  readable by older versions once a LAN machine is added.

- Desktop: copy, paste and mouse selection in terminal panes. Drag selects text
  (double click a word, triple click a line; soft-wrapped URLs stay whole), Shift
  forces selection inside mouse-aware TUIs, Ctrl+C copies when text is selected and
  otherwise stays the interrupt, Ctrl+Shift+C always copies, Ctrl+V / Ctrl+Shift+V /
  Shift+Insert paste, right click copies the selection or pastes. Multi-line text is
  sent as one bracketed paste with its line breaks; a clipboard image (e.g. a
  screenshot) is saved as PNG off the UI thread and pasted as its quoted path, like
  the terminal client.

- Crew CAR P0-P2 (docs/design/crew-car.md): the daemon now hosts an agent
  registry with heartbeats, a durable task store with exclusive leases, claim /
  accept / progress / complete / fail, independent review, human pause / take
  over / reassign / cancel, restart recovery (`recovery_required`), key-based
  dedup and a local-rule scheduler that offers work through the Inbox (sender
  `crewdesk`) via Codex / Claude / Generic adapters. New `crewdesk-cli collab ...`
  and `task ...` commands and JSON-lines methods. No key injection; Luna stays out
  of the daemon.

- Desktop: replace eframe/egui/wgpu with a modular Slint 1.18.1 shell (ui/*.slint,
  src/desktop_slint/) using rounded glass panels and brushed-metal chrome over the
  unchanged crewdesk-grid backend. Palette, prefix bindings, toolbar controls and
  local copy mode are not ported yet (see docs/design/slint-shell.md).

- CrewDesk UX: bound recent-conversation rows with privacy-aware full-text hover,
  clean agent harness titles, localize generic titles, show relative activity and
  local timestamps, and replace source-health banners with a compact badge.
  Split toolbar icons have distinct shapes and accessible names. Native pane
  headers expose agent/state/pane IDs and clipboard handoff commands; blocked
  notices navigate to the pane without sending an approval or command. The bottom
  bar shows connection, workspace and explicitly in-view pane/attention counts.
  Tab state summaries include inactive and zoom-hidden agents; attention badges
  invoke the configured native NextAttention control. No CPU estimate is displayed.
  Native visual acceptance and final guarded gates remain pending.

- CrewDesk: serve the remaining default prefix bindings natively. `,`/`$` open a
  GUI rename prompt for the tab/workspace (display names only, at most 64 UTF-8
  bytes; ID-shaped names such as `t1`/`w1` and the `name:` prefix are reserved),
  `?` lists the prefix and effective bindings, `&` kills the tab after
  confirmation, `Tab`/`a`/`BTab` jump to the next/previous pane needing
  attention, `(`/`)` switch only the invoking viewer's workspace, and `r`
  reloads the private daemon config and republishes the controls. `:`, `R` and
  `kill-window -t TARGET` remain Unavailable with a stated reason.

- Add opt-in edge-triggered auto-focus with off/blocked/on modes, configurable
  idle/dwell/scope guards, per-pane opt-out and stale occupant/generation checks.
  Shared-session focus changes also guard every other client whose view changes.
  Add localized indicators, queued notices, prefix F/a/; navigation and persistent
  `pane auto-focus ID on|off`. Done jumps require a reported or detected agent;
  ordinary shell/build output does not steal focus. Keep recent messages until
  their normal timeout, and let prefix a select the queued target first.
  Prefix a replaces the former sidebar shortcut; studio keeps prefix b for the
  sidebar. Aurora restores prefix b for the workspace tree and uses prefix B
  for the sidebar; custom bindings still win. Auto jumps unzoom
  the target and never send keys or text.

- Add five tmux layout presets, `select-layout`, `next-layout`, prefix Space and
  M-1..M-5, plus JSON `pane layout NAME [--window N] [--session NAME]` and
  `pane.layout` bridge requests. Preserve pane IDs, processes, focus and history;
  multi-pane layout selection unzooms the window. Persist the selected tree and
  cycle position in backward-compatible version-1 snapshots.
- Clear the saved layout cycle position after a manual split, pane close or
  swap, so next-layout starts again at even-horizontal.
- Keep pane bodies nonzero at constrained sizes by omitting only necessary split
  separators. A single-pane layout request is a complete no-op.
- JSON change: pane `cwd` now omits Windows verbatim drive/UNC prefixes
  (`\\?\D:\...` becomes `D:\...`, `\\?\UNC\...` becomes `\\...`).
  Display uses the same form; native paths for process/file I/O are retained.

## 0.6.0 — Agent recovery and terminal UX (2026-11-02)

- Add the studio theme, native Windows clipboard image paste, UTF-8 pane console
  setup and working Ctrl-C delivery to native child programs.
- Reject missing Windows pane shells before starting the UTF-8 helper so worktree
  creation reports the open failure and preserves the completed checkout.
- Add per-command agentcmd PATH plugins, terminal-title and Codex progress display,
  a durable peer/message inbox and bounded worker/receiver integration helpers.
- Avoid stale nesting markers after a daemon restart, preserve wide terminal cells,
  and add Shift-key scrollback navigation and window MRU switching.
- Publish native Windows assets from a local clean build. Hosted CI is NOT_RUN;
  CI/Release workflows stay disabled. U4 submit and U5 lifecycle vocabulary remain
  deferred. Installer compilation does not certify its blocked full lifecycle.

- Keep restored agent panes visibly pending with their saved argv. Resume explicitly
  with `crew pane resume pN` or `prefix R`; repeated requests do not send the command
  again. Duplicate session names include an attach hint.
- Add read-only `crew doctor [--json]` diagnostics for the connected daemon's version,
  executable, PID, start time and color-related environment hazards. Pane environment
  isolation and per-client color behavior retain explicit user overrides.
- Show titles for all panes by default, including single and zoomed panes. Strengthen
  focused borders, show agent names in automatic window labels, and spell out status
  counts. Keep emoji ZWJ sequences together in chrome and exclude terminal controls.
- The reported Claude Code input-only CJK missing/overlapping-text issue remains
  unreproduced. Programmatic split-pane wrap/edit and ANSI replay checks pass;
  Windows IME preedit and native visual acceptance remain unverified.

- Drop the legacy `tmuxlike` name. The `tmuxlike` executable is removed, and
  `TMUXLIKE*` environment variables are no longer read or set for panes. Workspace
  `--env` rejects `TMUXLIKE` keys. The default socket is now `crew-<user>.sock`.
  On its first start, a new server adopts the state file of the old
  `tmuxlike-<user>.sock` socket, once. While an old server still listens on that
  socket, the new server neither adopts nor saves state, and the client warns once.
  Stop the old server with `crew server stop` from that version first. Do not use
  `kill-server`, which deletes the state file being migrated. Then restart Crew.
- Keep a pane whose console host died while programs in it still run. The pane
  shows what survives until you close it. If only the root process exits, the
  pane stays live. Known limit: when the host and the shell die together before
  the server has scanned the process tree once, a running child can be orphaned.
  An ignored test in `tests/pane_host_lost.rs` records this.

- Add a function-key toolbar on the top row over the pane columns: twelve localized
  default buttons (hide, new, split, zoom, next, copy, paste, tree, close, sidebar,
  detach) that run on click or `prefix` then `F1`..`F12`; plain F1 always toggles
  visibility, while `toolbar_fkeys` enables plain F2..F12. Help remains `prefix ?`.
  Kill commands ask through `confirm-before`; clicks are ignored
  while a prompt is open. `toolbar` (default on) and `toolbar-fkeys` can be set at
  runtime; a thin divider is drawn directly below the toolbar, and panes move down
  two rows while both are shown (sessions of 5+ rows). Narrow toolbars show at most
  six buttons.
- Allow up to 12 custom `[[toolbar_buttons]]` with validated labels (1-24 columns,
  no control, bidi or invisible separator characters) and parsed commands.
- Add `scripts/toolbar_smoke.py`, which drives the toolbar through a real attached
  client (clicks, F-keys, y/n confirmation) and checks geometry and config errors.

## 0.5.1 — Windows preview (2026-10-21)

- Run PowerShell/pwsh workspace and tab startup commands through one-time native
  shell arguments, avoiding the ConPTY initialization/input race. Keep the shell
  interactive and preserve cwd/env; split and cold restore do not replay commands.
- Load signature verification from Windows PowerShell's own security module so
  an inherited PowerShell 7 module path cannot break pinned Inno preparation.
- Add optional single-line sidebar pane segments with literal metadata expansion,
  strict RGB foregrounds and per-segment bold/dim overrides. Share plain text and
  spans with the API; preserve semantic status, layout and monochrome clients.
- Require complete nonce-framed PID, marker and environment fields in the live
  tab-transfer smoke, so partial PTY reads or line wrapping cannot satisfy a probe.

This is a Windows preview with native runtime tests and an Inno-built installer.
Full installer lifecycle acceptance remains blocked by Windows App Control on
the pinned 0.3.0 compatibility fixture. It is not certified as a fully validated
installer release; the 0.4.0 stable release and prior assets remain available.

## 0.5.0 — Presentation, federation and local validation

- Add source-scoped pane/workspace presentation, literal token templates, guards,
  field clearing, TTL and sequence protection. Share computed display with the
  TUI and API without changing agent lifecycle or resource identities.
- Transfer a complete live tab to another workspace while preserving PTYs,
  pane/tab IDs, agent instances, metadata, focus and persistent layout order.
- Save SSH machines, route API requests over native OpenSSH and combine scoped
  workspace/agent views. Add an interactive federation selector with real remote
  attach/detach, bounded probes, partial failures and explicit reconnection.
- Add a bundled plugin marketplace, optional public GitHub discovery, manifest
  inspection, install/link/update, enable/disable, bounded argv actions and logs.
  Require installation trust and keep config/state and previous installations.
- Detect agent kinds from live process evidence with platform-specific native
  backends. Explicit reports remain authoritative; hints do not complete waits.
- Replace automatic hosted push/PR/tag runs with an opt-in manual workflow.
  Add local validation and native packaging with source, command, log and binary
  hashes. Native Windows local runs retain the full Inno installer lifecycle.

This release implements bounded behavior subsets. It does not add Herdr's full
styled row/grid templates, plugin pane/event engine, screen-state detection,
remote pane embedding or cross-host PTY transfer. See `docs/herdr-parity.md`.
Local evidence covers its named native platform only. Windows/macOS and installer
execution must be reported from actual native runs; no CI run ID is synthesized.

## 0.4.0 — Ordering, metadata and Windows setup

- Add workspace/tab ordering with zero-based insertion slots. Preserve stable IDs,
  running PTYs, agent instances, active resources and pending UI selections.
- Add bounded pane/workspace token patches, per-key TTL and per-source sequence
  protection. Expose metadata in resource snapshots and update/expiry events;
  keep it independent from agent lifecycle and clear it on cold restart.
- Add a per-user Windows x64 Inno Setup installer with a stable upgrade identity,
  Start Menu entry and uninstall support. Preserve configuration/state, unrelated
  files and PATH, and refuse replacement while installed executables are in use.
- Build Windows release executables with a static CRT and verify their PE imports.
  Keep the portable ZIP alongside the installer and three Unix archives.
- Gate releases on native ordering/metadata smokes and Windows installer build,
  installation, version replacement, busy-binary refusal and uninstall checks.
  Include the setup executable in source/CI provenance and release digest checks.

This is an additional Herdr behavior subset: cross-workspace tab/pane moves,
metadata presentation overrides/templates and the other gaps in
`docs/herdr-parity.md` remain separate work. Setup executables are unsigned.
An upgrade test fixture wraps released 0.3.0 binaries; no 0.3.0 installer was
previously published. Actual native validation is recorded by the release's CI.

## 0.3.0 — Crew

- Rename the product to Crew and move PR/CI/releases to urtiger101-tw/Crew.
  Preserve `tmuxlike` executable and environment compatibility.
- Add workspace/tab CRUD with stable IDs, focus control, cwd/env and startup commands.
- Add real Git worktree list/create/open/remove and guarded removal.
- Bind agent wait/prompt to an occupant instance; provide generic hooks and diagnostics.
- Add bounded events and a concurrent, request-correlated JSON-lines bridge.
- Preserve workspace/tab IDs and environment overrides across layout restore; prevent
  stale legacy state from returning after the new state is cleared or quarantined.
- Isolate all smoke tests from the caller's Crew server. Fix active tab indexing after
  deleting a preceding tab and current-tab lookup from background panes.
- Package Crew and its legacy executable together with checksums and source provenance.

See `docs/herdr-parity.md` for the implemented subset and remaining Herdr differences.
Processes do not survive server restart. Upgrade by saving work and stopping the old server
before using the new API. Windows/macOS are verified by the release's actual CI run.

Earlier tmuxlike history is preserved in Git.
