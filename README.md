# openmemory

**Tell one AI agent. The next one knows.**

A small program you run on your own machine. It keeps what you told, decided or changed with one agent as short dated lines and puts them in front of the next one. You read, correct, undo and erase every line on a web page.

It is for people who use more than one agent, such as Claude Code and Codex, and are tired of saying things twice.

It is not a notebook, a document store, a record of your sessions, an index of your code or a task list. It runs no model, asks you to file nothing and sends nothing out.

## Start

1. Paste this into a terminal on macOS or Linux:

   ```
   curl -fsSL https://raw.githubusercontent.com/minocorp/openmemory/main/install.sh | sh
   ```

   It installs one program to `~/.local/bin`, runs it as a login service, connects the agents it finds and opens the page. No Docker, account, key or domain.

2. If you use Codex, run `/hooks` in it and trust the two openmemory hooks.
3. Tell one agent: `Remember that I send invoices on the last Friday of the month.`
4. Ask another: `When do I send invoices?`

Run the same command again to update. Installed an agent later? Run `~/.local/bin/openmemory setup`.

## Agents

| Agent | What setup adds | When a session starts |
|---|---|---|
| Claude Code | a plugin: the server, two hooks, approval of its three tools | the memory is already there |
| Codex | the server in `config.toml`, two hooks in `hooks.json` | the memory is already there, once the hooks are trusted |
| Cursor, Cline | the server in their MCP file | the agent looks it up |
| Gemini CLI, Antigravity, OpenCode, GitHub Copilot, Devin, Zed | the server in their MCP file, two marked lines in their rules file | the agent looks it up |

Each agent on each machine gets a token of its own, and you can disconnect each on the Access page. A file that setup changes is kept beside it as it was, ending in `.before-openmemory`. Claude Code's own memory setting is not touched.

## What it keeps

![The home page: what changed since your last visit, and what is known](docs/home.png)

One line says one thing about one subject, with who said it, to which agent and when. It holds until another line ends it, you undo it, or you ask to forget it. A changed price keeps the old one as history, marked old.

Lines under `me` are how you want things done, and only you see them. Passwords, keys, card numbers and resident numbers are refused.

## Another machine, chat apps, other people

All three need the memory to be reachable at an HTTPS address. Put a reverse proxy in front of port 6366, or use Tailscale (`tailscale serve --bg 6366` for your own machines, `tailscale funnel --bg 6366` for chat apps), then write the address into `~/.openmemory/openmemory.env` and run `~/.local/bin/openmemory setup`:

```
OPENMEMORY_PUBLIC_URL=https://memory.example.com
```

- **Another machine.** On the page under Access, "Add a machine" gives one command to paste there. It connects that machine's agents and installs no program. To take them away again, make a new command and end it with `sh -s -- --remove`.
- **Claude, ChatGPT and other chat apps.** Add `https://memory.example.com/mcp` as a connector and approve it in the browser.
- **Other people.** Invite them from the page. Each signs in with a passkey. Everything except `me` is shared, with names, and a connection can be limited to the subjects you tick. Whoever runs the server can read its files, and so also what the others keep under `me`.

## Where your memory is

In one SQLite file, `~/.openmemory/memory.db`. A copy a day is kept for 14 days in `~/.openmemory/copies`. To have copies elsewhere as well, set `OPENMEMORY_COPIES` to a folder or `s3://bucket/prefix`; `~/.local/bin/openmemory restore` brings the newest back. Details are in [operations](docs/operations.md).

## Leave

```
~/.local/bin/openmemory remove
```

It takes the service and every agent's entry away and leaves your memory where it is. The page can download everything first.

## Compared with a folder of notes

If all your agents run on one machine and read files, a folder of Markdown gets close: in our tests with two Claude models it gave about as many right answers. It used about three times the tokens to answer a question, it does not by itself reach a chat app, another machine or another person, and nobody can undo in it.

## License

[Apache-2.0](LICENSE)
