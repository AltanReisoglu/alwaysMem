<p align="center">
  <img src="docs/images/banner.png" width="100%" alt="The name alwaysMem, tied from a single cord. Colourful cords with knots in them hang from it.">
</p>

<h1 align="center">alwaysMem</h1>

<p align="center">
  <b>Permanent memory for AI agents that never shut down.</b><br>
  Even after a crash, your agent knows where it was, what it promised, and which jobs are done.
</p>

<p align="center">
  <a href="https://rustup.rs"><img alt="Rust 1.89 or later" src="docs/images/rust.svg"></a>
  <img alt="Tried on Linux" src="docs/images/platform.svg">
  <a href="LICENSE"><img alt="MIT license" src="docs/images/license.svg"></a>
  <a href="#status"><img alt="In development" src="docs/images/status.svg"></a>
</p>

<p align="center">English · <a href="README.tr.md">Türkçe</a></p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#does-it-help">Results</a> ·
  <a href="#documentation">Documentation</a>
</p>

---

**It plugs into any agent:** Claude Code, Hermes, agents that speak MCP, and the 50-line agent you wrote yourself. JSON goes in, JSON comes out.

It is a single program, written in Rust, that runs on your computer and needs no account. Unless you turn on the [memory agent](docs/memory-agent.md), it never goes online and never calls a model.

## When an agent dies in the middle of a job

The agent died while it was sending the monthly report. This is what it gets when it starts again, shortened:

```text
## What you owe
- UNKNOWN: ./send-report.sh. It began and has no known result (2026-12-27 21:43,
  key `report/2026-12`). Find out whether it happened, and then finish the key as done
  or not_done. Don't just repeat it.
- y-1 promise: tell Alice when the payment page is done (for Alice), due 2026-12-28T06:00:00Z

## Where the work stands
g-1 Goal: Redo the payment page
Next: fix the refund test
Tried and failed: running the test on port 5432, because there is no database on that port
```

If it tries to send the report again anyway, it is stopped. And a report that went out doesn't go out twice:

```console
$ alwaysmem once report/2026-12 -- ./send-report.sh
alwaysmem: "report/2026-12" began at 2026-12-27 21:43 and nobody knows what came of it. …

$ alwaysmem job report/2026-12 not-done      # we looked, and it never went out
"report/2026-12" is not_done

$ alwaysmem once report/2026-12 -- ./send-report.sh
Report sent

$ alwaysmem once report/2026-12 -- ./send-report.sh
alwaysmem: "report/2026-12" was done already, at 2026-12-27 21:43
```

## What it does

**So that an agent can stay on for good**
- [No job is done twice](docs/jobs-and-rules.md#no-job-is-done-twice): mails, payments and pull requests are on disk before they begin.
- [Promises and schedules are kept](docs/jobs-and-rules.md#what-is-due): it says whether something is due, without running a model.
- [People are kept apart](docs/people.md): what one person says isn't told to another.

**So that it doesn't lose its way in long work**
- **Where the task stands:** the goal, the next step and what didn't work are still there after a compaction.
- [It speaks up when the agent is stuck](docs/jobs-and-rules.md#when-the-agent-is-stuck), such as when it runs into the same error again and again.
- [It repeats your rules at the right moment](docs/jobs-and-rules.md#your-rules): "run the tests first" comes up right at `git push`.
- [It knows why things are the way they are](docs/notes.md#why-is-it-like-this): every decision is linked to its reason and its source.

**With a second agent that follows its trail**
- The [memory agent](docs/memory-agent.md) reads the steps of the main agent, notes what it forgot to write down, and brings up what it is about to forget. It is off by default, and you set how much it may spend a day.
- [It marks what comes from outside](docs/notes.md#what-comes-from-outside): something that only a web page or a mail says can't become a rule.

**Next: self-improvement (RSI)**
- The agent will draw lessons from its mistakes, but a lesson will only be used once tests show that it helps. The design is [in the architecture](mimari.md#rsi-kendini-geliştirme) (in Turkish). There is no code for it yet.

## Quick start

**1. Install it.** You need [Rust](https://rustup.rs) 1.89 or later and a C compiler.

```sh
cargo install --locked --git https://github.com/AltanReisoglu/alwaysMem alwaysmem
```

**2. Try it.**

```console
$ alwaysmem add "The test database is on port 5433"
saved as n-1

$ echo '{"text": "which port was the database on?"}' | alwaysmem agent message
{"allow":true,"context":"Notes from memory … [n-1] 2026-12-27 The test database is on port 5433", …}
```

**3. Connect your agent.**

| Your agent | How |
|---|---|
| Claude Code | `claude mcp add --scope user alwaysmem -- ~/.cargo/bin/alwaysmem serve` and the [hooks](docs/connecting.md#claude-code) |
| One you wrote in Python | Copy [alwaysmem.py](examples/python/alwaysmem.py) next to it |
| In another language, or in a container | [HTTP](docs/connecting.md#http) or `alwaysmem agent` |
| Hermes | [A ready-made plugin](docs/connecting.md#hermes) |
| Any other that speaks MCP | Add `alwaysmem serve` as a [stdio server](docs/connecting.md#other-agents-that-speak-mcp) |

In Python, this is all of it:

```python
from alwaysmem import Memory

memory = Memory(project="my-bot")
context = memory.wake()                       # add this to the system prompt
context = memory.message("Send the report")   # and this to the user's message

step = memory.before("send_mail", {"to": "alice"}, key="report/2026-12")
if step.allow:                                # False if the report went out before
    send_mail("alice")                        # your own tool
    memory.after("send_mail", {"to": "alice"}, output="sent", ok=True, key="report/2026-12")

memory.end("Sent")
```

A whole agent with a shell: [agent.py](examples/python/agent.py).

## How it works

Every agent's life has the same five moments: `wake`, `message`, `before`, `after` and `end`. The agent reports them, and alwaysMem answers with a short text when there is something to say.

```mermaid
flowchart LR
    agent["Your agent"] -->|"five moments"| log[("Event log<br/>append-only")]
    log --> memory["Notes, tasks,<br/>promises, links"]
    log --> hints["Hints<br/>count and compare"]
    log -.->|"if you turn it on"| watcher["Memory agent<br/>reads the trail with a model"]
    watcher -.->|"writes notes"| memory
    memory --> choice["What should be<br/>said right now?"]
    hints --> choice
    watcher -.-> choice
    choice -->|"a short text"| agent
```

- **The log is what counts.** Search and links are made from it. If that view breaks or is deleted, it is built again from the log.
- **Every note has a source:** the step it came from, and who wrote it.
- **Deleting really deletes.** `alwaysmem erase` destroys a text in the log and in all its copies.

The details, and the reasons for the decisions, are in [mimari.md](mimari.md) (in Turkish).

## Does it help

We gave Claude Code (Haiku) 8 tasks that each stretched over two sessions. The second session needed something that was said or learned in the first.

| | Solved | Steps | Cost |
|---|---|---|---|
| No memory | 2 / 8 | 23 | $0.013 |
| No memory, two more tries after a failure | 3 / 8 | 65 | $0.033 |
| Searching the raw record by itself | 4 / 8 | 26 | $0.016 |
| **alwaysMem, without a model** | **6 / 8** | 21 | $0.014 |
| **alwaysMem, with the memory agent** | **7 / 8** | 19 | $0.020 |

**These numbers are small.** We wrote the tasks ourselves, picked them because they need memory, and ran each one once.

**There is a rival we haven't beaten yet:** in rehearsals that play the assistant of a shop with two owners, an agent that keeps its own file of notes passed 7 of 7 checks in the last one, and the agent with alwaysMem passed 4. Most of the loss comes from keeping people apart. All the results, the bad ones too, are [in the architecture](mimari.md#2-aşamanın-ölçümleri) (in Turkish).

## Status

- **Ready:** the event log, tasks, promises, protection against doing a job twice, hints, the memory agent, questions to the graph, several people, and the connections to Claude Code, Hermes, MCP and HTTP.
- **Next:** a 7-day trial with a real agent, and then [lessons and self-improvement](mimari.md#yapım-sırası) (in Turkish).

Limits you should know:

- It has only been tried on Linux.
- The search goes by words. It doesn't find a note that means the same in other words.
- Only your user can read the files, but they aren't encrypted.
- Keeping people apart is a filter, not a lock: an agent with a shell can read the files.

## Documentation

| Page | What is in it |
|---|---|
| [Connect your agent](docs/connecting.md) | The five moments, Python, HTTP, Claude Code, Hermes, MCP |
| [Jobs, promises and rules](docs/jobs-and-rules.md) | Protection against doing a job twice, schedules, hints, your rules, settings |
| [The memory agent](docs/memory-agent.md) | Turning it on, limiting it, seeing what it looked at, the life so far |
| [Notes](docs/notes.md) | Terminal commands, search, what comes from outside, questions to the graph |
| [Several people](docs/people.md) | Who hears what, groups, topics that are open to everybody |
| [Files and privacy](docs/files.md) | What is where, backups, deleting for real |
| [Architecture](mimari.md) (in Turkish) | The design, the decisions, the measurements, what gets built when |
| [Reading list](memories.md) (in Turkish) | What we read about memory for agents |

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo install --locked --path crates/cli    # installs your own changes
```

The tests write a lot to disk. On Linux, `TMPDIR=/dev/shm` makes them much faster.

- `crates/core` is the memory itself. `crates/cli` has the commands, MCP, HTTP and the translator for Claude Code. `connectors/hermes` is the Hermes plugin.
- [thirty_days.rs](crates/cli/tests/thirty_days.rs) is an agent that lives for 30 days on a fast clock and gets killed at random: no job may be done twice, and no promise may be dropped.
- [test_in_hermes.py](connectors/hermes/test_in_hermes.py) tries the plugin inside an installed Hermes, without an account.

## License

[MIT](LICENSE). You may use, change and share it, as long as you keep the copyright line and the license text.

<p align="center"><sub>
The picture is a <b>quipu</b>: the Inca kept their records in knotted cords. Here too, the main cord is the log that never ends, every cord that hangs from it is a session, and every knot is a step. It is drawn by <a href="docs/images/banner.html">banner.html</a>.
</sub></p>
