# openmemory

One memory for all your AI agents. What you tell one agent, the next one knows. For people who use more than one, and are tired of saying things twice.

Tell Claude Code:

> Remember that I send invoices on the last Friday of the month.

Then ask Codex:

> When do I send invoices?

It is one program that you run yourself, and one SQLite file. No account, API key, Docker or telemetry.

## Install

macOS or Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/minocorp/openmemory/main/install.sh | sh
```

[The script](install.sh) downloads a release from GitHub, checks it against the release's SHA-256 list and puts one program in `~/.local/bin`. It runs it as a login service, connects the agents it finds and opens its web page. In Codex, then run `/hooks` and trust the two openmemory hooks. Run the command again to update.

To take it out, run `~/.local/bin/openmemory remove`. Your memory stays on disk.

## What it keeps

Short dated lines, each with who said it, to which agent and when. Your agent writes them when you tell it something worth keeping, also without "Remember". A line holds until another ends it, you undo it, or you ask to forget it. A changed price keeps the old one as history.

On the web page you search, correct, undo and erase lines, import Markdown notes and download everything.

![The home page: what changed since your last visit, and what is known](docs/home.png)

It is not a notebook, a record of your sessions, an index of your code or a task list.

## Before you trust it

- **Your agent's provider sees what the agent reads**, like the rest of the conversation. openmemory runs no model. By default it sends your memory to no other server.
- **Agents can miss things.** In our tests about 1 line in 20 was not saved, mostly a rule said in passing.
- **The secret filter knows patterns, not meaning.** It refuses keys, card and resident numbers and what reads like a password or a door code. An unusual one can get through.
- **A saved line is not an order.** Agents are told to treat lines as information. Only what you said yourself about how to work counts as an instruction.
- **It uses context.** Under 900 tokens for tools and instructions, at most 950 more when a session starts. With hooks, each message also gets a few matching lines and a reminder.
- **Nothing is encrypted on disk.** A copy a day is kept for 14 days, so an erased line is gone from all of them after that.

## Why not a folder of Markdown files?

If all your agents run on one machine and read files, a folder may be enough. In our tests with two Claude models it gave about as many right answers, but used about three times the tokens to answer a question. It also does not by itself reach a chat app, another machine or another person.

## Agents

| Agent | What setup adds | Memory |
|---|---|---|
| Claude Code | a plugin: server, hooks, approval of its three tools | there when a session starts |
| Codex | server and two hooks, tools approved | the same, once the hooks are trusted |
| Cursor, Cline | the server in their MCP file | the agent looks it up |
| Gemini CLI, Antigravity, OpenCode, GitHub Copilot, Devin, Zed | the server, two marked lines in their rules file | the agent looks it up |

The tools save, look up and forget. A forgotten line can be restored for 30 days. Agents are told to use this memory instead of their own. A settings file that setup edits is first copied, ending `.before-openmemory`, and `remove` puts it back. OpenCode without rules of its own reads Claude Code's and then gets no lines. Added an agent later? Run `~/.local/bin/openmemory setup`.

## Other machines, chat apps, other people

All three need an HTTPS address. Put a reverse proxy in front of port 6366, or use Tailscale (`tailscale serve --bg 6366` for your devices, `funnel`, which is public, for chat apps). Write `OPENMEMORY_PUBLIC_URL=https://...` into `~/.openmemory/openmemory.env` and run setup again.

- **Another machine.** The page gives one command to paste there. No program stays on it.
- **Chat apps.** Add `https://your-address/mcp` as a connector in Claude or ChatGPT. Their sign-in is tested by imitation, not yet with the real apps.
- **Other people.** Invite them. They see everything except lines under `me`: how you want things done, and private things. Whoever runs the server can read those too.

Servers, copies, restore and settings: [operations](docs/operations.md). License: [Apache-2.0](LICENSE).
