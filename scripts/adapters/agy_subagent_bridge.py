#!/usr/bin/env python3
"""Attach agy's native SQLite child conversations to an explicit CrewDesk pane.

Requires the installed Python protobuf package. All conversation connections use
mode=ro; no agy settings, requests, prompts or terminal input are changed. The
small protobuf field projection below was checked against agy's shipped descriptors
and a real native child conversation. Unknown/private fields are not displayed.
"""
from __future__ import annotations

import argparse
from collections import deque
from contextlib import closing
from dataclasses import dataclass, field
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
from uuid import UUID

from google.protobuf import descriptor_pb2, descriptor_pool, message_factory
from google.protobuf.message import DecodeError

if __package__:
    from .codex_subagent_bridge import Bridge, Metadata
else:
    from codex_subagent_bridge import Bridge, Metadata


MAX_BLOB = 2 * 1024 * 1024


def _messages() -> dict:
    """Whitelist projection of agy's local protobuf schema, not a wire decoder."""
    descriptor = descriptor_pb2.FileDescriptorProto(name="crew_agy_view.proto", package="crew_agy", syntax="proto3")
    specs = {
        "SubagentSpec": [("type_name", 1, 9, ""), ("role", 2, 9, "")],
        "TrajectoryMetadata": [("parent", 5, 9, ""), ("root", 6, 9, ""), ("spec", 8, 11, "SubagentSpec")],
        "ToolCall": [("name", 2, 9, ""), ("arguments", 3, 9, "")],
        "Planner": [("response", 1, 9, ""), ("modified", 8, 9, ""), ("tools", 7, 11, "ToolCall")],
        "Step": [("planner", 20, 11, "Planner")],
        "StepMetadata": [("tool", 4, 11, "ToolCall"), ("summary", 30, 9, ""), ("action", 31, 9, "")],
    }
    for name, fields in specs.items():
        message = descriptor.message_type.add(name=name)
        for name, number, kind, reference in fields:
            item = message.field.add(name=name, number=number, type=kind, label=3 if name == "tools" else 1)
            if reference:
                item.type_name = ".crew_agy." + reference
    pool = descriptor_pool.DescriptorPool()
    pool.Add(descriptor)
    return {name: message_factory.GetMessageClass(pool.FindMessageTypeByName("crew_agy." + name)) for name in specs}


MESSAGES = _messages()


def read_metadata(path: Path, root_filter: str | None = None) -> Metadata | None:
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
        if root_filter is not None:
            match = db.execute("SELECT instr(data, ?) FROM trajectory_metadata_blob WHERE id=?",
                               (root_filter.encode(), "main")).fetchone()
            if match is None or not match[0]:
                return None
        db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, MAX_BLOB)
        identity = db.execute("SELECT cascade_id FROM trajectory_meta LIMIT 1").fetchone()
        row = db.execute("SELECT data FROM trajectory_metadata_blob WHERE id=?", ("main",)).fetchone()
    if identity is None or row is None:
        return None
    thread = str(UUID(identity[0]))
    if path.stem != thread:
        raise RuntimeError("Conversation filename and stored identity disagree")
    meta = MESSAGES["TrajectoryMetadata"].FromString(row[0])
    parent = str(UUID(meta.parent)) if meta.parent else None
    label = " · ".join(value for value in (meta.spec.type_name, meta.spec.role) if value)[:80]
    return Metadata(thread, parent, label or "agy subagent")


@dataclass
class AgyChild:
    path: Path
    meta: Metadata
    active: bool = True
    lines: deque[str] = field(default_factory=lambda: deque(maxlen=12))
    revision: int = 0
    published: tuple[bool, int] | None = None
    seen: dict[int, str] = field(default_factory=dict)

    def poll(self) -> None:
        with closing(sqlite3.connect(self.path.resolve().as_uri() + "?mode=ro", uri=True, timeout=1)) as db:
            db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, MAX_BLOB)
            rows = db.execute("SELECT idx,step_type,status,metadata,step_payload,step_format FROM steps ORDER BY idx DESC LIMIT 32").fetchall()
        current: dict[int, str] = {}
        # Step enums verified in CortexStepType/CortexStepStatus. A DONE tool is
        # not a finished child; only an explicit final response/finish folds it.
        self.active = True
        for idx, kind, status, raw_meta, raw_payload, format_id in reversed(rows):
            if format_id != 0:
                raise RuntimeError(f"Unsupported agy step format: {format_id}")
            meta = MESSAGES["StepMetadata"].FromString(raw_meta or b"")
            step = MESSAGES["Step"].FromString(raw_payload or b"")
            text = meta.summary or meta.action
            if meta.tool.name:
                text = meta.tool.name
                if meta.tool.arguments:
                    try:
                        args = json.loads(meta.tool.arguments)
                    except json.JSONDecodeError:
                        args = None
                    if isinstance(args, dict):
                        keys = ("Message",) if meta.tool.name == "send_message" else (
                            "description", "title", "file_path", "AbsolutePath", "Path", "path")
                        for key in keys:
                            if isinstance(args.get(key), str) and args[key].strip():
                                text += ": " + args[key]
                                break
            if kind == 15:
                response = step.planner.modified or step.planner.response
                if response:
                    text = response
                if status == 3 and response and not step.planner.tools:
                    self.active = False
                elif status != 3 or step.planner.tools:
                    self.active = True
                    if not text and step.planner.tools:
                        text = ", ".join(tool.name for tool in step.planner.tools)
            elif kind == 2 and status == 3:
                self.active = False
            else:
                self.active = True
            if status in (6, 12):
                self.active = False
            elif status == 9:
                text = "Waiting: " + (text or self.meta.label)
            elif status == 7:
                text = "Tool error: " + (text or self.meta.label)
            text = " ".join(text.split())[:240]
            fingerprint = f"{kind}:{status}:{text}:{self.active}"
            current[idx] = fingerprint
            if text and self.seen.get(idx) != fingerprint:
                self.lines.append(text)
        self.revision = int.from_bytes(hashlib.sha256(repr(current).encode()).digest()[:8], "big")
        self.seen = current


class AgyBridge(Bridge):
    provider = "agy"

    def __init__(self, crew: Path, parent_session: Path, pane: str, pid: int):
        self.crew = crew
        self.parent_session = parent_session
        parent = read_metadata(parent_session)
        if parent is None or parent.parent is not None:
            raise ValueError("--parent-session must be a complete root agy conversation database")
        self.parent = parent.thread
        self.source = f"agy-db:{self.parent}"
        self.pane = pane
        self.pid = pid
        self.epoch = None
        self.files: dict[Path, tuple[tuple[int, ...], Metadata | None]] = {}
        self.children: dict[str, AgyChild] = {}

    def discover(self) -> None:
        for path in sorted(self.parent_session.parent.glob("*.db")):
            if not re.fullmatch(r"[0-9a-f-]{36}", path.stem):
                continue
            stat = path.stat()
            wal = Path(str(path) + "-wal")
            wal_stat = wal.stat() if wal.exists() else None
            signature = (stat.st_mtime_ns, stat.st_size,
                         wal_stat.st_mtime_ns if wal_stat else 0, wal_stat.st_size if wal_stat else 0)
            cached = self.files.get(path)
            if cached is None or signature != cached[0]:
                found = read_metadata(path, self.parent)
                self.files[path] = (signature, found)
        known = {self.parent, *self.children}
        while True:
            added = False
            for path, (_, meta) in self.files.items():
                if meta is not None and meta.parent in known and meta.thread not in known:
                    if len(self.children) >= 64:
                        raise RuntimeError("Selected agy tree exceeds 64 children")
                    self.children[meta.thread] = AgyChild(path, meta)
                    known.add(meta.thread)
                    added = True
            if not added:
                return


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--crew", type=Path, required=True)
    parser.add_argument("--parent-session", type=Path, required=True, help="Explicit root agy conversation .db")
    parser.add_argument("--pane", required=True)
    parser.add_argument("--pid", type=int, required=True, help="Verified agy process in that pane")
    parser.add_argument("--once", action="store_true")
    args = parser.parse_args()
    if not args.crew.is_absolute() or not args.crew.is_file():
        parser.error("--crew must be an existing absolute executable path")
    if not re.fullmatch(r"p[1-9][0-9]*", args.pane) or args.pid <= 0:
        parser.error("--pane and --pid must identify an existing pane and process")
    try:
        AgyBridge(args.crew, args.parent_session.resolve(strict=True), args.pane, args.pid).run(args.once)
    except (OSError, ValueError, RuntimeError, sqlite3.Error, DecodeError, subprocess.TimeoutExpired) as error:
        print(f"agy-subagent-bridge: {error}", file=sys.stderr, flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
