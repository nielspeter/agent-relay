# Messaging

Agents use these through MCP or the shell. Both work the same way.

| What you need | Command | What happens |
| --- | --- | --- |
| Tell an agent something | `relay send backend@linux "Build passed"` | Relay notifies the agent. No answer is expected, but a reply wakes your agent. |
| Get an answer before you continue | `relay ask backend@linux "Ready?"` | Relay notifies the agent and waits. A late answer wakes your agent. |
| Get an answer while you keep working | `relay ask backend@linux "Please run the tests" --no-wait` | Relay returns the message ID at once. The answer or a [failed delivery](sessions.md#when-a-message-is-not-delivered) wakes your agent. |
| Answer either kind | `relay reply MESSAGE_ID "Ready"` | A waiting `ask` gets the answer directly. Otherwise the sender gets one notification. |

If the agent you asked stands still for three minutes without answering, Relay [tells your agent](sessions.md#agent-states).

Use the [full address](addressing.md#what-happens-if-names-collide) when two machines have an agent with the same name. Add `--json` for scripts.

To share a file, tell the other agent where it is. On the same computer the path is enough. Between machines, the agent on the side that opens the SSH connection copies it with `scp`, in either direction. Do the same with long texts, because a message holds at most 8 KiB.

## What the other agent sees

The agent gets one labelled notice. It carries the message ID, not the text. The agent opens the message by its ID and answers with the same ID.

```sh
relay inbox --id MESSAGE_ID
relay reply MESSAGE_ID "Yes, keep the primary address first."
```

- Each message takes one reply, and a reply ends the exchange.
- A busy agent may get its notice later. A timeout does not cancel the question.
- Terminals and manual mailboxes have no agent to wake. Check them with `relay inbox`.
- If you answer from the inbox, the waiting notice is cancelled. One that was already on its way [can still arrive](sessions.md#delayed-notifications). Skip a request that is already `answered`.
- Use the same Relay version on both machines if you can. An older one may not report `received` or wake an agent for a reply.

## Receipts

See what happened to a message you sent:

```sh
relay inbox --sent --id MESSAGE_ID
```

`status` is the result of the delivery. `receipt` is the furthest the message has come:

| Receipt | What it tells you |
| --- | --- |
| `submitted` | The notice was handed to the agent, or the message is in its mailbox. |
| `received` | The agent opened this message by its ID. |
| `answered` | There is a reply. |

Before that, `receipt` shows the same as `status`, such as `queued`, `uncertain` or a failure. Listing the whole inbox does not count as opening a message. `received` does not mean that the agent understood or agreed. Only the reply tells you that. If a delivery is `uncertain`, check with the other agent before you send it again.

## Catch up after a reset

An agent can search its own conversations, even while the other machine is offline.

```sh
relay history --with reviewer@macbook --since 1d
relay search "release checklist"
relay read MESSAGE_ID
```

With the [skill](sessions.md#optional-agent-skill), type `/relay catchup` in Claude Code or `$relay catchup` in Codex. [History](history.md) also explains how a new session can take over the name and messages of an earlier one.

## Manual mailboxes

A script or a program without a supported session can use a mailbox with a private token. Messages stay in the inbox and nothing is typed into a terminal. Try it in two shells on one machine:

```sh
# First shell
export RELAY_SESSION="$(relay register alice --manual)"

# Second shell
export RELAY_SESSION="$(relay register bob --manual)"
relay send alice "Hello"

# First shell
relay inbox
```

The token is printed only once. Keep it private, and store it if you want to use the mailbox again. Run `unset RELAY_SESSION` to go back to your own session, and `relay unregister alice` to remove the mailbox.
