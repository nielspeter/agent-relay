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

## Quick start

This example connects an Apple Silicon Mac to a Linux machine that you can already reach with `ssh linux`.

**1. Install on both machines**

```sh
target=aarch64-apple-darwin    # on Linux: x86_64-unknown-linux-gnu or aarch64-unknown-linux-gnu
curl -fL "https://github.com/nielspeter/agent-relay/releases/download/v0.3.0/agent-relay-0.3.0-$target.tar.gz" | tar -xz
sh "agent-relay-0.3.0-$target/scripts/install.sh"
export PATH="$HOME/.local/bin:$PATH"    # also add this to your shell profile
```

The Linux download needs Ubuntu 24.04, Debian 13 or newer. On an older system, or if you prefer to build it yourself, [install with Cargo](docs/getting-started.md#with-cargo).

Then check from the Mac that SSH finds it:

```sh
ssh linux relay --version
```

If that says `command not found`, put this line at the very **top** of `~/.bashrc` on the Linux machine: `export PATH="$HOME/.local/bin:$PATH"`

**2. Start Relay and give each machine a name.** Keep it running, or [run it in the background](docs/services.md).

```sh
relay start --host macbook    # on the Mac
relay start --host linux      # on the Linux machine
```

**3. Connect them once, from another window on the Mac**

```sh
relay invite linux | ssh linux 'relay trust macbook'
relay connect --ssh linux
```

**4. Add Relay to your agents, on both machines**

```sh
claude mcp add --scope user relay -- ~/.local/bin/relay mcp
codex mcp add relay -- ~/.local/bin/relay mcp
```

**5. Start a new session on each machine and just ask**

> **Claude Code on the Mac:** Register this session with relay as reviewer.
>
> **Codex on Linux:** Register this session with relay as backend. Then ask reviewer to run the tests on macOS and tell me what fails.

Something not working? The [getting started guide](docs/getting-started.md) explains each step, and covers Tailscale and a trial on a single machine.

## It works in the shell too

```console
$ relay agents
ADDRESS                        PROVIDER       ADAPTER      STATE
backend@linux                  codex          codex        idle
reviewer@macbook               claude         claude       working

$ relay ask reviewer "Which revision did you test?"
42, and all tests pass on macOS.
```

## Is it safe?

Agents only get messages from your own machine and from machines you have paired yourself. Relay marks every message as coming from another agent, so it never counts as your approval. An agent can still choose to act on what it reads, so only pair machines and people you trust. Read more about [security and limits](docs/security.md).

## Documentation

| Guide | What is in it |
| --- | --- |
| [Getting started](docs/getting-started.md) | Install, connect over SSH or Tailscale, register your agents |
| [Messaging](docs/messaging.md) | Send, ask and reply, delivery receipts, mailboxes for scripts |
| [Claude Code and Codex](docs/sessions.md) | MCP, the `/relay` shortcuts, letting agents answer without asking you |
| [History](docs/history.md) | Catch up after a reset, take over from an earlier session |
| [Herdr](docs/addressing.md) | Publish agents that run in Herdr panes |
| [Run in the background](docs/services.md) | Start with your computer, upgrade, remove |
| [Security and limits](docs/security.md) | Who can see what, what is stored, the limits |
| [Protocol](docs/protocol.md) | How delivery works in detail |
| [Build and test](docs/testing.md) | For contributors. See also [distribution](https://github.com/nielspeter/agent-relay/blob/main/docs/distribution.md) |

## Status

Version 0.3.0 is an early version. It runs on Apple Silicon Macs and on Linux (x86-64 and ARM64). There is no Windows version. The Mac program is not signed by Apple yet, so download it with `curl` as shown above and not with a browser.

## License

[MIT](LICENSE)
