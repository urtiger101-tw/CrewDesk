#!/usr/bin/env python3
"""Install CrewDesk's Codex child hooks without replacing other Codex hooks."""
import argparse
import json
import os
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--codex-home", type=Path, default=Path(os.environ.get("CODEX_HOME", Path.home() / ".codex")))
    args = parser.parse_args()
    path = args.codex_home / "hooks.json"
    config = json.loads(path.read_text(encoding="utf-8-sig")) if path.exists() else {}
    if not isinstance(config, dict) or not isinstance(config.get("hooks", {}), dict):
        parser.error("hooks.json must contain a hooks object")
    command = f'cmd /d /c "{Path(__file__).resolve().parent / "adapters" / "codex_hook.cmd"}"'
    hooks = config.setdefault("hooks", {})
    for event in ("SubagentStart", "SubagentStop", "PreToolUse"):
        groups = hooks.setdefault(event, [])
        if not isinstance(groups, list):
            parser.error(f"hooks.{event} must be a list")
        if not any(command == hook.get("command") for group in groups if isinstance(group, dict)
                   for hook in group.get("hooks", []) if isinstance(hook, dict)):
            groups.append({"hooks": [{"type": "command", "command": command, "timeout": 5}]})
    args.codex_home.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(config, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(path)


if __name__ == "__main__":
    main()
