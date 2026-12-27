"""Tries the plugin inside a real Hermes. A script takes the place of the model, so this needs no account:

    ALWAYSMEM=path/to/alwaysmem PYTHONPATH=path/to/hermes-agent path/to/python/of/hermes test_in_hermes.py
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROGRAM = shutil.which(os.environ.get("ALWAYSMEM", "alwaysmem"))


class Model(BaseHTTPRequestHandler):
    """Speaks the chat API of OpenAI, and says what stands in the script."""

    script = []
    seen = []
    # Hermes starts these in the background, so they come at any time.
    reviews = []
    helpers = []
    tokens = 1_000
    seconds = 0

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if not request.get("tools"):
            turn = "SUMMARY: they pushed the code."
        elif str(last(request, "user")).startswith("Review the conversation"):
            turn = "Nothing to save."
            self.reviews.append(request)
        elif "Count the ships" in str(last(request, "user")):
            turn = "There are three."
            self.helpers.append(request)
        else:
            self.seen.append(request)
            time.sleep(self.seconds)
            turn = self.script.pop(0)
        if isinstance(turn, str):
            message, reason = {"role": "assistant", "content": turn}, "stop"
        else:
            calls = [
                {"index": place, "id": f"call_{len(self.seen)}_{place}", "type": "function",
                 "function": {"name": name, "arguments": json.dumps(arguments)}}
                for place, (name, arguments) in enumerate(turn)
            ]
            message, reason = {"role": "assistant", "content": None, "tool_calls": calls}, "tool_calls"
        usage = {"prompt_tokens": self.tokens, "completion_tokens": 9, "total_tokens": self.tokens + 9}
        answer = {"id": "1", "created": 1, "model": "stand-in", "usage": usage}
        choice = {"index": 0, "finish_reason": reason}
        if request.get("stream"):
            answer |= {"object": "chat.completion.chunk", "choices": [choice | {"delta": message}]}
            kind, body = "text/event-stream", f"data: {json.dumps(answer)}\n\ndata: [DONE]\n\n"
        else:
            answer |= {"object": "chat.completion", "choices": [choice | {"message": message}]}
            kind, body = "application/json", json.dumps(answer)
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body.encode())))
        self.end_headers()
        self.wfile.write(body.encode())

    def do_GET(self):
        self.send_error(404)

    def log_message(self, *_):
        pass


def remember(**note):
    """Hermes shows the tools of plugins by name only, and the model reaches them through `tool_call`."""
    return [("tool_call", {"name": "alwaysmem_remember", "arguments": note})]


def last(request, role):
    return [message["content"] for message in request["messages"] if message["role"] == role][-1]


def history_of(word):
    command = [PROGRAM, "history", word, "--project", "bot"]
    return subprocess.run(command, capture_output=True, encoding="utf-8", check=True).stdout


def wait_for(check):
    until = time.time() + 10
    while not check():
        assert time.time() < until, "Hermes didn't do it, so this shows nothing"
        time.sleep(0.1)


def main(folder):
    home = folder / "hermes"
    (home / "plugins").mkdir(parents=True)
    shutil.copytree(HERE / "alwaysmem", home / "plugins/alwaysmem", ignore=shutil.ignore_patterns("__pycache__"))
    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}/v1"
    settings = {"program": PROGRAM, "project": "bot"}
    config = {
        "model": {"default": "stand-in", "provider": "custom", "base_url": url, "context_length": 64_000},
        "memory": {"nudge_interval": 1},
        "plugins": {"enabled": ["alwaysmem"], "entries": {"alwaysmem": {"settings": settings}}},
    }
    (home / "config.yaml").write_text(json.dumps(config))
    os.environ |= {"HOME": str(folder), "HERMES_HOME": str(home), "ALWAYSMEM_DIR": str(folder / "memory"),
                   "ALWAYSMEM_HIDE_ONE_IN": "0", "HERMES_YOLO_MODE": "1"}
    os.chdir(folder)

    from hermes_cli.plugins import discover_plugins, get_plugin_manager
    from run_agent import AIAgent

    discover_plugins()
    hooks = get_plugin_manager()._hooks
    assert len(hooks["pre_llm_call"]) == 2, "Hermes didn't load the plugin"

    def agent(session, **more):
        return AIAgent(base_url=url, api_key="none", provider="custom", model="stand-in", quiet_mode=True,
                       session_id=session, **{"platform": "cli"} | more)

    def turn(agent, text, *script, history=None):
        Model.script[:], start = script, len(Model.seen)
        result = agent.run_conversation(text, conversation_history=history)
        assert not Model.script, f"the model was not asked for {Model.script}"
        return Model.seen[start:], result

    push = [("terminal", {"command": "git push"})]
    rule = remember(text="Run the tests first", kind="constraint", when="git push")
    first = agent("first")
    # Steps that come within a second of the stop are taken for calls that were made together with it.
    Model.seconds = 1.1
    seen, result = turn(first, "Publish it", rule, push, push, "Published")
    assert "n-1" in last(seen[1], "tool"), last(seen[1], "tool")
    assert "Run the tests first" in last(seen[2], "tool"), last(seen[2], "tool")
    assert "not a git repository" in last(seen[3], "tool"), last(seen[3], "tool")
    Model.seconds = 0
    print("ok: a note through the tool, and a rule that stopped the step once")

    (folder / "try.sh").write_text("echo $1; echo 'ValueError: no such port 5433'; exit 1")
    failing = [[("terminal", {"command": f"sh try.sh {word}"})] for word in "abc"]
    seen, result = turn(first, "Try the port", *failing, "It is closed", history=result["messages"])
    told = last(seen[3], "tool")
    assert "alwaysmem" in told, told
    print("ok: a hint below the result of a tool")

    code = "from hermes_tools import terminal\nprint(terminal('sh try.sh from-a-script')['exit_code'])"
    script = [("execute_code", {"code": code})]
    seen, result = turn(first, "And from a script?", script, "Closed", history=result["messages"])
    assert json.loads(last(seen[1], "tool").split("\n\n")[0])["output"].strip() == "1", last(seen[1], "tool")
    assert "from-a-script" in history_of("terminal from-a-script"), history_of("script")
    print("ok: the steps of a script that the agent wrote")

    seen, _ = turn(agent("second"), "Where were we?", "At the port")
    told = last(seen[0], "user")
    assert told.startswith("Where were we?") and "Run the tests first" in told, told
    print("ok: the packet in a new session")

    seen, _ = turn(agent("third", platform="telegram", user_id="1"), "Hi",
                   remember(text="The surprise party is on Friday", share=False), "Fine")
    for session, user, knows in [("fourth", "1", True), ("fifth", "2", False)]:
        seen, _ = turn(agent(session, platform="telegram", user_id=user), "The surprise party?", "Well")
        assert ("Friday" in last(seen[0], "user")) == knows, last(seen[0], "user")
    print("ok: nobody hears what somebody else said")

    turn(agent("sixth"), "Get help", [("delegate_task", {"goal": "Count the ships"})], "It is under way")
    wait_for(lambda: "There are three" in history_of("three"))
    told = last(Model.helpers[0], "user")
    assert "Run the tests first" in told, told
    assert " message  Count" not in history_of("ships"), history_of("ships")
    print("ok: a small packet for an agent that it starts")

    long = "word " * 2_000
    history = result["messages"]
    for number in range(8):
        history += [{"role": role, "content": f"{number} {long}"} for role in ("user", "assistant")]
    Model.tokens = 60_000
    steps = [[("terminal", {"command": f"echo {word}"})] for word in ("one", "two")]
    seen, _ = turn(first, "Go on", *steps, "Done", history=history)
    assert len(seen[1]["messages"]) < len(seen[0]["messages"]), "Hermes didn't cut the context, so this shows nothing"
    told = last(seen[-1], "tool")
    assert "Run the tests first" in told, told
    print("ok: the packet after the context was cut")

    wait_for(lambda: Model.reviews)
    assert "Review the conversation" not in history_of("review"), history_of("review")
    print("ok: nothing in the memory from the reviews that Hermes makes of its own work")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
        main(Path(folder).resolve())
    sys.stdout.flush()
    os._exit(0)  # Hermes still has threads that want to write into the folder.
