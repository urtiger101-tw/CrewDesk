#!/usr/bin/env python3
"""Retired: CrewDesk no longer writes Codex configuration.

CrewDesk now injects its own hooks, MCP server and skill pointer per session, only for
agents started inside CrewDesk panes (see docs/agent-injection.md). This script used to add
entries to ~/.codex/hooks.json; it now refuses and changes nothing.
"""
import sys

MESSAGE = """install_codex_subagent_hook.py is retired and changed nothing.

CrewDesk no longer writes ~/.codex (hooks.json, config.toml or skills). Codex sessions
started inside a CrewDesk pane receive CrewDesk's own hooks and MCP server per session
through the pane PATH shim; see docs/agent-injection.md.

Entries installed by older builds are harmless: scripts/adapters/codex_hook.cmd exits
without publishing when the per-session hooks are active. To remove them anyway, edit
~/.codex/hooks.json yourself and delete the SubagentStart, SubagentStop and PreToolUse
groups whose command ends in codex_hook.cmd, and optionally the matching
[hooks.state.'...hooks.json:<event>:N:0'] trust entries in ~/.codex/config.toml.
"""


def main() -> int:
    sys.stderr.write(MESSAGE)
    return 2


if __name__ == "__main__":
    sys.exit(main())
