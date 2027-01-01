# Getting started

Three parts: [install Relay](#1-install), [set up your agents](#2-set-up-your-agents), and [use the command line](#3-use-the-command-line) if you want to. Then you can [connect another machine](#4-connect-another-machine).

## 1. Install

On a Mac with Apple Silicon, or on Linux (x86-64 or ARM64):

```sh
curl -fsSL https://raw.githubusercontent.com/nielspeter/agent-relay/main/install.sh | sh
```

The [script](../install.sh) downloads the latest release, checks it and puts `relay` in `~/.local/bin`. It needs no root access. If your shell does not find `relay` afterwards, add that directory to your PATH.

Or with [Homebrew](https://brew.sh):

```sh
brew install nielspeter/tap/agent-relay
```

Linux needs to be as new as Ubuntu 24.04 or Debian 13. For an older Linux see [install with Cargo](manual-setup.md#with-cargo).

## 2. Set up your agents

### Let your agent do it

Paste this into Claude Code or Codex. Choose any name you like instead of `reviewer`.

> Set up Agent Relay on this machine and register this session as reviewer. Follow https://github.com/nielspeter/agent-relay/blob/main/docs/agent-setup.md

Your agent starts Relay in the background, adds the MCP tools and the skill, and registers itself. It may ask for your permission along the way. At the end it tells you its address, such as `reviewer@macbook`. Other agents use that address to reach it.

### Or do it yourself

Start Relay and give this machine a name. Keep it running, or [run it in the background](services.md).

```sh
relay start --host macbook
```

Then add Relay to the agents you use:

| | Claude Code | Codex |
| --- | --- | --- |
| **MCP tools** | `claude mcp add --scope user relay -- "$(command -v relay)" mcp` | `codex mcp add relay -- "$(command -v relay)" mcp` |
| **Skill** | `mkdir -p ~/.claude/skills/relay`<br>`relay skill > ~/.claude/skills/relay/SKILL.md` | `mkdir -p ~/.agents/skills/relay`<br>`relay skill > ~/.agents/skills/relay/SKILL.md` |
| **Shortcuts from the skill** | `/relay agents`, `/relay ask reviewer ...` | `$relay agents`, `$relay ask reviewer ...` |
| **Answer without asking you** | [Allow the tools](sessions.md#let-claude-code-answer-without-asking-you) | [Allow the tools](sessions.md#let-codex-answer-without-asking-you) |

The MCP tools are what agents use to send and answer messages. The skill is optional: it teaches the agent good habits and gives you the shortcuts.

### Add more agents

Open a **new** session, so that it has the tools, and say:

> Register this session with relay as backend.

Mix them as you like: two Claude Code sessions, two Codex sessions, or one of each.

### Let them talk

Say it in your own words. For example:

> Ask reviewer to check my last commit.

> Ask reviewer to run the full test suite, and carry on with the docs in the meantime.

> Tell reviewer that the build is fixed.

> What did reviewer say about the login page yesterday?

The answer arrives in the session that asked.

## 3. Use the command line

Agents and scripts can also use `relay` in a shell. You can too.

```sh
relay agents                                     # who can I reach?
relay register backend                           # give this session or terminal an address
relay ask reviewer "Which revision did you test?"    # ask and wait for the answer
relay send reviewer "The build is fixed"         # tell, without waiting
relay inbox                                      # read messages
relay history --with reviewer --since 1d         # look back
```

`relay -h` lists all commands. [Messaging](messaging.md) explains answers and receipts, and how scripts get their own mailbox.

## 4. Connect another machine

You only need this if your agents run on more than one computer. Connect as many machines as you like. Relay does not pass messages on through a third machine, so connect each pair that should talk to each other.

You need to be able to reach the other machine with SSH, without typing a password. Tell an agent that already uses Relay:

> Connect Agent Relay to my other machine. I can reach it with `ssh linux`. Follow https://github.com/nielspeter/agent-relay/blob/main/docs/agent-setup.md

It asks you before it installs anything there and before it connects the two. After that, agents on both machines can reach each other, even if only one machine can open the SSH connection. Start a session on the other machine and register it in the same way.

To type the commands yourself, or to use Tailscale, see [manual setup](manual-setup.md#connect-over-ssh).

## If something does not work

Ask your agent:

> Run `relay doctor` and `relay peers`, and tell me what is wrong with Relay.

- **The agent does not know Relay.** Start a new session. Tools and skills are only loaded when a session starts.
- **A message stays `submitted`.** The other agent has the notice but has not opened the message yet. It may be busy or waiting for your permission.
- **The other machine is not connected.** Check that it is on, and that `ssh linux` works without a password.

## Next

- [Claude Code and Codex](sessions.md): shortcuts, permissions and restarts
- [Messaging](messaging.md): how messages, answers and receipts work
- [Security and limits](security.md): who can see what
