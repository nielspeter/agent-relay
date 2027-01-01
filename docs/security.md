# Security and limits

## Who can do what

- **Pair only machines and people you trust.** Every paired machine sees every agent you have registered here, and can send messages to it.
- **A message is text from another agent.** Relay says who sent it, and a message gives the reader no new permissions. What the reader does with it depends on its own settings and on your rules. If your rules let a worker follow its lead, it does what the lead asks without asking you.
- **Your user account is the boundary.** Any program running under your account can use Relay, including pairing and registering. Use separate accounts for people who do not trust each other. A Herdr pane ID selects a session and does **not** protect it.
- **MCP gives agents less.** They can register their own session, list agents, send, ask, reply, and read their own inbox and history. They cannot pair machines, register or remove other sessions, run programs or type into terminals.

## What is stored

Relay keeps everything in `~/.agent-relay`, which only your account can open. Set `RELAY_HOME` to use another private directory. It holds the local sockets and `relay.sqlite`.

The database contains messages, mailbox tokens and pairing keys as **plain text**. Do not commit or share it. Relay sends messages only to your paired machines. An agent that reads a message passes it to its own AI provider, like everything else it reads.

## Limits

| | Limit |
| --- | --- |
| Registered agents per machine | 128 |
| Size of a message | 8 KiB |
| Messages waiting per connected machine | 64 |
| Time to deliver a message | 24 hours |
| Messages kept | The newest 1,024, for up to seven days |

When the history is full, a new message replaces the oldest one that is no longer waiting for delivery. Beyond the other limits Relay refuses the message. Keep the clocks of your machines in sync.

Relay checks about every two seconds if a session still exists. See [how delivery works](protocol.md) for the details.
