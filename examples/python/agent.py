"""A whole agent with a shell and a memory. It works with any server that speaks the OpenAI chat API.

    export BASE_URL=http://localhost:11434/v1 MODEL=your-model
    python3 agent.py "Fix the failing test"

It asks before each command. Start it again after a crash, and it knows where it stood.
"""

import json
import os
import subprocess
import sys
import urllib.request

from alwaysmem import Memory

SHELL = {
    "name": "shell",
    "description": "Run a command. Give a `key` if it changes something outside that must not happen twice.",
    "input_schema": {
        "type": "object",
        "properties": {"command": {"type": "string"}, "key": {"type": "string"}},
        "required": ["command"],
    },
}


def ask_model(messages, tools):
    functions = [
        {
            "type": "function",
            "function": {"name": t["name"], "description": t["description"], "parameters": t["input_schema"]},
        }
        for t in tools
    ]
    request = urllib.request.Request(
        os.environ["BASE_URL"].rstrip("/") + "/chat/completions",
        json.dumps({"model": os.environ["MODEL"], "messages": messages, "tools": functions}).encode(),
        {"Content-Type": "application/json", "Authorization": "Bearer " + os.environ.get("API_KEY", "none")},
    )
    with urllib.request.urlopen(request) as response:
        return json.load(response)["choices"][0]["message"]


def allowed(command):
    return input(f"Run `{command}`? [y/N] ").strip().lower() == "y"


def shell(memory, arguments, may_run):
    command, key = arguments["command"], arguments.get("key")
    step = memory.before("shell", command, key=key)
    if not step.allow:
        return step.reason
    if may_run(command):
        result = subprocess.run(command, shell=True, capture_output=True, text=True)
        output, ok = f"{result.stdout}{result.stderr}\nexit code {result.returncode}", result.returncode == 0
    else:
        output, ok = "the user said no, so it didn't run", False
    step = memory.after("shell", command, output, ok, key=key)
    return f"{output}\n{step.context}"


def run(text, memory, model=ask_model, may_run=allowed):
    messages = [
        {"role": "system", "content": "You are a careful assistant.\n\n" + memory.wake()},
        {"role": "user", "content": text + "\n\n" + memory.message(text)},
    ]
    tools = [SHELL, *memory.tools()]
    while True:
        answer = model(messages, tools)
        messages.append(answer)
        calls = answer.get("tool_calls") or []
        for call in calls:
            name, arguments = call["function"]["name"], json.loads(call["function"]["arguments"])
            if name == "shell":
                result = shell(memory, arguments, may_run)
            else:
                result = json.dumps(memory.tool(name, **arguments), ensure_ascii=False)
            messages.append({"role": "tool", "tool_call_id": call["id"], "content": result})
        if not calls:
            memory.end(answer["content"])
            return answer["content"]


if __name__ == "__main__":
    print(run(" ".join(sys.argv[1:]), Memory(project=os.getcwd())))
