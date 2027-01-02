# An agent that talks with several people

[← README](../README.md) · [Türkçe](tr/kisiler.md)

Send `person` with every moment: a name or number that stays the same. What the agent learns while it talks with that person, the tasks it takes on and the promises it makes aren't told to others.

```sh
echo '{"person": "telegram:123", "text": "The party is on Friday"}' | alwaysmem agent message
```

- What is meant for everybody is shared explicitly: with `"share": true` in the tools and `--share` in the terminal. Everybody sees the whole text that was shared.
- When the agent writes a note while it talks with somebody, it has to say who may know. A note with `"share": false`, such as "Ayşe is looking for another job", isn't known to the agent while it talks with somebody else or works on its own.
- **Groups:** put the name of the group into `person`, and who wrote the message into `speaker`. What is said in a group is also heard by its members when they are alone with the agent. What somebody says in private never goes to the group.
- An agent that sends no `person` only hears what is for everybody. It also learns how many private jobs are due, without seeing what they are.
- In the terminal, you see everything. `--person` shows you what one person sees. Nothing private is written to the Markdown files for reading.
- Jobs with a key are common to all: a job that one person had done isn't done a second time when another asks for it.
- What the [memory agent](memory-agent.md) learns from a person stays with that person too. You can open topics to everybody in advance. Then what a person says "tell everybody" about is opened as well:

```sh
alwaysmem watch on --open "prices, opening hours" --open-from "telegram:123"
```

- `--open-from` says whose word holds for everybody. Without it, anybody's does, so a stranger could change the price too.
- A longer message is judged sentence by sentence. If only a part of it is open, the others hear that sentence in the words of the person, and nothing that a model made of it. "Don't tell anybody" closes the whole message, and so does a password.
- When somebody says "don't write to me between 17:00 and 18:00", everybody's agent hears of these times, but not why. This needs `--open` too.
- While the agent talks with one person, the history says that talks with others are never shown, whatever it looks for. So it doesn't doubt a shared note whose source it can't find, and nobody learns what somebody else has talked about.
- **This is a filter, not a lock.** An agent that can read files, which means any agent with a shell, can read all of it if it wants to.
