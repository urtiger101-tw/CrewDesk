"""SQLite/protobuf fixtures for agy's read-only child-card bridge."""
from pathlib import Path
from contextlib import closing
import sqlite3
import tempfile
import unittest
from unittest.mock import Mock

from adapters.agy_subagent_bridge import AgyBridge, AgyChild, MESSAGES, read_metadata


PARENT = "00000000-0000-4000-8000-000000000001"
CHILD = "00000000-0000-4000-8000-000000000002"
OTHER = "00000000-0000-4000-8000-000000000003"


class AgyBridgeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.parent = self.database(PARENT)
        self.child = self.database(CHILD, PARENT)

    def database(self, cid, parent=""):
        path = self.root / f"{cid}.db"
        meta = MESSAGES["TrajectoryMetadata"](parent=parent, root=PARENT)
        if parent:
            meta.spec.type_name = "team_test_engineer"
            meta.spec.role = "Test Engineer"
        with closing(sqlite3.connect(path)) as db, db:
            db.executescript("""
                CREATE TABLE trajectory_meta (trajectory_id TEXT, cascade_id TEXT);
                CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB);
                CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, status INTEGER,
                    metadata BLOB, step_payload BLOB, step_format INTEGER);
            """)
            db.execute("INSERT INTO trajectory_meta VALUES (?, ?)", (cid, cid))
            db.execute("INSERT INTO trajectory_metadata_blob VALUES ('main', ?)", (meta.SerializeToString(),))
        return path

    def step(self, idx, kind, status, response="", tool="", arguments=""):
        payload = MESSAGES["Step"]()
        meta = MESSAGES["StepMetadata"]()
        if response:
            payload.planner.response = response
        if tool:
            meta.tool.name = tool
            meta.tool.arguments = arguments
        with closing(sqlite3.connect(self.child)) as db, db:
            db.execute("INSERT OR REPLACE INTO steps VALUES (?, ?, ?, ?, ?, 0)",
                       (idx, kind, status, meta.SerializeToString(), payload.SerializeToString()))

    def test_only_actual_descendants_are_selected(self):
        self.database(OTHER)
        bridge = AgyBridge(Path("unused"), self.parent, "p6", 123)
        bridge.discover()
        self.assertEqual(set(bridge.children), {CHILD})
        self.assertEqual(bridge.children[CHILD].meta.label, "team_test_engineer · Test Engineer")

    def test_read_only_progress_and_final_then_resume(self):
        self.step(0, 132, 2, tool="view_file", arguments='{"path":"D:/CrewDesk/docs/principles.md","command":"SECRET"}')
        child = AgyChild(self.child, read_metadata(self.child))
        child.poll()
        self.assertTrue(child.active)
        self.assertIn("view_file: D:/CrewDesk/docs/principles.md", "\n".join(child.lines))
        self.assertNotIn("SECRET", "\n".join(child.lines))
        self.step(0, 132, 3, tool="view_file")
        child.poll()
        self.assertTrue(child.active, "a completed tool is not a completed child")
        self.step(1, 15, 3, response="AGY_FLOAT_TEST_PASS")
        child.poll()
        self.assertFalse(child.active)
        self.step(2, 132, 9, tool="view_file")
        child.poll()
        self.assertTrue(child.active)
        self.assertIn("Waiting", child.lines[-1])

    def test_native_path_and_progress_message_are_displayed(self):
        self.step(0, 132, 3, tool="read_file", arguments='{"Path":"D:/CrewDesk/docs/principles.md"}')
        self.step(1, 132, 3, tool="send_message", arguments='{"Message":"AGY_FLOAT_LIVE_RUNNING","Recipient":"parent"}')
        self.step(2, 132, 2, tool="run_command", arguments='{"Message":"SECRET","CommandLine":"SECRET"}')
        child = AgyChild(self.child, read_metadata(self.child))
        child.poll()
        text = "\n".join(child.lines)
        self.assertIn("read_file: D:/CrewDesk/docs/principles.md", text)
        self.assertIn("send_message: AGY_FLOAT_LIVE_RUNNING", text)
        self.assertNotIn("SECRET", text)
        self.assertTrue(child.active)

    def test_publisher_uses_agy_and_suppresses_completed_history(self):
        self.step(0, 15, 3, response="done")
        bridge = AgyBridge(Path("unused"), self.parent, "p6", 123)
        bridge.query = Mock(return_value={})
        bridge.discover()
        bridge.publish()
        bridge.query.assert_not_called()
        self.step(1, 132, 2, tool="view_file")
        bridge.publish()
        start = bridge.query.call_args_list[0].args[0]
        self.assertEqual(start[start.index("--agent") + 1], "agy")
        bridge.publish()
        self.assertEqual(bridge.query.call_count, 2)
        self.step(2, 15, 3, response="done again")
        bridge.publish()
        self.assertEqual(bridge.query.call_args.args[0][2], "stop-reported")

    def test_pid_binding_requires_agy_not_codex(self):
        bridge = AgyBridge(Path("unused"), self.parent, "p6", 123)
        bridge.query = Mock(return_value={"panes": [{"pane_id": "p6", "detected_agent": {"agent": "codex", "process_id": 123}}]})
        self.assertFalse(bridge.bound())
        bridge.query.return_value["panes"][0]["detected_agent"]["agent"] = "agy"
        self.assertTrue(bridge.bound())

    def test_unknown_step_format_fails_without_guessing(self):
        self.step(0, 132, 2, tool="view_file")
        with closing(sqlite3.connect(self.child)) as db, db:
            db.execute("UPDATE steps SET step_format=99")
        child = AgyChild(self.child, read_metadata(self.child))
        with self.assertRaisesRegex(RuntimeError, "format"):
            child.poll()


if __name__ == "__main__":
    unittest.main()
