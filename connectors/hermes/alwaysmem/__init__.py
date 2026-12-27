"""Connects Hermes to alwaysMem. Written for Hermes 0.20.2; it needs nothing but Python and the program `alwaysmem`.

The hooks of Hermes become the five moments that alwaysMem knows: wake, message, before, after and end. Whatever goes
wrong here, Hermes goes on without its memory and writes a warning into its log.
"""

import json
import logging
import os
import re
import subprocess
import threading
from collections import OrderedDict, deque
from dataclasses import dataclass, field

log = logging.getLogger(__name__)

PREFIX = "alwaysmem_"
SECONDS = 10
# A subagent has a small job, and gets a small packet.
ROOM_OF_A_SUBAGENT = 3_000
# Hermes puts longer results into a file and shows the model only how they begin.
LONGEST_RESULT = 90_000
MOST_TALKS = 1_000

# Hermes has its own guard against these, so nobody hears them twice.
SKIPPED_HINTS = "same_step,same_result,no_progress"

# Tools that do nothing outside of the project. Those that aren't here may do a job that must not happen twice.
HARMLESS = {
    "clarify", "delegate_task", "memory", "patch", "read_file", "read_preview", "read_terminal", "read_window_below",
    "search_files", "session_search", "skill_manage", "skill_view", "skills_list", "todo", "video_analyze",
    "vision_analyze", "web_extract", "web_search", "write_file", "x_search",
}

# Where the owner of the machine sits, or where nobody does.
NO_CHAT = {
    "", "api_server", "cli", "codex", "cron", "desktop", "gateway", "kanban", "local", "msgraph_webhook", "tool", "tui",
    "webhook",
}

PATCHED = re.compile(r"^\*\*\* (?:Update|Add|Delete|Move) File: *(.+?) *$", re.MULTILINE)


@dataclass
class Talk:
    """What one session of Hermes is about. A subagent has its own."""

    session: str
    agent: str | None
    person: str | None
    folder: str
    # Who writes, if `person` is a group.
    speaker: str | None = None
    is_awake: bool = False
    # The summary that stands for what was cut from the context.
    summary: int | None = None
    # What the model still has to be told: where the agent is, and hints.
    packet: str = ""
    hints: list = field(default_factory=list)

    def take(self):
        told, self.packet = [self.packet], ""
        while self.hints:
            told.append(self.hints.pop(0))
        return [text for text in told if text]


class Memory:
    def __init__(self, program="alwaysmem", project=None, people=None):
        self.program = program
        self.project = project
        self.people = people or {}
        self.lock = threading.Lock()
        self.talks = OrderedDict()
        # Hermes looks over its own work in the background, under the name of the session. Nobody said any of that.
        self.reviews = deque(maxlen=100)
        # The calls that are in the memory already.
        self.recorded = deque(maxlen=1_000)

    # The hooks

    def wake(self, session_id="", turn_id="", task_id="", parent_session_id="", platform="", sender_id="",
             conversation_history=None, **_):
        if parent_session_id and parent_session_id == session_id:
            self.reviews.append(turn_id)
            return None
        summary = last_summary(conversation_history)
        with self.lock:
            talk = self.talks.get(session_id)
            parent = self.talks.get(parent_session_id) if parent_session_id else None
            if talk is None:
                talk = Talk(session_id, None, None, folder())
                if parent:
                    talk.session, talk.agent, talk.person = parent.session, session_id, parent.person
                talk.summary = summary
                self.talks[session_id] = talk
            if not parent:
                talk.person = self.person(platform, sender_id)
                talk.speaker = self.speaker(talk.person, platform, sender_id)
            # A script of the agent calls tools without saying which session it belongs to.
            self.talks[task_id or session_id] = talk
            self.talks.move_to_end(session_id)
            while len(self.talks) > MOST_TALKS:
                self.talks.popitem(last=False)
        if not talk.is_awake:
            self.wake_up(talk, "subagent" if talk.agent else "startup")
        elif was_cut(talk, summary):
            self.wake_up(talk, "compact")
        return context(talk.take())

    def message(self, session_id="", turn_id="", user_message=None, **_):
        talk = self.talk(session_id, turn_id)
        # What a subagent hears comes from another agent, and not from the user.
        if talk is None or talk.agent:
            return None
        said = self.moment(talk, "message", text=words(user_message), speaker=talk.speaker)
        return context([said["context"]])

    def look_for_cut(self, session_id="", turn_id="", conversation_history=None, **_):
        """Hermes doesn't say when it cuts the context. But then there is a new summary in it."""
        talk = self.talk(session_id, turn_id)
        if talk is not None and was_cut(talk, last_summary(conversation_history)):
            self.wake_up(talk, "compact")

    def before(self, tool_name="", args=None, session_id="", turn_id="", task_id="", tool_call_id="", **_):
        talk = self.talk(session_id or task_id, turn_id)
        if talk is None or "alwaysmem" in tool_name:
            return None
        answer = self.moment(talk, "before", call=tool_call_id or None, **step(tool_name, args, None, talk.folder))
        if answer["allow"]:
            talk.hints.append(answer["context"])
            return None
        self.recorded.append((session_id, tool_call_id))
        return {"action": "block", "message": answer.get("reason") or "alwaysmem stopped this step"}

    def after(self, tool_name="", args=None, result=None, session_id="", turn_id="", task_id="", tool_call_id="",
              status=None, error_message=None, **_):
        talk = self.talk(session_id or task_id, turn_id)
        if talk is None or "alwaysmem" in tool_name:
            return
        if tool_call_id:
            if (session_id, tool_call_id) in self.recorded:
                return
            self.recorded.append((session_id, tool_call_id))
        elif status == "blocked":
            return  # A script can't tell its calls apart. If this wasn't stopped here, it never began.
        result = parsed(result)
        answer = self.moment(
            talk,
            "after",
            call=tool_call_id or None,
            output=result if result not in (None, "") else error_message,
            ok={"ok": True, "error": False, "blocked": False}.get(status),
            **step(tool_name, args, result, talk.folder, is_over=True),
        )
        talk.hints.append(answer["context"])

    def tell(self, result=None, session_id="", turn_id="", tool_call_id="", **more):
        """Puts what the memory has to say below the result of a tool."""
        talk = self.talk(session_id, turn_id)
        # Without a number it goes to a script, and not to the model.
        if talk is None or not tool_call_id:
            return None
        # Hermes calls this before `post_tool_call`, which can't change the result any more.
        self.after(result=result, session_id=session_id, turn_id=turn_id, tool_call_id=tool_call_id, **more)
        if not isinstance(result, str) or len(result) > LONGEST_RESULT:
            return None
        told = talk.take()
        return "\n\n".join([result, *told]) if told else None

    def end(self, session_id="", turn_id="", assistant_response="", **_):
        talk = self.talk(session_id, turn_id)
        if talk is not None:
            self.moment(talk, "end", text=words(assistant_response))

    # The tools

    def tools(self):
        return json.loads(self.run(["tools"]).stdout)

    def tool(self, name, args, session_id="", task_id="", **_):
        talk = self.talk(session_id or task_id, "")
        if talk is None:
            return json.dumps({"error": "the memory can't tell which conversation this belongs to"})
        arguments = ["tool", name]
        if self.project:
            arguments += ["--project", self.project]
        if talk.person:
            arguments += ["--person", talk.person]
        try:
            done = self.run(arguments, args or {}, talk.folder)
        except (OSError, subprocess.SubprocessError) as error:
            return json.dumps({"error": f"the memory can't be reached: {error}"})
        return done.stdout.strip() if done.returncode == 0 else json.dumps({"error": done.stderr.strip()})

    # What they share

    def talk(self, session, turn):
        with self.lock:
            return None if turn and turn in self.reviews else self.talks.get(session)

    def person(self, platform, sender):
        """Who hears what the agent says. In a group that is the whole group."""
        if "ALWAYSMEM_PERSON" in os.environ:
            return None  # The program reads it itself.
        chat, kind = of_session("CHAT_ID"), of_session("CHAT_TYPE")
        if platform in NO_CHAT and not sender:
            name = platform
            person = None
        elif chat and kind not in ("", "dm"):
            name = person = f"{platform}:chat:{chat}"
        else:
            name = person = f"{platform}:{sender or chat or 'unknown'}"
        person = self.people.get(name, person)
        return str(person) if person else None

    def speaker(self, person, platform, sender):
        """Who of a group writes, by the name that they have when they write alone. What the group hears, they hear."""
        name = f"{platform}:{sender}"
        name = self.people.get(name, name)
        return str(name) if person and sender and name and str(name) != person else None

    def wake_up(self, talk, source):
        answer = self.moment(talk, "wake", source=source, room=ROOM_OF_A_SUBAGENT if talk.agent else None)
        talk.packet = answer["context"]
        talk.is_awake = "error" not in answer

    def moment(self, talk, moment, **data):
        data |= {"project": self.project, "session": talk.session, "agent": talk.agent, "person": talk.person}
        data = {name: value for name, value in data.items() if value is not None}
        try:
            answer = json.loads(self.run(["agent", moment], data, talk.folder).stdout)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            answer = {"error": str(error)}
        if "error" in answer:
            log.warning("alwaysmem: the memory isn't working, so this goes on without it: %s", answer["error"])
        for told in answer.get("told", []):
            log.warning("alwaysmem: %s", told)
        return {"context": "", "allow": True, **answer}

    def run(self, arguments, data=None, folder=None):
        return subprocess.run(
            [self.program, *arguments],
            input="" if data is None else json.dumps(data, default=str),
            capture_output=True,
            encoding="utf-8",
            timeout=SECONDS,
            cwd=folder if folder and os.path.isdir(folder) else None,
            env={"ALWAYSMEM_SKIP_HINTS": SKIPPED_HINTS, **os.environ},
        )


def step(tool, args, result, folder, is_over=False):
    """What a tool of Hermes does, before it runs or once it is over."""
    args = args if isinstance(args, dict) else {}
    paths = []
    if tool in ("read_file", "write_file", "patch"):
        known = isinstance(result, dict) and (result.get("files_modified") or result.get("resolved_path"))
        paths = known or args.get("path") or PATCHED.findall(args.get("patch") or "")
        paths = [full(path, folder) for path in ([paths] if isinstance(paths, str) else paths)]
    return {
        "tool": tool,
        "input": args,
        "reads": paths if tool == "read_file" else [],
        "writes": [] if tool == "read_file" else paths,
        # What a subagent did in the end can be anything.
        "harmless": tool in HARMLESS and not (is_over and tool == "delegate_task"),
    }


def full(path, folder):
    """The agent may have gone to another folder, so this only says what it can see."""
    path = os.path.expanduser(str(path))
    joined = os.path.normpath(os.path.join(folder, path))
    return joined if os.path.exists(joined) else path


def folder():
    try:
        from agent.runtime_cwd import resolve_agent_cwd

        return str(resolve_agent_cwd())
    except Exception:
        return os.getcwd()


def of_session(name):
    try:
        from gateway.session_context import get_session_env

        return get_session_env(f"HERMES_SESSION_{name}")
    except Exception:
        return os.environ.get(f"HERMES_SESSION_{name}", "")


def was_cut(talk, summary):
    is_new = summary not in (None, talk.summary)
    if is_new:
        talk.summary = summary
    return is_new


def last_summary(history):
    for message in reversed(history or []):
        if isinstance(message, dict) and message.get("_compressed_summary"):
            return hash(words(message.get("content")))
    return None


def words(content):
    """The text of a message, which can have pictures in it."""
    if isinstance(content, list):
        return "\n".join(part["text"] for part in content if isinstance(part, dict) and part.get("text"))
    return content if isinstance(content, str) else ""


def parsed(result):
    if isinstance(result, str) and result.lstrip().startswith("{"):
        try:
            return json.loads(result)
        except ValueError:
            pass
    return result


def context(told):
    return {"context": "\n\n".join(told)} if any(told) else None


def register(ctx):
    memory = Memory(
        ctx.get_config("program") or os.environ.get("ALWAYSMEM") or "alwaysmem",
        ctx.get_config("project"),
        ctx.get_config("people"),
    )
    try:
        tools = memory.tools()
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        log.warning("alwaysmem: Hermes starts without its memory, because the program doesn't run: %s", error)
        return
    # Hermes puts a long text into a file, and it looks at each hook on its own. So these two are apart.
    ctx.register_hook("pre_llm_call", memory.wake)
    ctx.register_hook("pre_llm_call", memory.message)
    ctx.register_hook("pre_api_request", memory.look_for_cut)
    ctx.register_hook("pre_tool_call", memory.before)
    ctx.register_hook("post_tool_call", memory.after)
    ctx.register_hook("transform_tool_result", memory.tell)
    ctx.register_hook("post_llm_call", memory.end)
    for tool in tools:
        name = tool["name"]
        ctx.register_tool(
            name=PREFIX + name,
            toolset="alwaysmem",
            schema={
                "name": PREFIX + name,
                "description": tool["description"],
                "parameters": tool["input_schema"],
            },
            handler=lambda args, name=name, **more: memory.tool(name, args, **more),
        )
