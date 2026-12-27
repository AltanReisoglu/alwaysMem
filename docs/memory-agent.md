# The memory agent

[← README](../README.md) · [Türkçe](tr/bellek-ajani.md)

The [hints](jobs-and-rules.md#when-the-agent-is-stuck) count and compare, and don't understand what they read. The memory agent reads the trail of the main agent with a model: it notes the decision or rule that nobody wrote down and where the task stands, and brings up something that is about to be forgotten. The main agent doesn't wait for it. **It is off by default**, because it costs money and sends your agent's steps to a model:

```sh
alwaysmem watch on --daily 0.25   # at most $0.25 a day
alwaysmem watch check             # do the models answer, and what does a question cost
alwaysmem watch status            # what it has spent today
alwaysmem watch log               # what it looked at, what it wrote, what was turned down
alwaysmem watch off               # what it wrote stays
```

- **Account:** the ready-made setting uses your Claude Code subscription (`claude -p`), and the dollars are what that share of your quota would cost at API prices. The model is really a command in `watcher.json`: any program will do that takes the question on standard input and gives back JSON, such as a script that calls `ollama`.
- **When it looks:** not at every step. It looks at the end of a turn, after an error, at a new message, before a job with a key and before a compaction. A cheap model writes the notes and sorts out what matters, and the expensive one only writes the sentence that reminds the agent.
- **At the limit** it goes quiet, and the rest keeps working. The steps it didn't read are read the next day, from where it stopped. To have it read what came before it was turned on as well, use `watch on --past`.
- **What it may do:** only add. It can't delete, correct or run commands. Code checks the source of every note, and the numbers, paths and dates in it: a note with a number that is in none of the steps isn't written.
- **It makes mistakes.** We read 16 of its reminders, and 13 were to the point. Every note shows who it is from.

## Try your own model

`alwaysmem exam <folder>` has a model take notes on recorded runs, and tests them with questions. `alwaysmem replay <file> --watch` shows what the memory agent would say in a recorded run. Both cost money, and `--most` sets the limit.

## What happened so far

While the memory agent is on, every ten steps leave one line: who wanted what, what was done, and how it ended. As the lines pile up, ten become one, so that even a life of many months fits on a page.

```sh
alwaysmem life         # from the oldest to the latest, the further back, the coarser
alwaysmem life k-105   # the lines or steps behind this line
```

If a step is erased, the line that tells of it is erased too, and written again from the steps that are left.
