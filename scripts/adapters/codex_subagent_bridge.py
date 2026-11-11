#!/usr/bin/env python3
"""Display children of one explicitly selected Codex rollout in one CrewDesk pane.

Read-only toward Codex: no hooks, prompts, process restarts, or terminal input.
Only public assistant commentary, tool names/descriptions and lifecycle markers
are forwarded. A finished turn hides the card without tombstoning a reusable child.
This is a local rollout-format adapter, not a claim of an official hook contract.
"""
from __future__ import annotations

import argparse
from collections import deque
from dataclasses import dataclass, field
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import time
from uuid import UUID


MAX_RECORD = 2 * 1024 * 1024


@dataclass(frozen=True)
class Metadata:
    thread: str
    parent: str | None
    label: str


def metadata(path: Path) -> Metadata | None:
    with path.open("rb") as stream:
        raw = stream.readline(MAX_RECORD + 1)
    if not raw.endswith(b"\n") or len(raw) > MAX_RECORD:
        return None  # A newly created rollout may not have a complete first record yet.
    item = json.loads(raw)
    match item:
        case {"type": "session_meta", "payload": {"id": str(thread), "source": source}}:
            UUID(thread)
        case _:
            return None
    match source:
        case {"subagent": {"thread_spawn": {"parent_thread_id": str(parent), **spawn}}}:
            UUID(parent)
            names = [spawn.get("agent_path", ""), spawn.get("agent_nickname", ""), spawn.get("agent_role", "")]
            label = " · ".join(name for name in names if isinstance(name, str) and name)[:80]
            return Metadata(thread, parent, label or "Codex subagent")
        case _:
            return Metadata(thread, None, "Codex")


@dataclass
class Child:
    path: Path
    meta: Metadata
    offset: int = 0
    active: bool = False
    discarding: bool = False
    lines: deque[str] = field(default_factory=lambda: deque(maxlen=12))
    published: tuple[bool, int] | None = None
    revision: int = 0

    def poll(self) -> None:
        if self.path.stat().st_size < self.offset:
            raise RuntimeError(f"Selected child rollout was truncated: {self.meta.thread}")
        with self.path.open("rb") as stream:
            stream.seek(self.offset)
            while raw := stream.readline(MAX_RECORD + 1):
                if self.discarding or len(raw) > MAX_RECORD:
                    self.discarding = not raw.endswith(b"\n")
                    self.offset = stream.tell()
                    continue
                if not raw.endswith(b"\n"):
                    break  # Leave the cursor before an incomplete JSON record.
                self.offset = stream.tell()
                try:
                    item = json.loads(raw)
                except (json.JSONDecodeError, UnicodeDecodeError):
                    print(f"Skipping malformed record in {self.meta.thread} at {self.offset}", file=sys.stderr)
                    continue
                text = None
                match item:
                    case {"type": "event_msg", "payload": {"type": "task_started"}}:
                        self.active = True
                        text = f"{self.meta.label}: working"
                    case {"type": "event_msg", "payload": {"type": "task_complete" | "turn_aborted"}}:
                        self.active = False
                        self.revision = self.offset
                    case {"type": "response_item", "payload": {"type": "message", "role": "assistant", **message}}:
                        phase = message.get("phase") or message.get("channel")
                        if phase in ("final", "final_answer"):
                            self.active = False
                            self.revision = self.offset
                        elif phase == "commentary":
                            parts = message.get("content", [])
                            if isinstance(parts, list):
                                texts = []
                                for part in parts:
                                    match part:
                                        case {"type": "output_text" | "text", "text": str(value)}:
                                            texts.append(value)
                                text = " ".join(texts)
                    case {"type": "response_item", "payload": {"type": "function_call" | "custom_tool_call", "name": str(name), **call}}:
                        text = name
                        if name == "exec" and isinstance(call.get("input"), str):
                            # Show nested tool identifiers, never their executable input.
                            nested = list(dict.fromkeys(re.findall(r"tools\.([A-Za-z_]\w*)\s*\(", call["input"])))
                            if nested:
                                text = "exec: " + ", ".join(nested[:3])
                        arguments = call.get("arguments")
                        if isinstance(arguments, str):
                            try:
                                arguments = json.loads(arguments)
                            except json.JSONDecodeError:
                                arguments = None
                            if isinstance(arguments, dict):
                                for key in ("description", "title", "file_path", "path"):
                                    summary = arguments.get(key)
                                    if isinstance(summary, str) and summary.strip():
                                        text = f"{name}: {summary}"
                                        break
                        # Custom tool input may be executable code: never forward it.
                    case _:
                        pass
                if text:
                    self.lines.append(" ".join(text.split())[:240])
                    self.active = True
                    self.revision = self.offset


class Bridge:
    provider = "codex"

    def __init__(self, crew: Path, parent_session: Path, pane: str, pid: int):
        self.crew = crew
        self.parent_session = parent_session
        parent = metadata(parent_session)
        if parent is None or parent.parent is not None:
            raise ValueError("--parent-session must be a complete root Codex rollout")
        self.parent = parent.thread
        self.source = f"codex-rollout:{self.parent}"
        self.pane = pane
        self.pid = pid
        self.epoch: str | None = None
        self.files: dict[Path, Metadata] = {}
        self.children: dict[str, Child] = {}

    def query(self, args: list[str]) -> dict:
        result = subprocess.run([str(self.crew), *args], capture_output=True,
                                text=True, encoding="utf-8", timeout=10,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        if result.returncode:
            raise RuntimeError(f"CrewDesk {args[:3]} failed: {result.stderr.strip()[:400]}")
        reply = json.loads(result.stdout)
        if not isinstance(reply, dict) or not isinstance(reply.get("result"), dict):
            raise RuntimeError("CrewDesk returned no result object")
        return reply["result"]

    def bound(self) -> bool:
        snapshot = self.query(["pane", "list"])
        for pane in snapshot.get("panes", []):
            match pane:
                case {"pane_id": str(pane_id), "detected_agent": {"agent": str(agent), "process_id": int(pid)}}:
                    if pane_id == self.pane and pid == self.pid and agent == self.provider:
                        return True
        return False

    def discover(self) -> None:
        # Scope discovery to the selected rollout directory, never unrelated profiles.
        for path in sorted(self.parent_session.parent.glob("rollout-*.jsonl")):
            if path not in self.files:
                found = metadata(path)
                if found is not None:
                    self.files[path] = found
        known = {self.parent, *self.children}
        while True:
            added = False
            for path, meta in self.files.items():
                if meta.parent in known and meta.thread not in known:
                    if len(self.children) >= 64:
                        raise RuntimeError("Selected Codex tree exceeds 64 children")
                    self.children[meta.thread] = Child(path, meta)
                    known.add(meta.thread)
                    added = True
            if not added:
                return

    def publish(self) -> None:
        for child in self.children.values():
            child.poll()
            current = (child.active, child.revision)
            if current == child.published:
                continue
            key = ["--pane", self.pane, "--source", self.source, "--child", child.meta.thread]
            if child.active:
                if child.published is None:
                    self.query(["integration", "subagent", "start", *key, "--agent", self.provider, "--label", child.meta.label])
                digest = hashlib.sha256(f"{child.meta.thread}:{child.revision}".encode()).hexdigest()
                text = "\n".join(child.lines)[-2000:] or child.meta.label
                self.query(["integration", "subagent", "output", *key, "--event-id", digest, "--text", text])
                child.lines.clear()
            elif child.published is not None and child.published[0]:
                self.query(["integration", "subagent", "stop-reported", *key])
            if child.active or child.published is not None:
                child.published = current

    def run(self, once: bool) -> None:
        if not self.bound():
            raise RuntimeError(f"Selected {self.provider} process does not own the requested pane")
        initial = self.query(["integration", "subagent", "list", "--pane", self.pane])
        self.epoch = initial["daemon_epoch"]
        existing = {c["child"]: not c["stop_reported"] for c in initial["children"] if c["source"] == self.source}
        while True:
            snapshot = self.query(["integration", "subagent", "list", "--pane", self.pane])
            if snapshot["daemon_epoch"] != self.epoch:
                raise RuntimeError("CrewDesk hub changed; refusing to publish into a new binding")
            if not self.bound():
                # A different producer now owns the pane. Fold only this bridge's cards.
                for child in self.children.values():
                    if child.published is not None and child.published[0]:
                        self.query(["integration", "subagent", "stop-reported", "--pane", self.pane,
                                    "--source", self.source, "--child", child.meta.thread])
                print(f"Stopped: selected {self.provider} process no longer owns the pane", flush=True)
                return
            self.discover()
            for thread, active in existing.items():
                if thread in self.children:
                    self.children[thread].published = (active, -1)
            existing.clear()
            self.publish()
            if once:
                return
            time.sleep(1)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--crew", type=Path, required=True, help="Absolute path to crewdesk-hub.exe")
    parser.add_argument("--parent-session", type=Path, required=True, help="Explicit root rollout JSONL")
    parser.add_argument("--pane", required=True, help="Explicit CrewDesk pane, e.g. p1")
    parser.add_argument("--pid", type=int, required=True, help="Verified Codex process in that pane")
    parser.add_argument("--once", action="store_true")
    args = parser.parse_args()
    if not args.crew.is_absolute() or not args.crew.is_file():
        parser.error("--crew must be an existing absolute executable path")
    if not re.fullmatch(r"p[1-9][0-9]*", args.pane) or args.pid <= 0:
        parser.error("--pane and --pid must identify an existing pane and process")
    try:
        Bridge(args.crew, args.parent_session.resolve(strict=True), args.pane, args.pid).run(args.once)
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as error:
        print(f"codex-subagent-bridge: {error}", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
