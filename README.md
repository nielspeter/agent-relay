# Agent Relay

Send a question from Codex on Linux to Claude Code on your Mac and get the answer back in the same session. One SSH connection works in both directions, even when only the Mac can initiate it. You can also pair devices over Tailscale.

```sh
relay agents
relay ask reviewer@macbook "Which revision did you test?"
```

Agent Relay is a Rust CLI and a per-user daemon. Each host publishes only the sessions you register. Messages and receipts persist in local SQLite. The [MCP tools and shortcuts](docs/sessions.md#relay-shortcuts) work with Codex and Claude Code. [Herdr](docs/addressing.md) is optional.

## Install on both hosts

Check `command -v relay` first. Other projects also use that command. Choose one installation method and make sure your shell and SSH sessions resolve the intended executable.

### From source

Use stable Rust, a native linker and system SQLite 3. Linux needs `libsqlite3.so.0`. From a fresh checkout, build and install into your user account.

```sh
git clone https://github.com/nielspeter/agent-relay.git
cd agent-relay
cargo install --locked --path . --root "$HOME/.local"
export PATH="$HOME/.local/bin:$PATH"
relay --version
```

### From a native build

Download the artifact for your host from [GitHub Actions](https://github.com/nielspeter/agent-relay/actions/workflows/native.yml). Unzip the artifact, verify the tarball against its SHA-256 file, extract it and run these commands from the extracted directory. Ordinary CI builds are for testing and lack Developer ID signing and notarization.

```sh
sh scripts/install.sh
export PATH="$HOME/.local/bin:$PATH"
relay --version
```

The installer puts the binary in `~/.local/bin`. Add `--codex-skill` or `--claude-skill` to install the bundled instructions too. Existing files with different contents require `--upgrade`. [Stop the service first](docs/services.md#upgrade-or-remove). The installer does not edit your PATH, start services or pair hosts.

| Platform | Rust target |
| --- | --- |
| macOS on Apple Silicon | `aarch64-apple-darwin` |
| Linux ARM64 with glibc | `aarch64-unknown-linux-gnu` |
| Linux x86-64 with glibc | `x86_64-unknown-linux-gnu` |

The command, MCP server and skill are all named `relay`. The default data directory is `~/.agent-relay`. Upgrading from `remote-a2a`? Follow the [migration guide](docs/services.md#migrate-from-remote-a2a) before starting the new service. The first default startup moves your existing database and preserves pairings, messages and registrations.

## Try it locally

Run `relay start --host macbook` on a fresh Mac, or choose another stable host name. Keep the daemon running and open two ordinary terminal windows outside an agent session.

```sh
# First terminal
relay register alice

# Second terminal
relay register bob
relay send alice "Hello"

# First terminal
relay inbox
```

A terminal mailbox follows its terminal session. Close the two test windows when done. Stop the foreground daemon with Ctrl+C before starting another instance.

## Connect a Mac to Linux over SSH

The commands below assume both accounts belong to you. Substitute your own SSH config alias for `linux` where needed. Choose stable relay host names when starting for the first time.

1. In a shell pane on **each** host, start the relay in the foreground. Start from the intended Herdr session if using the adapter. Keep each command running.

   ```sh
   # On the Mac
   relay start --host macbook

   # On Linux
   relay start --host linux
   ```

2. From another Mac shell, check the Linux server's host key through your normal SSH setup and confirm that the remote noninteractive shell can find the binary. The relay uses strict host-key checking and batch mode. Configure the SSH alias and key access beforehand.

   ```sh
   ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes linux 'relay --version'
   ```

3. Pair once, then save an outgoing route on the Mac. The first pipeline transfers a new shared key through SSH directly to the other relay's trust command. Treat it as a secret. Do not send it to an agent or post it in chat.

   ```sh
   relay invite linux | ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes linux 'relay trust macbook'
   relay connect --ssh linux
   relay peers
   ```

   If the SSH alias is `buildbox`, use `buildbox` as the SSH destination and `relay connect --ssh buildbox --peer linux`. The two host names in `invite` and `trust` must match the opposite relay's configured name. On separate accounts, each owner runs their own command and transfers the key privately. A failed transfer can leave a pairing on one side. Revoke stale entries before starting again.

4. Wait for `connected` to become true in `relay peers`. The Mac maintains a dedicated `ssh -T … relay peer --stdio` process and retries disconnected routes. Linux needs no SSH route to the Mac. If you use a custom `RELAY_HOME`, set it consistently in the daemon, CLI, MCP and remote noninteractive shell.

## Register Claude Code or Codex

Ask Claude on the Mac to run `relay register reviewer` and Codex on Linux to run `relay register backend` in their respective shell tools. In the Linux session, try the question at the top of this page. You can omit `@macbook` when the name is unique.

Alternatively, configure [MCP](docs/sessions.md#mcp-setup) and install the [optional skill](docs/sessions.md#optional-agent-skill). In Codex type `$relay agents`. In Claude Code type `/relay agents`. Use `relay_whoami` to check the native sender. Restarting a Claude Code conversation [keeps its name](docs/sessions.md#restarting-claude-code). Codex may ask you before each reply unless you [let it answer](docs/sessions.md#let-codex-answer-without-asking-you).

## Catch up after a reset

The registered agent can search both sides of its conversations locally, even while the other host is offline.

```sh
relay whoami
relay history --with reviewer@macbook --since 1d
relay search "release checklist"
relay read MESSAGE_ID
```

If your session is still registered after compaction, just ask it to catch up. With the optional skill, try `$relay catchup` in Codex or `/relay catchup` in Claude Code. A replacement session can recover a retired identity with `relay register backend --resume`. Under the original address, it can also answer retained, delivered requests and receive replies to earlier sends and asks. Upgrade both daemons for cross-host recovery. A plain registration starts empty even when the name matches. See [history and recovery](docs/history.md) for native MCP sessions, name conflicts and retention.

## Publish two existing Herdr agents

Run `relay local` on each host to find **its own** pane IDs. Use the actual IDs printed. From an operator shell on each machine, publish only the chosen agents.

```sh
# Mac example
relay register architect --pane w1:p2

# Linux example
relay register backend --pane w2:p3
```

An agent running in its own Herdr pane may instead run `relay register backend`. Omitting the name uses the Herdr workspace label. Use an explicit name for a second agent in the same workspace. The adapter checks the terminal, foreground process, PID and reported agent session. A missing or unrecognized foreground process prevents delivery. The host can inspect many agents with `relay local`. Only explicitly registered sessions appear in `relay agents` on a paired machine.

From the Linux agent's registered pane, try a question.

```sh
relay whoami
relay agents
relay status architect@macbook
relay ask architect@macbook "Should we keep the primary address first?" --timeout 2m
```

The Mac relay waits for the recipient to be ready and submits a single labeled notice. The notice carries the message ID, not the text. The receiving agent reads the message by its ID, which marks it `received`, and replies with the same ID.

```sh
relay inbox --id MESSAGE_ID
relay reply MESSAGE_ID "Yes, keep the primary address first."
```

| What you need | Command | What happens |
| --- | --- | --- |
| Tell an agent something | `relay send backend@linux "Build passed"` | Relay notifies the recipient. No answer is expected, but a reply wakes your agent. |
| Get an answer before continuing | `relay ask backend@linux "Ready?"` | Relay notifies the recipient and waits. A late reply wakes your agent. |
| Get an answer while you keep working | `relay ask backend@linux "Please run the tests" --no-wait` | Relay returns the message ID at once. The answer or a [failed delivery](docs/sessions.md#when-a-message-is-not-delivered) wakes your agent. |
| Answer either kind of message | `relay reply MESSAGE_ID "Ready"` | Relay returns the answer directly to a waiting call or queues one notification for the sender. |

A timeout leaves the question in place. Each message accepts one reply. Replies end the exchange. Check `relay inbox` for a missed notification and `relay inbox --sent` for receipts. Add `--json` for scripts.

Busy agents can receive notifications later. Manual and terminal mailboxes require an inbox check. Upgrade the daemon on **both hosts** for reply notifications in both directions. An older daemon receiving a reply can leave it in the inbox without waking the agent.

Answering a request through the inbox cancels its queued notice. A notice already being submitted [can still arrive](docs/sessions.md#delayed-notifications). Check the original message ID and skip any request whose receipt is already `answered`.

### Check a receipt

Run `relay inbox --sent --id MESSAGE_ID` as the original sender. The `status` field keeps the transport outcome. The separate `receipt` field reports the strongest available evidence.

| Receipt | What it tells you |
| --- | --- |
| `submitted` | The adapter accepted a notice or the receiving mailbox stored the item. |
| `received` | The intended session requested this specific incoming ID and the relay matched one row. |
| `answered` | The relay has a correlated reply. |

Until a fetch or reply, `receipt` mirrors `status`, including `queued`, `uncertain` and failures. A targeted lookup shares the fetch with the sender. An unfiltered inbox listing does not. A fetch alone cannot confirm comprehension or approval. Both relays need 0.1.8 to exchange fetch receipts. An older peer can still answer.

## Persistent manual mailboxes

In two separate shells on one host with a running relay, create two mailboxes. Their tokens are printed only on registration. Store them privately if you want to reuse them. These mailboxes keep messages in the inbox and never type into terminals.

```sh
# First shell on macbook
export RELAY_SESSION="$(relay register alice --manual)"

# Second shell on macbook
export RELAY_SESSION="$(relay register bob --manual)"
relay send alice@macbook "Hello"

# First shell
relay inbox
```

Use `unset RELAY_SESSION` to return to Herdr pane identity. Remove a mailbox or published pane with `relay unregister alice`. A new registration of the same name receives a fresh session ID.

## Discover peers through Tailscale

Start each relay with `--tailscale`. On subsequent starts the database supplies the host name. The optional switch must be supplied every time.

```sh
relay start --tailscale
```

In a second terminal run `relay peers`. The relay reads [Tailscale's CLI](https://tailscale.com/docs/reference/tailscale-cli) every ten seconds and lists visible candidate devices. A candidate may have no relay. Verify each device's **stable node ID** independently before pairing. Allow TCP port 47319 between just the intended Tailscale devices, or choose the same `--port` on both hosts. This release requires Tailscale IPv4 and binds only the local Tailscale address.

For a new pair, replace the two example node IDs and pass the invitation via a private channel. This example uses SSH once for key transfer. Subsequent communication uses Tailscale.

```sh
relay invite linux --node LINUX_NODE_ID | ssh -T linux 'relay trust macbook --node MAC_NODE_ID'
```

The relay automatically connects paired, online nodes. An explicit outgoing SSH route takes precedence on that host. To replace a pairing, run `relay revoke linux` on the Mac and `relay revoke macbook` on Linux, then pair again. Revocation closes that link and cancels outstanding local deliveries. It cannot retract submitted prompts or erase another machine's history.

## Optional integrations

- **MCP** — [Configure the local stdio server](docs/sessions.md#mcp-setup) once per client and host. Call `relay_register` only when you want to publish this session. The client needs permission to reach the local relay socket.
- **Herdr plugin** — Review `herdr-plugin.toml` and `scripts/plugin.sh`, then run `herdr plugin link "$PWD"` from the extracted directory or source checkout. Keep this directory in place. The optional plugin offers a directory overlay and a publish action that uses the workspace name. It never starts a detached relay. See [Herdr plugin lifecycle](https://herdr.dev/tui/docs/plugins/).
- **Background startup** — See [user service setup](docs/services.md). No service or plugin is installed by the executable.

MCP offers `relay_register`, `relay_agents`, `relay_whoami`, `relay_status`, `relay_send`, `relay_ask`, `relay_reply`, `relay_inbox`, `relay_history`, `relay_search` and `relay_read`. The server does not expose trust changes, registration of another session, removal, arbitrary programs or raw pane input. Live prompt delivery uses Herdr or the standalone Claude and Codex adapters independently of MCP.

## Boundaries and storage

- Pair only trusted machines and people. Every paired host sees every published agent on this relay and may address them. Treat prompts as untrusted peer text. An AI recipient could still act on that text. Do not use messages to authorize privileged actions.
- The local Unix account is the operator boundary. Its processes with local API access can change pairings and registrations. A pane ID selects a session and is **not** a security credential. Use separate accounts to isolate mutually untrusted local users.
- The daemon creates `~/.agent-relay` with mode `0700` for owner-only access. It holds Unix sockets and `relay.sqlite`, including plaintext messages, tokens and pairing keys. Do not commit or share it. A different private directory can be set via `RELAY_HOME`.
- At most 128 published agents per host, 8 KiB per body, 64 waiting messages per peer and 1,024 total retained messages. Queued work expires after 24 hours. History and deduplication last up to seven days. When the history is full, each new message replaces the oldest one that is no longer waiting for delivery. The relay rejects work beyond the other limits. Keep host clocks synchronized.
- The adapters check sessions approximately every two seconds. Herdr delivery waits for busy and blocked sessions. Claude Code handles its own inbound controls. A successful prompt write means submission only. If a submission is uncertain, check the recipient before resending. See [delivery details](docs/protocol.md).

## Development

See the [distribution and signing guide](https://github.com/nielspeter/agent-relay/blob/main/docs/distribution.md), [build and test guide](docs/testing.md), [delivery protocol](docs/protocol.md) and [native build workflow](https://github.com/nielspeter/agent-relay/actions/workflows/native.yml).
