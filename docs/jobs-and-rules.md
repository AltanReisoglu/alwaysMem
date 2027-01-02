# Jobs, promises and rules

[← README](../README.md) · [Türkçe](tr/isler-ve-kurallar.md)

## No job is done twice

Give a key to jobs such as sending a mail or opening a pull request. The key is on disk before the job begins:

```sh
alwaysmem once report/2026-12 -- ./send-report.sh
```

- If the job is done, the command doesn't run again.
- If the agent died in the middle of it, the outcome is **unknown**. alwaysMem doesn't guess. It asks for somebody to find out whether it happened, and then for `alwaysmem job report/2026-12 done` or `not-done`.
- When the agent writes down what it owes, it can also name the command that does the job (`matches`, such as `gh pr create`). Then the job is recognized even if nobody gives its key. Commands that only look, such as `cat` and `grep`, don't count.
- If a command looks like the job but may not be it (it isn't due yet, another step did it, or its outcome is unknown), the step is stopped once and the agent is asked. The second time it goes through, and doesn't count as the job. That way the agent can run `./report.sh --status` to see whether it happened. The same job as one that is done doesn't go through.
- This protects jobs whose key was given. It can't stop what the agent does without saying so.

## What is due

When the agent makes a promise or takes on something with a schedule, it writes that down with the tool `owe`. alwaysMem doesn't wake the agent itself, but it says whether something is due, without running a model. You can put this into cron:

```sh
alwaysmem due && start-my-agent
```

If the agent talks with several people, `alwaysmem due --json` says in `belongs_to` whose each job is. Wake the agent with that `person`, or it won't see what the job is.

What you asked for and what the agent adds to it are kept apart. If you want a daily report and the agent decides to hold it back until Alice sends the figure, that goes into the field `added`. Later on it is told as the agent's own plan, which may change, and not as your wish.

An agent can keep a promise and then forget to close it. So if a step since then has most of the words of a promise that is due, that step is told next to it: "It may be done already, by this step". Words alone prove nothing, so the agent decides. What must never happen twice needs [a key](#no-job-is-done-twice).

## When the agent is stuck

alwaysMem watches the steps and adds a single hint when it is needed. It asks no model for that. The counts are on disk, so neither a restart nor a compaction loses them.

| Rule | When it speaks up |
|---|---|
| `same_step` | The same step failed in the same way for the second time, and no file changed in between |
| `same_error` | Different steps ended with the same error for the third time |
| `same_result` | The same step gave the same result for the third time, or a loop of a few steps went round three times |
| `never_worked` | The command always failed in earlier sessions |
| `no_progress` | There was neither new text nor a new write between three compactions |

```text
[alwaysmem] The same error has now come up 3 times: ValueError: no such port 5433. It was first seen in k-3. …
```

These only inform, and never stop a step. One comes at most every 10 steps, and the same hint only comes back once its count has doubled.

## Your rules

A rule that you tie to a step is told word for word right before that step:

```sh
alwaysmem add "Run the tests first" --kind constraint --when "git push"
```

- When the agent goes for `git push`, the step is **stopped once** and the rule is told. If the agent tries again, it goes through. This is no ban. The reason for stopping is that Claude Code shows the model what a hook adds only after the command has run.
- `[when: git push]` at the end of a line in `preferences.md` does the same.
- `--when` can be a piece of a command, the name of a tool, or a piece of a path. It has at least 5 characters.
- `--until 2027-01-10` is the last day of a rule such as "nothing goes live this week". After it the rule stops no step, and for three days the agent is told that it is over. This works for every [note](notes.md#what-only-holds-for-a-while).
- An agent can save rules too, and it may make more of your words than you said. So when it wakes up, your own message stands below each rule that an agent wrote, if there is room and whoever is listening may hear it.
- The rule is told again after the agent wakes up, or after 30 steps. If it was in the text that the agent got on waking, no step is stopped for the next 10 steps.
- Steps like it that begin within the same second are stopped too, because the agent hasn't read the reason yet.

## Notes that may be out of date

If a note rests on a file that was read, and the file has changed since, the note is shown with "look again". It isn't deleted.

## Do the hints help

One hint in five is hidden at random, and recorded as hidden. Your rules are never hidden. `alwaysmem hints` shows side by side whether the same error went on after hints that were told and hints that were hidden. `alwaysmem replay <file>` shows where it would have spoken up in a recorded run, and writes nothing to the memory.

| Variable | What it does |
|---|---|
| `ALWAYSMEM_SKIP_HINTS` | `all`, or the rules to turn off, with commas in between. Your own rules go by the name `constraint` |
| `ALWAYSMEM_HIDE_ONE_IN` | One hint in how many is hidden. `0` hides none |
