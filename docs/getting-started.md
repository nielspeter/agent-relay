# Getting started

Install Relay on each machine, connect the machines once, then register the agents that should be reachable. To see it work first, [try it on one machine](#try-it-on-one-machine).

## Install

Check `command -v relay` first. Other projects also use that command. Your shell and your SSH sessions must both find the right one.

Everything is named `relay`: the command, the MCP server and the skill. Relay keeps its data in `~/.agent-relay`.

### With Cargo

You need stable Rust, a native linker and the system's SQLite 3. On Linux that is `libsqlite3.so.0`.

```sh
cargo install --locked --git https://github.com/nielspeter/agent-relay --root ~/.local
export PATH="$HOME/.local/bin:$PATH"
relay --version
```

### From a tested build

Download the artifact for your machine from [GitHub Actions](https://github.com/nielspeter/agent-relay/actions/workflows/native.yml). You need to be signed in to GitHub. Unzip it, check the tarball against its SHA-256 file, extract it, and run this from the extracted directory.

```sh
sh scripts/install.sh
export PATH="$HOME/.local/bin:$PATH"
relay --version
```

| Platform | Build |
| --- | --- |
| macOS on Apple Silicon | `aarch64-apple-darwin` |
| Linux ARM64 with glibc | `aarch64-unknown-linux-gnu` |
| Linux x86-64 with glibc | `x86_64-unknown-linux-gnu` |

- These builds are for testing. They are not signed or notarized by Apple.
- The installer puts the program in `~/.local/bin`. Add `--codex-skill` or `--claude-skill` to install the [`/relay` shortcuts](sessions.md#relay-shortcuts) too.
- It does not change your PATH, start a service or connect machines.
- It only replaces existing files with `--upgrade`. [Stop the service first](services.md#upgrade-or-remove).

Coming from `remote-a2a`? Follow the [migration guide](services.md#migrate-from-remote-a2a) before you start the new service.

## Try it on one machine

Start Relay with a name for the machine, and keep it running.

```sh
relay start --host macbook
```

Open two ordinary terminal windows, outside any agent session.

```sh
# First terminal
relay register alice

# Second terminal
relay register bob
relay send alice "Hello"

# First terminal
relay inbox
```

Each name belongs to its terminal and disappears when you close it. Stop Relay with Ctrl+C.

## Connect over SSH

This connects a Mac to a Linux machine. Only the Mac needs to be able to open the connection. Messages then go both ways. Both accounts are assumed to be yours. Replace `linux` with your own SSH alias where needed.

1. Start Relay on **each** machine and keep it running. The name is stored the first time, so later `relay start` is enough.

   ```sh
   # On the Mac
   relay start --host macbook

   # On Linux
   relay start --host linux
   ```

   Later you can let it [run in the background](services.md).

2. From another shell on the Mac, check that SSH works without a prompt and finds the program. Relay uses these strict options itself.

   ```sh
   ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes linux 'relay --version'
   ```

   If this fails, set up the host key and your SSH key first. If `relay` is not found, put `export PATH="$HOME/.local/bin:$PATH"` at the very top of `~/.bashrc` on the Linux machine, or in `~/.zshenv` for zsh. Further down in `~/.bashrc` it often has no effect, because Ubuntu and Debian skip the rest of the file for remote commands.

3. Pair the machines once, then save the route.

   ```sh
   relay invite linux | ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes linux 'relay trust macbook'
   relay connect --ssh linux
   relay peers
   ```

   The first command sends a new shared key straight to the other machine. Treat that key as a secret: never give it to an agent or paste it in a chat.

4. Wait until `relay peers` shows `"connected": true`. The Mac keeps the connection open and reconnects by itself.

**If something differs**

- **Your SSH alias has another name.** For the alias `buildbox`, use `ssh … buildbox` in step 3 and `relay connect --ssh buildbox --peer linux`.
- **The names must match.** `invite` and `trust` take the name the *other* machine was started with.
- **The accounts belong to different people.** Each person runs their own command, and you pass the key on privately.
- **Pairing stopped halfway.** One side may already be paired. Run `relay revoke NAME` there and start again.
- **You use your own `RELAY_HOME`.** Set it everywhere: for the service, the shell, MCP and the remote non-interactive shell.

## Connect over Tailscale

Start Relay with `--tailscale` on each machine, every time.

```sh
relay start --tailscale
```

`relay peers` now lists the devices that [Tailscale](https://tailscale.com/docs/reference/tailscale-cli) can see. A listed device does not have to run Relay. Check the **stable node ID** of each device yourself before you pair. Then pass the key over a private channel. This example uses SSH once for that, and Tailscale for everything after.

```sh
relay invite linux --node LINUX_NODE_ID | ssh -T linux 'relay trust macbook --node MAC_NODE_ID'
```

- Allow TCP port 47319 between these devices only, or choose the same `--port` on both.
- Relay needs Tailscale IPv4 and listens only on the Tailscale address.
- Paired devices connect by themselves when they are online. If you also saved an SSH route, that one is used.

## Register your agents

A session is only reachable after you register it. There are two ways.

**With MCP.** Set it up [once per machine](sessions.md#mcp-setup), then tell the agent in your own words: "Register this session with relay as reviewer."

**With the shell.** Ask the agent to run this in its own shell tool.

```sh
relay register reviewer
relay whoami
```

Then, from an agent on the other machine:

```sh
relay agents
relay ask reviewer@macbook "Which revision did you test?"
```

You can leave out `@macbook` while the name is unique. Codex may ask you before each reply, unless you [let it answer](sessions.md#let-codex-answer-without-asking-you).

## Disconnect

Run `relay revoke linux` on the Mac and `relay revoke macbook` on the Linux machine. This closes the connection and cancels messages that are still waiting. It cannot take back what was already delivered, or erase the other machine's history.

## Next

- [Messaging](messaging.md): send, ask, reply and receipts
- [Run in the background](services.md)
- [Security and limits](security.md)
