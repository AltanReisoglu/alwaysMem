"""Runs the example with a model that follows a script: ALWAYSMEM=path/to/alwaysmem python3 test_agent.py"""

import json
import os
import tempfile
import unittest
from pathlib import Path

import agent
from alwaysmem import Memory


class Killed(Exception):
    pass


def script(*turns):
    """A model that says these things in turn, and keeps what it was given."""
    turns = iter(turns)
    seen = []

    def model(messages, tools):
        seen.append(json.dumps(messages, ensure_ascii=False))
        turn = next(turns)
        if isinstance(turn, str):
            return {"role": "assistant", "content": turn}
        if turn is Killed:
            raise Killed
        name, arguments = turn
        assert name in [tool["name"] for tool in tools], name
        call = {"id": "1", "type": "function", "function": {"name": name, "arguments": json.dumps(arguments)}}
        return {"role": "assistant", "content": None, "tool_calls": [call]}

    model.seen = seen
    return model


class AgentTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        os.environ["ALWAYSMEM_DIR"] = str(self.folder / "memory")
        self.memory = Memory(project="my-bot")

    def run_agent(self, model):
        return agent.run("Send the report", self.memory, model, may_run=lambda command: True)

    def test_goes_on_after_a_crash(self):
        sent = self.folder / "sent"
        send = ("shell", {"command": f"echo report >> {sent}", "key": "report/1"})
        task = {"goal": "Send the report", "purpose": "Ali waits for it", "next": "tell Ali"}
        with self.assertRaises(Killed):
            self.run_agent(script(send, ("change_task", task), Killed))

        model = script(send, ("remember", {"text": "Ali reads his mail in the morning"}), "All done")
        self.assertEqual(self.run_agent(model), "All done")
        self.assertIn("Next: tell Ali", model.seen[0])
        self.assertIn("done already", model.seen[1])
        self.assertEqual(sent.read_text(), "report\n")
        self.assertIn("Ali reads", self.memory.wake())

    def test_a_mistake_comes_back_as_text(self):
        model = script(("change_task", {"goal": "x"}), "ok")
        self.run_agent(model)
        self.assertIn("needs a `purpose`", model.seen[1])

    def test_works_without_its_memory(self):
        broken = Memory(program="/no/such/program")
        self.assertEqual(broken.wake(), "")
        self.assertTrue(broken.before("ls").allow)
        self.assertFalse(broken.before("mail", key="a").allow)

    def test_keeps_people_apart(self):
        ali, veli = (Memory(project="my-bot", person=name) for name in ("ali", "veli"))
        self.assertNotIn("error", ali.tool("remember", text="The surprise party is on Friday", share=False))
        self.assertIn("Friday", ali.message("When is the party?"))
        self.assertNotIn("Friday", veli.message("When is the party?") + veli.wake())


if __name__ == "__main__":
    unittest.main()
