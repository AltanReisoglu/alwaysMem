"""Tries the plugin with the real program and a stand-in for Hermes:

    ALWAYSMEM=path/to/alwaysmem python3 test_alwaysmem.py
"""

import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import alwaysmem

PROGRAM = os.environ.get("ALWAYSMEM", "alwaysmem")


class Hermes:
    """Calls the plugin in the order in which Hermes 0.20.2 does."""

    def __init__(self, **settings):
        self.settings = settings
        self.hooks = {}
        self.tools = {}
        self.calls = 0
        self.turn = 0
        self.who = {}
        alwaysmem.register(self)

    def get_config(self, key, default=None):
        return self.settings.get(key, default)

    def register_hook(self, name, callback):
        self.hooks.setdefault(name, []).append(callback)

    def register_tool(self, name, toolset, schema, handler):
        assert schema["name"] == name and schema["parameters"]["type"] == "object"
        self.tools[name] = handler

    def fire(self, name, **data):
        answers = [callback(**self.who, telemetry_schema_version=1, **data) for callback in self.hooks.get(name, [])]
        return [answer for answer in answers if answer is not None]

    def hears(self, text, session="s", history=(), platform="cli", sender="", parent=""):
        self.turn += 1
        self.who = {"session_id": session, "task_id": session, "turn_id": f"{session}:{self.turn}"}
        told = self.fire("pre_llm_call", user_message=text, conversation_history=list(history), platform=platform,
                         sender_id=sender, parent_session_id=parent, is_first_turn=not history)
        return "\n\n".join(answer["context"] for answer in told)

    def thinks(self, history):
        self.fire("pre_api_request", conversation_history=history, message_count=len(history))

    def uses(self, tool, args, result, status="ok"):
        self.calls += 1
        call = {"tool_name": tool, "args": args, "tool_call_id": f"call-{self.calls}"}
        stops = [answer["message"] for answer in self.fire("pre_tool_call", **call) if answer["action"] == "block"]
        if stops:
            result = json.dumps({"error": stops[0]})
            self.fire("post_tool_call", **call, result=result, status="blocked", error_message=stops[0])
            return result
        told = next(iter(self.fire("transform_tool_result", **call, result=result, status=status)), result)
        self.fire("post_tool_call", **call, result=told, status=status)
        return told

    def says(self, text):
        self.fire("post_llm_call", assistant_response=text)

    def remembers(self, text, **more):
        ids = {"session_id": self.who["session_id"], "task_id": self.who["task_id"]}
        return json.loads(self.tools["alwaysmem_remember"]({"text": text, **more}, **ids))


def terminal(output, code=0):
    return json.dumps({"output": output, "exit_code": code, "error": None})


class PluginTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        known = {name: value for name, value in os.environ.items() if not name.startswith(("ALWAYSMEM", "HERMES"))}
        known |= {"ALWAYSMEM": PROGRAM, "ALWAYSMEM_DIR": str(self.folder / "memory"), "ALWAYSMEM_HIDE_ONE_IN": "0",
                  "ALWAYSMEM_PROJECT": "bot"}
        patch = mock.patch.dict(os.environ, known, clear=True)
        patch.start()
        self.addCleanup(patch.stop)

    def alwaysmem(self, *arguments):
        done = subprocess.run([PROGRAM, *arguments], capture_output=True, encoding="utf-8", check=True)
        return done.stdout

    def test_knows_after_a_restart_where_it_was(self):
        hermes = Hermes()
        hermes.hears("Send the report")
        task = {"goal": "Send the report", "purpose": "Ali waits for it", "next": "tell Ali"}
        ids = {"session_id": "s", "task_id": "s"}
        self.assertNotIn("error", json.loads(hermes.tools["alwaysmem_change_task"](task, **ids)))
        hermes.uses("terminal", {"command": "./send"}, terminal("sent"))
        hermes.says("It is on its way")
        self.assertNotIn("tell Ali", hermes.hears("Thanks"))

        told = Hermes().hears("Where were we?", session="s2")
        self.assertIn("tell Ali", told)
        history = self.alwaysmem("history", "way")
        self.assertIn("It is on its way", history)

    def test_repeats_a_rule_before_the_step(self):
        self.alwaysmem("add", "Run the tests first", "--kind", "constraint", "--when", "git push")
        hermes = Hermes()
        hermes.hears("Publish it")
        # The rule is in the memory that the agent has only just got. It is told again once that is a while ago.
        for step in range(10):
            hermes.uses("terminal", {"command": f"cat {step}.txt"}, terminal(f"{step}"))
        push = ("terminal", {"command": "git push"}, terminal("pushed"))
        self.assertIn("Run the tests first", hermes.uses(*push))
        os.environ["ALWAYSMEM_NOW"] = "4000000000000"
        self.assertEqual(hermes.uses(*push), push[2])
        self.assertEqual(self.alwaysmem("history", "git push").count("stopped once"), 1)

    def test_puts_a_hint_below_the_result(self):
        hermes = Hermes()
        hermes.hears("Fix it")
        failed = terminal("Traceback\nValueError: no such port 5433", 1)
        for attempt in range(2):
            told = hermes.uses("terminal", {"command": f"python try{attempt}.py"}, failed, "error")
            self.assertEqual(told, failed)
        # A script reads what its tools gave, so the hint has to wait for something that the model reads.
        hermes.fire("pre_tool_call", tool_name="terminal", args={"command": "python try3.py"}, tool_call_id="")
        script = {"tool_name": "terminal", "args": {"command": "python try3.py"}, "tool_call_id": "", "result": failed}
        hermes.fire("post_tool_call", **script, status="error")
        self.assertEqual(hermes.fire("transform_tool_result", **script, status="error"), [])
        told = hermes.uses("execute_code", {"code": "…"}, terminal("nothing"))
        self.assertTrue(told.startswith(terminal("nothing") + "\n\n[alwaysmem] The same error"), told)
        told = [hermes.uses("terminal", {"command": f"python file{n}.py"}, failed, "error") for n in range(12)]
        told = [text for text in told if text != failed]
        self.assertTrue(told and told[0].startswith(failed + "\n\n[alwaysmem] The same error"), told)
        self.assertEqual(self.alwaysmem("history", "file3").count("file3"), 1)

    def test_tells_nobody_what_somebody_else_said(self):
        hermes = Hermes(people={"telegram:2": "telegram:1", "telegram:9": ""})
        hermes.hears("Hi", session="a", platform="telegram", sender="1")
        self.assertIn("share", hermes.remembers("The surprise party is on Friday")["error"])
        hermes.remembers("The surprise party is on Friday", share=False)
        party = "When is the surprise party?"
        self.assertIn("Friday", hermes.hears(party, session="b", platform="telegram", sender="1"))
        self.assertIn("Friday", hermes.hears(party, session="c", platform="telegram", sender="2"))
        self.assertNotIn("Friday", hermes.hears(party, session="d", platform="telegram", sender="3"))
        self.assertNotIn("Friday", hermes.hears(party, session="e", platform="discord", sender="1"))
        self.assertNotIn("Friday", hermes.hears(party, session="f", platform="telegram"))
        self.assertNotIn("Friday", hermes.hears(party, session="g"))
        # Everybody in a group reads the answer.
        group = {"HERMES_SESSION_CHAT_ID": "77", "HERMES_SESSION_CHAT_TYPE": "group"}
        with mock.patch.dict(os.environ, group):
            self.assertNotIn("Friday", hermes.hears(party, session="h", platform="telegram", sender="1"))
            hermes.remembers("The group meets at the harbour", share=False)
            self.assertIn("harbour", hermes.hears("harbour?", session="i", platform="telegram", sender="3"))
        # Whoever writes in the group hears it alone too, and nobody else does.
        self.assertIn("harbour", hermes.hears("harbour?", session="j", platform="telegram", sender="1"))
        self.assertNotIn("harbour", hermes.hears("harbour?", session="m", platform="telegram", sender="4"))
        # What the owner allowed to be for everybody.
        hermes.hears("Hi", session="k", platform="telegram", sender="9")
        hermes.remembers("The office is closed in August")
        self.assertIn("August", hermes.hears("office?", session="l", platform="telegram", sender="3"))

    def test_an_agent_that_it_starts_works_for_the_same_person(self):
        hermes = Hermes()
        hermes.hears("Hi", session="a", platform="telegram", sender="1")
        hermes.remembers("The surprise party is on Friday", share=False)
        self.assertIn("Friday", hermes.hears("Order a cake", session="child", platform="telegram", parent="a"))
        hermes.uses("terminal", {"command": "order cake"}, terminal("ok"))
        self.assertNotIn("Order a cake", self.alwaysmem("history", "cake"))
        self.assertIn("order cake", self.alwaysmem("history", "cake"))
        self.assertNotIn("order cake", self.alwaysmem("history", "cake", "--person", "telegram:3"))

    def test_wakes_again_when_the_context_was_cut(self):
        hermes = Hermes()
        hermes.hears("Send the report")
        hermes.remembers("The report goes to Ali")
        history = [{"role": "user", "content": "Send the report"}]
        hermes.thinks(history)
        self.assertEqual(hermes.uses("terminal", {"command": "ls"}, terminal("a")), terminal("a"))
        cut = [{"role": "user", "content": "They wanted a report", "_compressed_summary": True}]
        hermes.thinks(cut)
        self.assertIn("goes to Ali", hermes.uses("terminal", {"command": "ls b"}, terminal("b")))
        hermes.thinks(cut)
        self.assertEqual(hermes.uses("terminal", {"command": "ls c"}, terminal("c")), terminal("c"))
        self.assertNotIn("goes to Ali", hermes.hears("Go on", history=cut))
        cut = [{"role": "user", "content": "They still want it", "_compressed_summary": True}]
        self.assertIn("goes to Ali", hermes.hears("Go on", history=cut))

    def test_does_not_record_its_own_reviews(self):
        hermes = Hermes()
        hermes.hears("Hello")
        self.assertEqual(hermes.hears("Review the conversation above", parent="s"), "")
        hermes.uses("skill_manage", {"action": "review-create"}, terminal("made"))
        hermes.says("Nothing to review")
        self.assertIn("Hello", self.alwaysmem("history", "hello"))
        self.assertNotIn("eview", self.alwaysmem("history", "review"))

    def test_knows_which_files_a_step_touches(self):
        (self.folder / "a.py").touch()
        patch = "*** Begin Patch\n*** Update File: a.py\n@@\n-x\n+y\n*** Add File: new/b.py\n+z\n*** End Patch"
        found = alwaysmem.step("patch", {"mode": "patch", "patch": patch}, None, str(self.folder))
        self.assertEqual(found["writes"], [str(self.folder / "a.py"), "new/b.py"])
        found = alwaysmem.step("write_file", {"path": "a.py"}, {"resolved_path": "/srv/a.py"}, str(self.folder))
        self.assertEqual(found["writes"], ["/srv/a.py"])
        self.assertTrue(found["harmless"])
        found = alwaysmem.step("read_file", {"path": "a.py"}, None, str(self.folder))
        self.assertEqual((found["reads"], found["writes"]), ([str(self.folder / "a.py")], []))

    def test_goes_on_without_its_memory(self):
        with self.assertLogs("alwaysmem", "WARNING"):
            self.assertEqual(Hermes(program="/nowhere").hooks, {})

        hermes = Hermes()
        (self.folder / "memory").write_text("This is no folder.")
        with self.assertLogs("alwaysmem", "WARNING"):
            self.assertEqual(hermes.hears("Hello"), "")
            self.assertEqual(hermes.uses("terminal", {"command": "ls"}, terminal("a")), terminal("a"))
            self.assertIn("error", hermes.remembers("This is lost"))
        (self.folder / "memory").unlink()
        self.alwaysmem("add", "It works again")
        self.assertIn("It works again", hermes.hears("Hello?"))


if __name__ == "__main__":
    unittest.main()
