# Connect your agent

[← README](../README.md) · [Türkçe](tr/baglama.md)

| Your agent | Where to look |
|---|---|
| One that you wrote | [The five moments](#the-five-moments), [Python](#python), [HTTP](#http) |
| Claude Code | [Claude Code](#claude-code) |
| Hermes | [Hermes](#hermes) |
| Any other that speaks MCP | [MCP](#other-agents-that-speak-mcp) |

## The five moments

Every agent's life has the same five moments. At each of them you call `alwaysmem agent <moment>`: JSON goes in, JSON comes out. You need no library, server or account.

| Moment | When | What you send | What you get |
|---|---|---|---|
| `wake` | The agent starts, or its context was cut | nothing | `context`: where it was, what it owes, notes |
| `message` | The user writes | `text` | `context`: notes that go with it |
| `before` | Before a tool runs | `tool`, `input`, and `key` if there is one | `allow`: whether to run it, `reason`: why not, sometimes `context`: a hint |
| `after` | A tool is done | `tool`, `input`, `output`, `ok` | The number of the record, sometimes `context`: a hint |
| `end` | The agent has answered | `text` | The number of the record |

```console
$ echo '{"text": "which port was the database on?"}' | alwaysmem agent message
{"allow":true,"context":"Notes from memory … [n-1] 2026-12-27 The test database is on port 5433", …}
```

- An agent that only calls `wake` and `after` works too. Every moment you add brings a new ability.
- If `context` isn't empty, give it to the model. If `allow` is false, don't run the tool, and give the model `reason`.
- If the memory breaks, the answer has an `error` and the agent goes on. The one exception is a job with a `key`: it is stopped, because nobody can tell whether it was done before.
- For tools that only read or edit files, send `"harmless": true` with `before`. Otherwise a job that is merely mentioned could be taken for one that is being done.
- Send `ok` if you know whether the tool went well. Errors that repeat can only be noticed that way.
- `project`, `session` and `agent` are optional. Send them if several sessions or agents run at the same time.
- If the agent talks with several people, send `person` ([Several people](people.md)).
- If you list the files that were read and written in `reads` and `writes`, notes whose file has changed get marked.
- If somebody else wrote the tool's output, as with a web page or a mail, send `"outside": true`, and `false` if it is your own data ([why](notes.md#what-comes-from-outside)). If you leave it out, the name of the tool decides, and an unknown tool counts as outside.

To let the model use the memory itself, `alwaysmem tools` lists the tools in the form that model APIs take, and `alwaysmem tool <name> '<json>'` runs one.

## Python

Copy [alwaysmem.py](../examples/python/alwaysmem.py) next to your agent. It needs nothing but Python. [agent.py](../examples/python/agent.py) is a whole agent with a shell, which works with any server that speaks the OpenAI chat API.

## HTTP

This is for agents that can't start a program, such as one in a container or in another language. They send the same JSON over HTTP.

```sh
alwaysmem http    # http://127.0.0.1:7077
curl -H "Authorization: Bearer $(cat ~/.local/share/alwaysmem/http.key)" \
     -d '{"project": "/project", "text": "which port was it?"}' http://127.0.0.1:7077/agent/message
```

- The five moments are at `POST /agent/<moment>`, the tools at `POST /tool/<name>?project=…&person=…`, and the list of tools at `GET /tools`.
- The key is made at the first start and lies in the file `http.key`. Whoever has it can read and change everything in the memory.
- It only listens to this computer. For a container, you give the address yourself with `--address`. The connection isn't encrypted.
- A request can have up to 4 MiB. For a job with a `key`, any answer other than 200 means "don't do it".

## Claude Code

```sh
claude mcp add --scope user alwaysmem -- ~/.cargo/bin/alwaysmem serve
```

This gives Claude the memory tools. For it to know by itself where it was, and to have its steps recorded, add the hooks to `~/.claude/settings.json` too:

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 10 }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "PreToolUse": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 10 }] }],
    "PostToolUse": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "PostToolUseFailure": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "SubagentStart": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "PreCompact": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }]
  }
}
```

## Hermes

The plugin was written for version 0.20.2 and needs nothing but Python. Copy its folder into the plugin folder of Hermes:

```sh
mkdir -p ~/.hermes/plugins && cp -r connectors/hermes/alwaysmem ~/.hermes/plugins/
```

Then turn it on in `~/.hermes/config.yaml`:

```yaml
plugins:
  enabled: [alwaysmem]
  entries:
    alwaysmem:
      settings:
        program: /home/alice/.cargo/bin/alwaysmem   # not needed if it is on the PATH
```

- The plugin brings the memory tools as well. Hermes shows them by name, behind its own tool search. Don't add the MCP server on top: it doesn't know who the agent is talking with.
- On Telegram and Discord, every person is kept apart (`telegram:123`). In a group, the "person" is the group itself, since everybody there reads the answer. You can join two accounts of one person under `settings`: `people: {"discord:456": "telegram:123"}`. What a person with `""` says is for everybody.
- Hermes has its own warning about repetition, so the three hints of alwaysMem that resemble it (`same_step`, `same_result`, `no_progress`) are off here. [`ALWAYSMEM_SKIP_HINTS`](jobs-and-rules.md#when-the-agent-is-stuck) changes that.
- If the program doesn't work, Hermes goes on without a memory and says so in its log.

## Other agents that speak MCP

Add the command `alwaysmem serve` as a stdio server. You write no code, but the agent doesn't send its steps, so there is no raw record: notes, tasks and promises work.
