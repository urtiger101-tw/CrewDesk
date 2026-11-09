#!/usr/bin/env python3
"""Run the native spec 6.2 acceptance suite; Python is not needed by cargo test."""

import os
from pathlib import Path
import subprocess


def main() -> int:
    project = Path(__file__).resolve().parent.parent
    environment = {
        key: value
        for key, value in os.environ.items()
        if not key.upper().startswith(("CREW", "TMUXLIKE"))
    }
    environment["CARGO_TARGET_DIR"] = "D:/CrewDesk/target/r11-codex"
    command = [
        "cargo", "+1.96.1", "test", "--locked", "--no-default-features",
        "--test", "lan_loopback", "--", "--nocapture", "--test-threads=1",
    ]
    print("Running native isolated loopback acceptance: " + " ".join(command), flush=True)
    return subprocess.run(command, cwd=project, env=environment, check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
