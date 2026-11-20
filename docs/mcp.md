# CrewDesk MCP server

`crewdesk-hub mcp serve` is CrewDesk's own MCP server. It speaks newline-delimited JSON-RPC 2.0 over
stdio (stdout carries protocol messages only; diagnostics go to stderr). Its tools never send input
or keys to a pane.

## Protocol

- Supported versions: `2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25` (latest).
- `initialize` echoes the client's `protocolVersion` when supported, otherwise answers with the
  latest. `serverInfo` is `{"name": "crewdesk", "title": "CrewDesk", "version": ...}`.
- Notifications (messages without an `id`) never get a reply.
- `tools/list` gives every tool a `title`, `annotations` and an `outputSchema`.
- `tools/call` validates `arguments` against the tool's `inputSchema` (required fields, types, enums,
  numeric ranges, no unknown fields). A successful call returns `structuredContent` (an object that
  matches `outputSchema`) plus a text block holding the same JSON. Execution failures, including bad
  arguments, return `isError: true` with a message. An unknown tool name is JSON-RPC error `-32602`.
- `crewdesk-hub mcp serve --version` prints the version; `--help` lists the tools.

## Tools

Every tool has `destructiveHint: false` and `openWorldHint: false`.

| Tool | Title | readOnlyHint | idempotentHint | Purpose |
|---|---|---|---|---|
| `crewdesk_pane_list` | List CrewDesk panes | true | true | Panes in the caller's workspace: `{workspace_id, panes: [...]}` |
| `crewdesk_pane_read` | Read pane terminal text | true | true | Terminal text (16 KiB cap): `{notice, pane, source, truncated, text}` |
| `crewdesk_subagent_list` | List subagent views | true | true | Subagent views of a pane: `{notice, pane, views}` |
| `crewdesk_report_status` | Report agent status | false | true | Report working, idle or done: `{pane, state, reported}` |
| `crewdesk_image_show` | Show an image in the pane | false | true | Show an absolute-path PNG in the pane's floating image card: `{pane, path, title, width, height, bytes}` |

Terminal and child text is untrusted data; every such result carries a `notice` saying so.
The tools work for the pane named by `CREWDESK_PANE_ID`, so start the agent inside a CrewDesk pane.

## Setup

`crewdesk-hub mcp config [--client claude|codex|generic|all] [--json]` prints ready-to-use setup with
the absolute path of this `crewdesk-hub.exe`. It only prints; it never writes a configuration file.

### Claude Code

```
claude mcp add crewdesk -- "C:/path/to/crewdesk-hub.exe" mcp serve
```

### Codex

Append to `~/.codex/config.toml` (Windows paths are TOML literal strings, so backslashes stay as is):

```toml
[mcp_servers.crewdesk]
command = 'C:\path\to\crewdesk-hub.exe'
args = ["mcp", "serve"]
env_vars = ["CREWDESK_PANE_ID", "CREWDESK_SOCKET", "CREWDESK_HOME"]
```

### Other stdio clients

```json
{"mcpServers": {"crewdesk": {"type": "stdio", "command": "C:\\path\\to\\crewdesk-hub.exe", "args": ["mcp", "serve"]}}}
```

Agents started in a CrewDesk pane already get this server injected per session; the steps above are
for using it outside that path.

## Troubleshooting

- Every tool says `CREWDESK_PANE_ID is not set`: the client was started outside a CrewDesk pane, or
  its launcher strips the environment (Codex needs the `env_vars` line above).
- `CrewDesk hub error (...)` or a timeout after 10 seconds: the CrewDesk hub is not running or does not
  answer. Start the desktop app, then run `crewdesk-hub doctor`.
- `Invalid arguments for ...`: the call broke the tool's input schema; read the message for the field.
- A client rejects the server at startup: run `crewdesk-hub mcp serve --version` to confirm the binary
  path, and make sure nothing else prints to stdout in the launch command (use the binary directly, not
  a wrapper script that echoes).
- `crewdesk_image_show` fails with `cannot prepare image`: only PNG files up to 32 MiB are accepted,
  and the path must be absolute.
