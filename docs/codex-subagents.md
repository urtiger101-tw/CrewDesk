# Codex subagent floats

You do not need to install anything. When you start Codex inside a CrewDesk pane (`codex`,
`codex exec`, `codex resume`, `codex fork` or `codex review`), CrewDesk's pane shim adds
CrewDesk's own SubagentStart, SubagentStop and PreToolUse hooks and the `crewdesk` MCP
server to that session only, using `-c` session flags. CrewDesk does not write
`~/.codex/hooks.json`, `~/.codex/config.toml` or any other Codex configuration. The hooks
are trusted for that session only: CrewDesk passes their trust hashes in the same session
flags, and Codex saves nothing. See [agent-injection.md](agent-injection.md).

Codex sessions started outside CrewDesk, or with `CREWDESK_NO_INJECT=1`, get nothing.
Sessions that were already running before CrewDesk 0.12.0 must be restarted to pick up the
hooks.

When a child stops, its float stays visible with an unconfirmed status so you can review its
last activity. Close the card with ×; later activity from that child shows it again.

Codex has no hook that confirms a child finished: SubagentStop only reports a stop attempt,
and a missed or untrusted hook would leave the card on "running" forever. So the daemon
applies an idle rule to Codex children only (Claude and agy report real completions and are
never expired by silence). A Codex child with no stop reported and no event for 3 minutes
is marked stale: the card shows "stale" with the message "No activity for 3 min; assumed
finished", can be closed with ×, and folds away after a few seconds like an unconfirmed
stop. Nothing is deleted: any later event from that child (output, state or start) shows it
as running again. Very long single steps with no tool calls for over 3 minutes can therefore
briefly show as stale until the child's next event.

If no float appears, run `crewdesk-hub integration doctor codex --json` inside the pane and
check `crewdesk_injection.status`: `enabled` should be true, the pane should report the shim
directory on PATH, and the codex entry should list the `-c hooks.*` arguments.
`CREWDESK_SHIM_DRY_RUN=1 codex` prints the exact command the shim would run.

## Upgrading from the installed hooks

Earlier builds asked you to run `scripts/install_codex_subagent_hook.py`, which added entries
to `~/.codex/hooks.json`. That script is retired and refuses to run. Entries left from it do
no harm: inside CrewDesk the old adapter exits as soon as the per-session hooks are active.
If you want to remove them, edit `~/.codex/hooks.json` yourself and delete the groups whose
command ends in `codex_hook.cmd`.
