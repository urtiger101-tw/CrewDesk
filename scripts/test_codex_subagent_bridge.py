"""Offline regressions for the explicitly bound Codex rollout bridge."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock

from adapters.codex_subagent_bridge import Bridge, Child, metadata


PARENT = "01a1c8fd-7ef8-7ea0-a41a-539afc947bfe"
CHILD = "01a1c901-375b-7621-93b6-b1fc3706ff31"
OTHER = "01a1c901-7b54-7f70-abe9-50f26aa8c46e"


def record(kind, **payload):
    return json.dumps({"type": kind, "payload": payload}).encode() + b"\n"


def meta(thread, parent=None):
    source = "vscode" if parent is None else {
        "subagent": {"thread_spawn": {
            "parent_thread_id": parent, "agent_path": "/root/storage",
            "agent_nickname": "Archimedes", "agent_role": "worker",
        }}
    }
    return record("session_meta", id=thread, source=source)


class CodexBridgeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.parent = self.root / "rollout-parent.jsonl"
        self.parent.write_bytes(meta(PARENT))
        self.path = self.root / "rollout-child.jsonl"
        self.path.write_bytes(meta(CHILD, PARENT))

    def append(self, data):
        with self.path.open("ab") as stream:
            stream.write(data)

    def child(self):
        return Child(self.path, metadata(self.path))

    def test_actual_parent_metadata_selects_children_not_same_directory(self):
        unrelated = self.root / "rollout-unrelated.jsonl"
        unrelated.write_bytes(meta(OTHER, OTHER))
        bridge = Bridge(Path("unused"), self.parent, "p1", 123)
        bridge.discover()
        self.assertEqual(list(bridge.children), [CHILD])
        self.assertIn("storage", bridge.children[CHILD].meta.label)

    def test_commentary_and_tools_display_but_private_reasoning_and_commands_do_not(self):
        self.append(record("event_msg", type="task_started"))
        self.append(record("response_item", type="reasoning", text="private reasoning"))
        self.append(record("response_item", type="message", role="assistant",
                           phase="commentary", content=[{"type": "output_text", "text": "檢查儲存模組"}]))
        self.append(record("response_item", type="function_call", name="exec_command",
                           arguments=json.dumps({"cmd": "SECRET_COMMAND", "description": "Run storage checks"})))
        self.append(record("response_item", type="custom_tool_call", name="exec",
                           input='text(await tools.exec_command({cmd:"SECOND_SECRET"}));'))
        child = self.child()
        child.poll()
        self.assertTrue(child.active)
        text = "\n".join(child.lines)
        self.assertIn("檢查儲存模組", text)
        self.assertIn("exec_command: Run storage checks", text)
        self.assertIn("exec: exec_command", text)
        self.assertNotIn("private reasoning", text)
        self.assertNotIn("SECRET_COMMAND", text)
        self.assertNotIn("SECOND_SECRET", text)

    def test_partial_json_waits_and_completion_then_resume_reopens(self):
        self.append(record("event_msg", type="task_started"))
        child = self.child()
        child.poll()
        finished = record("event_msg", type="task_complete")
        self.append(finished[:-4])
        child.poll()
        self.assertTrue(child.active)
        self.append(finished[-4:])
        child.poll()
        self.assertFalse(child.active)
        self.append(record("event_msg", type="task_started"))
        child.poll()
        self.assertTrue(child.active)

    def test_final_answer_phase_is_a_turn_end_not_permanent_completion(self):
        self.append(record("event_msg", type="task_started"))
        self.append(record("response_item", type="message", role="assistant",
                           phase="final_answer", content=[{"type": "output_text", "text": "Done"}]))
        child = self.child()
        child.poll()
        self.assertFalse(child.active)
        self.append(record("response_item", type="function_call", name="read_file", arguments="{}"))
        child.poll()
        self.assertTrue(child.active)

    def test_finished_history_does_not_flash_and_unchanged_output_is_not_replayed(self):
        self.append(record("event_msg", type="task_started"))
        self.append(record("event_msg", type="task_complete"))
        bridge = Bridge(Path("unused"), self.parent, "p1", 123)
        bridge.query = Mock(return_value={})
        bridge.discover()
        bridge.publish()
        bridge.query.assert_not_called()
        self.append(record("event_msg", type="task_started"))
        bridge.publish()
        self.assertEqual(bridge.query.call_count, 2)
        bridge.publish()
        self.assertEqual(bridge.query.call_count, 2)
        self.append(record("event_msg", type="task_complete"))
        bridge.publish()
        self.assertEqual(bridge.query.call_args.args[0][2], "stop-reported")
        self.assertNotIn("complete", [call.args[0][2] for call in bridge.query.call_args_list])

    def test_binding_rejects_a_different_pane_process(self):
        bridge = Bridge(Path("unused"), self.parent, "p1", 123)
        bridge.query = Mock(return_value={"panes": [{"pane_id": "p1",
            "detected_agent": {"agent": "codex", "process_id": 999}}]})
        self.assertFalse(bridge.bound())
        with self.assertRaisesRegex(RuntimeError, "does not own"):
            bridge.run(True)

    def test_nested_children_follow_metadata_and_never_their_directory_alone(self):
        grandchild = self.root / "rollout-grandchild.jsonl"
        grandchild.write_bytes(meta(OTHER, CHILD))
        bridge = Bridge(Path("unused"), self.parent, "p1", 123)
        bridge.discover()
        self.assertEqual(set(bridge.children), {CHILD, OTHER})

    def test_changed_hub_epoch_never_receives_child_events(self):
        bridge = Bridge(Path("unused"), self.parent, "p1", 123)
        bridge.query = Mock(side_effect=[
            {"panes": [{"pane_id": "p1", "detected_agent": {"agent": "codex", "process_id": 123}}]},
            {"daemon_epoch": "old", "children": []},
            {"daemon_epoch": "new", "children": []},
        ])
        with self.assertRaisesRegex(RuntimeError, "hub changed"):
            bridge.run(True)
        self.assertEqual(bridge.query.call_count, 3)
        self.assertTrue(all(call.args[0][0] == "pane" or call.args[0][2] == "list"
                            for call in bridge.query.call_args_list))


if __name__ == "__main__":
    unittest.main()
