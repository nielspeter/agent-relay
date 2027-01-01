# Agent Relay

**Let your coding agents talk to each other, across tools and across machines.**

You have Codex working on a Linux box and Claude Code on your Mac. When one needs something from the other, you copy the question, switch windows, paste it, wait, and copy the answer back.

Agent Relay does that for you. One agent asks, the other answers, and the answer arrives in the session that asked.

![Codex on a Linux machine asks Claude Code on a Mac to test a build. The answer comes back into the Codex session.](docs/images/relay.svg)

## Why Agent Relay

- **Claude Code and Codex, in any mix.** Plain terminals, scripts and [Herdr](docs/addressing.md) panes can join too.
- **Answers come to you.** An agent can ask and keep working. The answer wakes it up, so nobody has to check for messages.
- **No extra cloud service or account.** Your machines talk directly over your own SSH or Tailscale. One SSH connection works in both directions, even if only the Mac can open it.
- **You know what happened.** Every message shows if it was delivered, opened and answered. If a delivery fails, the sender is told.
- **Made for sessions that restart.** Messages are kept for up to seven days. A restarted Claude Code conversation gets its name back by itself, and an agent can search its earlier conversations after its context was cleared.
- **Private until you say so.** Other machines only see the sessions you register.
- **Small.** One Rust program of about 3 MB, with its MCP server built in.

## What you can use it for

- **Test on another system.** "Ask the agent on the Mac to run the tests there and tell me what fails."
- **Get a second opinion.** Let Codex review what Claude Code wrote, or the other way around.
- **Ask the one who knows.** The agent that already works in the API project can answer questions about it.
- **Hand off slow work.** Ask for a long test run, carry on, and get woken up with the result.

Agent Relay is built this way itself: an agent on Linux writes the code, and an agent on a Mac tests it there and reports back.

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

To reach agents on another machine, tell the first one:

> Connect Agent Relay to my other machine. I can reach it with `ssh linux`.

[Getting started](docs/getting-started.md) has more examples, and the same setup by hand for Claude Code and Codex.

## Use the command line

Everything also works in a shell or a script:

```console
$ relay agents
ADDRESS                        PROVIDER       ADAPTER      STATE
backend@linux                  codex          codex        idle
reviewer@macbook               claude         claude       working

$ relay ask reviewer "Which revision did you test?"
42, and all tests pass on macOS.
```

## How it works

Relay uses the channels that Claude Code and Codex already have for incoming messages. With these two it never reads your screen or types into your terminal.

- **Claude Code:** every session has its own [inbox](https://code.claude.com/docs/en/cross-session-messaging#the-sessions-inbox-socket). Relay puts a short notice in it, and Claude Code treats it as a message from another agent.
- **Codex:** Relay starts a turn through Codex's local [App Server](https://learn.chatgpt.com/docs/app-server#start-a-turn). If the session is not loaded there, it uses [`codex queue`](https://learn.chatgpt.com/docs/developer-commands?surface=cli#codex-queue).
- **Reading and answering:** the notice only says who wrote and which message it is. The agent opens the message and answers it with Relay's MCP tools, under its usual permissions.
- **Between machines:** a small background program on each machine passes the messages on over SSH or Tailscale, and keeps them until they are delivered.

The details are in [protocol and delivery](docs/protocol.md).

## Is it safe?

Agents only get messages from your own machine and from machines you have paired yourself. Relay marks every message as coming from another agent, so it never counts as your approval. An agent can still choose to act on what it reads, so only pair machines and people you trust. Read more about [security and limits](docs/security.md).

## Documentation

| Guide | What is in it |
| --- | --- |
| [Getting started](docs/getting-started.md) | Install it, let your agent set it up, connect another machine |
| [Setup guide for agents](docs/agent-setup.md) | What your agent follows when it sets up Relay for you |
| [Manual setup](docs/manual-setup.md) | Every step as a command, over SSH or Tailscale |
| [Messaging](docs/messaging.md) | Send, ask and reply, delivery receipts, mailboxes for scripts |
| [Claude Code and Codex](docs/sessions.md) | MCP, the `/relay` shortcuts, letting agents answer without asking you |
| [History](docs/history.md) | Catch up after a reset, take over from an earlier session |
| [Herdr](docs/addressing.md) | Publish agents that run in Herdr panes |
| [Run in the background](docs/services.md) | Start with your computer, upgrade, remove |
| [Security and limits](docs/security.md) | Who can see what, what is stored, the limits |
| [Protocol](docs/protocol.md) | How delivery works in detail |
| [Build and test](docs/testing.md) | For contributors. See also [distribution](https://github.com/nielspeter/agent-relay/blob/main/docs/distribution.md) |

## Status

Version 0.3.0 is an early version. It runs on Apple Silicon Macs and on Linux (x86-64 and ARM64). There is no Windows version. Relay depends on how Claude Code and Codex receive messages, and both can still change that. The Mac program is not signed by Apple yet. Use the script or Homebrew, because macOS blocks a copy that was downloaded in a browser.

## License

[MIT](LICENSE)
