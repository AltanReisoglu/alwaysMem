"""Connects any Python agent to alwaysMem. Copy this file next to your agent; it needs nothing but Python.

    memory = Memory(project="my-bot")
    context = memory.wake()                       # put this into the system prompt
    context = memory.message("Hi there")          # and this next to the user's message
    step = memory.before("send_mail", {"to": "ali"}, key="mail/42")
    if step.allow:
        memory.after("send_mail", {"to": "ali"}, output="sent", ok=True, key="mail/42")
    memory.end("Done")
"""

import json
import os
import subprocess
from dataclasses import dataclass


@dataclass
class Answer:
    context: str
    allow: bool
    reason: str


class Memory:
    def __init__(self, project=None, session=None, agent=None, person=None, program=None):
        """If the agent talks with several people, make one of these for each `person`: a name that stays the same."""
        self.program = program or os.environ.get("ALWAYSMEM", "alwaysmem")
        self.who = {"project": project, "session": session, "agent": agent, "person": person}

    def wake(self, **more):
        """Call this when the agent starts, and after its context was cut."""
        return self._moment("wake", more).context

    def message(self, text, **more):
        """If `person` is a group, say with `speaker` who of them wrote it."""
        return self._moment("message", {"text": text, **more}).context

    def before(self, tool, input=None, **more):
        """Don't run the tool if `allow` is false, and give the model `reason` instead.

        `key` names a job that must not happen twice, such as `invoice/2026-12`."""
        return self._moment("before", {"tool": tool, "input": input, **more})

    def after(self, tool, input=None, output=None, ok=None, **more):
        """`ok` says whether it went well. Leave it out if you can't tell."""
        return self._moment("after", {"tool": tool, "input": input, "output": output, "ok": ok, **more})

    def end(self, text):
        self._moment("end", {"text": text})

    def tools(self):
        """The tools of the memory, for you to hand to your model."""
        return json.loads(self._run(["tools"], None).stdout)

    def tool(self, name, **input):
        """Runs one of them. An error comes back as text, so that the model can read it."""
        arguments = ["tool", name]
        for option in ("project", "person"):
            if self.who[option]:
                arguments += [f"--{option}", self.who[option]]
        result = self._run(arguments, input)
        return json.loads(result.stdout) if result.returncode == 0 else {"error": result.stderr.strip()}

    def _moment(self, moment, data):
        sent = {name: value for name, value in {**self.who, **data}.items() if value is not None}
        try:
            answer = json.loads(self._run(["agent", moment], sent).stdout)
        except (OSError, ValueError) as error:
            # Without its memory the agent goes on, but not with a job that may have been done before.
            answer = {"allow": "key" not in sent, "reason": "the memory can't be reached", "error": str(error)}
        if "error" in answer:
            print(f"alwaysmem: {answer['error']}")
        return Answer(answer.get("context", ""), answer["allow"], answer.get("reason", ""))

    def _run(self, arguments, input):
        text = "" if input is None else json.dumps(input)
        return subprocess.run([self.program, *arguments], input=text, capture_output=True, encoding="utf-8")
