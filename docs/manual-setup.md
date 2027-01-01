# Manual setup

This is the setup by hand. It is easier to [let your agent do it](getting-started.md).

Install Relay on each machine, connect the machines once, then register the agents that should be reachable. To see it work first, [try it on one machine](#try-it-on-one-machine).

## Install

Check `command -v relay` first. Other projects also use that command. Your shell and your SSH sessions must both find the right one.

Everything is named `relay`: the command, the MCP server and the skill. Relay keeps its data in `~/.agent-relay`.

### With Homebrew

On a Mac with Apple Silicon or on Linux:

```sh
brew install nielspeter/tap/agent-relay
```

Later, `brew services start agent-relay` keeps it running in the background. Start it [once with a name](#try-it-on-one-machine) before that.

### Download

Choose the build for your machine from the [latest release](https://github.com/nielspeter/agent-relay/releases/latest).

| Your machine | `target` |
| --- | --- |
| Mac with Apple Silicon | `aarch64-apple-darwin` |
| Linux x86-64 | `x86_64-unknown-linux-gnu` |
| Linux ARM64 | `aarch64-unknown-linux-gnu` |

```sh
target=aarch64-apple-darwin
curl -fLO "https://github.com/nielspeter/agent-relay/releases/download/v0.3.0/agent-relay-0.3.0-$target.tar.gz"
curl -fLO "https://github.com/nielspeter/agent-relay/releases/download/v0.3.0/agent-relay-0.3.0-$target.tar.gz.sha256"
shasum -a 256 -c "agent-relay-0.3.0-$target.tar.gz.sha256"
tar -xzf "agent-relay-0.3.0-$target.tar.gz"
sh "agent-relay-0.3.0-$target/scripts/install.sh"
export PATH="$HOME/.local/bin:$PATH"
relay --version
```

- **Linux** needs glibc 2.39, as in Ubuntu 24.04 or Debian 13, and the system's SQLite 3 (`libsqlite3.so.0`). On an older system, [use Cargo](#with-cargo).
- **macOS** may block the program if you download it with a browser, because it is not signed or notarized by Apple yet. With Homebrew or `curl` this does not happen.
- The installer puts the program in `~/.local/bin`. Add `--codex-skill` or `--claude-skill` to install the [`/relay` shortcuts](sessions.md#relay-shortcuts) too.
- It does not change your PATH, start a service or connect machines.
- It only replaces existing files with `--upgrade`. [Stop the service first](services.md#upgrade-or-remove).

### With Cargo

You need stable [Rust](https://rustup.rs), a native linker and the system's SQLite 3. On Linux that is `libsqlite3.so.0`.

```sh
cargo install --locked --git https://github.com/nielspeter/agent-relay --tag v0.3.0 --root ~/.local
export PATH="$HOME/.local/bin:$PATH"
relay --version
```

To try the newest code, leave out `--tag v0.3.0`. Every change also gets a [tested build](https://github.com/nielspeter/agent-relay/actions/workflows/native.yml), which you can download when signed in to GitHub.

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
