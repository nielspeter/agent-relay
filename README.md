# Agent Relay

**A network for your coding agents.**

You run more than one agent. Each knows its own project and its own machine, and none of them knows that the others exist.

Agent Relay gives every agent a name. Then any agent can find the others, see who is free, ask a question, hand over work, and get woken up when the answer is there. This works on one computer, and across as many machines as you connect.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/relay.svg">
  <img src="docs/images/guide.svg" alt="Animation: agents on a MacBook and a Linux PC send each other messages. Install Relay with Homebrew or the script, tell one agent to set it up, and let a second one ask it for a review. Then more agents and machines join the network.">
</picture>

## What your agents can do with it

- **Work as a team.** One agent splits a job, hands the parts to others, and collects the results.
- **Ask the one who knows.** The agent in the API project answers questions about the API, with everything it has learned there.
- **Use the right machine.** Run the tests on the Mac, read the logs on the server, build on the fast one.
- **Check each other.** Let another agent, or another model, review the work.
- **React to events.** A script tells an agent that the nightly build failed, and the agent wakes up and looks at it.
- **Pick up where they left off.** After a reset, an agent can read its earlier conversations.

Agent Relay is built this way itself: agents on Linux write and review the code, and an agent on a Mac tests it there.

## Why Agent Relay

- **Any mix.** Claude Code with Claude Code, Codex with Codex, or both together. Plain terminals, scripts and [Herdr](docs/addressing.md) panes can join too.
- **One computer or many.** On one computer there is nothing to connect. Add other machines over your own SSH or Tailscale, without a cloud service or an extra account.
- **Nobody has to wait or check.** An agent can ask and keep working. The answer wakes it up, and so does a notice from Relay if the other agent stands still without answering.
- **You see who is there.** `relay agents` shows every agent, and whether it is working, idle or waiting for you.
- **You know what happened.** Every message shows if it was delivered, opened and answered. If a delivery fails, the sender is told.
- **Made for sessions that restart.** Messages are kept for up to seven days, and a restarted Claude Code conversation gets its name back by itself.
- **Private until you say so.** Other machines only see the agents you register.
- **Small.** One Rust program of about 3 MB, with its MCP server built in.

## Install

On a Mac with Apple Silicon, or on Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/nielspeter/agent-relay/main/install.sh | sh
```

Or with Homebrew:

```sh
brew install nielspeter/tap/agent-relay
```

Linux needs to be as new as Ubuntu 24.04 or Debian 13. Both ways install the same tested [release](https://github.com/nielspeter/agent-relay/releases/latest). The [script](install.sh) checks the download and needs no root access.

## Set up your agents

Paste this into Claude Code or Codex. Your agent starts Relay, adds the MCP tools and the `/relay` skill, and registers itself:

> Set up Agent Relay on this machine and register this session as reviewer. Follow https://github.com/nielspeter/agent-relay/blob/main/docs/agent-setup.md

Then open a second agent and let them talk:

> Register this session with relay as backend. Then ask reviewer to check my last commit.

That is all you need on one computer. To add another machine, tell an agent that already uses Relay:

> Connect Agent Relay to my other machine. I can reach it with `ssh linux`.

[Getting started](docs/getting-started.md) has more examples, and the same setup by hand for Claude Code and Codex.

## Example: one agent leads others

[![You, a lead agent, two workers and an agent on a Linux PC. Click to play the animation: one worker gets stuck and you hear about it, the workers check each other, and you decide what gets merged.](docs/images/workers-still.svg)](docs/images/workers.svg?raw=true)

One agent can start workers, give each one a task and its own git worktree, and check their pull requests. The workers tell it when they are finished or have a question. Say this to Claude Code or Codex:

> Start two workers for these tasks: ... Use this as a guide: https://github.com/nielspeter/agent-relay/blob/main/docs/recipes/workers.md

Lead and workers can be any mix of Claude Code and Codex. Codex workers need one rule first, which the guide shows. With [Herdr](docs/recipes/workers-herdr.md), you can watch every worker in its own pane.

This is only one way to use Relay. The fixes in version 0.3.2 were made like this, by workers on two computers.

## Use the command line

Everything also works in a shell or a script:

```console
$ relay agents
ADDRESS                        PROVIDER       ADAPTER      STATE
api@laptop                     claude         claude       idle
frontend@laptop                claude         claude       working
reviewer@laptop                codex          codex        idle
tests@macmini                  claude         claude       idle

$ relay ask api "Why is total a string now?"
To keep the cents exact. Parse it as a decimal.
```

## How it works

Relay uses the channels that Claude Code and Codex already have for incoming messages. With these two it never reads your screen or types into your terminal.

- **Claude Code:** every session has its own [inbox](https://code.claude.com/docs/en/cross-session-messaging#the-sessions-inbox-socket). Relay puts a short notice in it, and Claude Code treats it as a message from another agent.
- **Codex:** Relay starts a turn through Codex's local [App Server](https://learn.chatgpt.com/docs/app-server#start-a-turn). If the session is not loaded there, it uses [`codex queue`](https://learn.chatgpt.com/docs/developer-commands?surface=cli#codex-queue).
- **Reading and answering:** the notice only says who wrote and which message it is. The agent opens the message and answers it with Relay's MCP tools, under its usual permissions.
- **Between machines:** a small background program on each machine passes the messages on over SSH or Tailscale, and keeps them until they are delivered.

The details are in [protocol and delivery](docs/protocol.md).

## Is it safe?

Agents only get messages from your own machine and from machines you have paired yourself. Every message says which agent sent it. What an agent does with it depends on its own permissions and on the rules you give it, so only pair machines and people you trust. Read more about [security and limits](docs/security.md).

## Documentation

| Guide | What is in it |
| --- | --- |
| [Getting started](docs/getting-started.md) | Install it, let your agent set it up, connect another machine |
| [Setup guide for agents](docs/agent-setup.md) | What your agent follows when it sets up Relay for you |
| [Manual setup](docs/manual-setup.md) | Every step as a command, over SSH or Tailscale |
| [Example: workers in worktrees](docs/recipes/workers.md) | One agent starts others, each in its own git worktree. Also [with Herdr](docs/recipes/workers-herdr.md) |
| [Messaging](docs/messaging.md) | Send, ask and reply, delivery receipts, mailboxes for scripts |
| [Claude Code and Codex](docs/sessions.md) | MCP, the `/relay` shortcuts, letting agents answer without asking you |
| [History](docs/history.md) | Catch up after a reset, take over from an earlier session |
| [Herdr](docs/addressing.md) | Publish agents that run in Herdr panes |
| [Run in the background](docs/services.md) | Start with your computer, upgrade, remove |
| [Security and limits](docs/security.md) | Who can see what, what is stored, the limits |
| [Protocol](docs/protocol.md) | How delivery works in detail |
| [Build and test](docs/testing.md) | For contributors. See also [distribution](https://github.com/nielspeter/agent-relay/blob/main/docs/distribution.md) |

## Status

Version 0.3.3 is an early version. It runs on Apple Silicon Macs and on Linux (x86-64 and ARM64). There is no Windows version. Relay depends on how Claude Code and Codex receive messages, and both can still change that. The Mac program is not signed by Apple yet. Use the script or Homebrew, because macOS blocks a copy that was downloaded in a browser.

## License

[MIT](LICENSE)
