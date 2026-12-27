# Files and privacy

[← README](../README.md) · [Türkçe](tr/dosyalar.md)

## What is where

Everything is in the folder `~/.local/share/alwaysmem`. `ALWAYSMEM_DIR` changes the place.

| Path | What it is |
|---|---|
| `events/`, `content/` | The record itself. This is what you back up |
| `view.sqlite` | The view for search and links. If it is deleted, it is built again from the record |
| `gorunum/<project>/` | Markdown for you to read. Changes made here have no effect |
| `watcher.json`, `http.key` | The setting of the memory agent, and the key for HTTP |
| `preferences.md` | Your rules. Only you write here. They go to the agent word for word each time it wakes up, and those with `[when: …]` before their step as well |

## Privacy and deleting

- Only your user can read the files, but they aren't encrypted. Every text that is given to the agent goes to the model you use. If you turn on the memory agent, the steps go to its model too.
- With the hooks on, the agent's messages, commands and their output are recorded. Passwords, keys and tokens of a known form are taken out before anything is written to disk. There is no guarantee that every secret is caught.
- `forget` hides a note. The command that really destroys a text is `erase`. It first shows what it will delete, and then deletes the copies too:

```sh
alwaysmem erase n-4
alwaysmem erase --matching "555 0142"
alwaysmem erase --forgotten
```

`erase` only cleans the folder of alwaysMem. It can't reach the agent's own conversation files, backups, or text that was sent to a model before.
