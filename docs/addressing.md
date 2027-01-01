# Herdr agents and addresses

Relay can deliver messages to agents that run in [Herdr](https://herdr.dev) panes. Use **`workspace`** when the name is unique and **`workspace@hostname`** when the machine matters. `relay agents` lists the full addresses available to you.

## Reading the Herdr sidebar

A workspace can have the same name as a machine. In the example below, the Mac has a workspace called `worker`. The Linux computer is also called `worker`.

| Computer | Herdr workspace | Default address on new registration | Short name |
| --- | --- | --- | --- |
| Mac `macbook` | `worker` | `worker@macbook` | `worker` |
| Linux `worker` | `backend` | `backend@worker` | `backend` |

The left side names an agent. The right side names its relay host, set by `relay start --host` on first launch. A bare `worker` selects the Mac workspace in this example. It does not address every agent on the Linux computer.

## Find and publish a pane

```sh
relay peers
relay local
relay agents
relay whoami
```

- `relay peers` shows paired machines and their connection state.
- `relay local` discovers local Herdr agents. The `workspace` and `default_address` fields preview the name a new registration would use.
- `relay agents` shows the published addresses that can receive messages.
- `relay whoami` identifies the calling session. A standalone mailbox token in `RELAY_SESSION` takes precedence over pane identity.

Run `relay register` from a live Herdr agent pane, or select the pane explicitly from a shell on that host. For example, on a fresh Linux setup with an example pane ID, the following publishes one agent.

```sh
relay register --pane w2:p1
# backend@worker
```

Use the actual pane ID shown by `relay local`. Registration looks up the pane's workspace ID in Herdr and uses the workspace label, even if the agent has its own Herdr name. The plugin's publish action follows the same rule. Discovery does not publish other panes.

If a second agent shares that workspace, give it a distinct name with `relay register reviewer --pane PANE_ID`. A duplicate name is rejected. Names are case-sensitive, contain 1–63 ASCII letters, digits, dots, underscores or hyphens, and start with a letter or digit. Choose an explicit name if the workspace label does not fit.

The adapter checks the terminal, the foreground process, its PID and the reported agent session before it delivers anything. Without a recognized agent in the foreground, nothing is delivered. Relay waits while an agent is busy or blocked.

## Herdr plugin

The optional plugin adds an overlay with the directory and an action that publishes the current workspace. Review `herdr-plugin.toml` and `scripts/plugin.sh`, then run this from the extracted release or a source checkout. Keep that directory in place.

```sh
herdr plugin link "$PWD"
```

The plugin never starts Relay itself. See [Herdr plugin lifecycle](https://herdr.dev/tui/docs/plugins/).

## Send, ask and reply

From the Linux agent, either address below reaches the same Mac session when `worker` is unique.

```sh
relay status worker
relay send worker "The migration finished."
relay ask worker@macbook "Did your checks pass?" --timeout 2m
```

The Mac agent answers using the ID from the prompt.

```sh
relay reply MESSAGE_ID "Yes, both checks passed."
```

Use `send` to continue immediately and `ask` to wait. Answer either with `reply` and the incoming message ID. Relay routes the answer to the original session. A waiting command receives the answer directly. A reply to `send` or a late answer to `ask` triggers one notification for the original agent. No extra send is needed.

## What happens if names collide?

The sending relay checks published local sessions and the current directories of connected peers. The same rules apply to CLI and MCP `send`, `ask` and `status`.

| Matches | Result |
| --- | --- |
| None | The request fails without sending. Check `relay peers` and `relay agents`. |
| One | The relay expands the name to its full address before recording or routing the message. |
| Several | The request fails and lists the matching addresses. Local agents get no preference. |

If both computers publish `worker`, choose `worker@macbook` or `worker@worker`. Use the full address in automation since the set of connected machines can change. If a fully qualified target is unavailable, the relay never redirects the message to a different host.

## Upgrading an existing pair

Version 0.1.3 resolves short names in the **sending daemon**. An older peer can still receive the resulting full address. Restart the upgraded daemon to enable the feature. Pairing keys and existing registered names remain unchanged.

For example, the Linux agent previously registered as `codex@worker` stays reachable as `codex@worker`, or simply `codex` when unique. Its workspace label `backend` is only the default for a fresh registration. Renaming a Herdr workspace also leaves the published name intact.

To intentionally change a published name, finish active conversations first. Unregistering rejects pending work for that session. A new registration gets a new identity and does not inherit the earlier inbox. To preserve history across a rename, use [explicit recovery by UUID](history.md). If you want to keep the current address, leave the existing registration in place.

See [getting started](getting-started.md) and [how delivery works](protocol.md).
