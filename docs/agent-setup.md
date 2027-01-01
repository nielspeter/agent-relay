# Set up Agent Relay for your user

This guide is for you, the coding agent. Your user asked you to set up Agent Relay, so that this session and other agents can send each other messages. Do the steps in order and skip what is already done. Finish with a short summary in plain language.

**Rules**

- Ask your user before you install something on another machine, connect two machines, or edit a shell startup file.
- Never show a pairing key or mailbox token, and never put one in a chat, a file or a log.
- Register only this session, and only under the name your user gave you. Ask for a name if you have none.
- Do not use `sudo`, and do not change permission settings. If a command is blocked, tell your user what it does and let them decide.

## 1. Install

```sh
command -v relay && relay --version
```

This must print `relay` and a version number. Another program can have the same name. If Relay is missing, install it with Homebrew, or [download it](manual-setup.md#download) if there is no Homebrew.

```sh
brew install nielspeter/tap/agent-relay
```

If you download it, do that in a temporary directory and keep it until step 2 is done. It contains the service files. The installer does not change the PATH. If `relay` is not found afterwards, call it as `~/.local/bin/relay` in this session, and tell your user to add that directory to the PATH.

## 2. Start it

```sh
relay agents
```

If this prints a list, even an empty one, Relay is running. Go to step 3.

Otherwise choose a short name for this machine, such as `macbook` or `linux`. Other agents will see it in every address. Use letters, digits and hyphens. Take the name your user gave you, or a short form of the host name. The first start stores it:

```sh
relay start --host MACHINE & pid=$!
sleep 2
relay agents
kill "$pid"
```

If it says that the host name differs, this machine already has a name. Leave out `--host MACHINE`.

Now let it run in the background, also after a restart. If Homebrew installed it:

```sh
brew services start agent-relay
```

Otherwise follow the steps for [Linux](services.md#linux) or [macOS](services.md#macos). Run them in the extracted `agent-relay-...` directory.

On Linux, `loginctl show-user "$USER" -p Linger` may print `Linger=no`. Relay then only runs while your user is logged in. Tell them that `loginctl enable-linger` changes this, and let them decide.

Check `relay agents` again. If your user has Codex on this machine, also check that `relay doctor` shows `"codex_queue_available": true`. If not, the service cannot find `codex`. Set up the service for [Linux](services.md#linux) or [macOS](services.md#macos) yourself, with the directories of `codex` and `node` in its PATH.

## 3. Add the tools and the skill

Do this for each client that is installed here, unless `claude mcp list` or `codex mcp list` already shows `relay`.

```sh
claude mcp add --scope user relay -- "$(command -v relay)" mcp
codex mcp add relay -- "$(command -v relay)" mcp
```

Then add the skill for the same clients. It explains Relay to the agent and gives your user the `/relay` shortcuts. Skip this if the file already exists.

```sh
# Claude Code
dest="$HOME/.claude/skills/relay"
# Codex
dest="$HOME/.agents/skills/relay"

mkdir -p "$dest"
test -e "$dest/SKILL.md" || relay skill > "$dest/SKILL.md"
```

New sessions get the tools and the skill. In this session, use the `relay` command.

## 4. Register this session

```sh
relay --native register NAME
relay --native whoami
```

The second command must print `NAME@MACHINE`. If the name is taken, ask your user for another one. Your shell may need your user's permission to reach Relay's local socket.

The name stays with this conversation. Use `relay --native` for your own messages, for example `relay --native ask OTHER "question"`. Run `relay skill` to read how to send, answer and check messages.

## 5. Connect another machine

Only do this if your user asked for it. You need the SSH name of the other machine. Call it `ALIAS`.

1. Check the connection and what is there. This must work without a password prompt.

   ```sh
   ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes ALIAS 'uname -sm; relay --version'
   ```

2. If Relay is missing there, install it: do steps 1 to 3 on that machine over SSH. Ask your user first, unless they already agreed.

   After a download, `ssh ALIAS relay --version` usually fails with `command not found`. Then put `export PATH="$HOME/.local/bin:$PATH"` at the very top of `~/.bashrc` there, or in `~/.zshenv` for zsh. At the end of `~/.bashrc` it has no effect on Ubuntu and Debian.

3. Find the name of each machine. Both commands print it as `"local"`.

   ```sh
   relay peers
   ssh ALIAS relay peers
   ```

4. Tell your user what connecting means: every agent registered on one machine can be seen and messaged from the other. If they agree, or already asked you to connect these two machines, run this with the two names. It sends the key straight to the other machine, so you never see it. Do not run `relay invite` on its own.

   ```sh
   relay invite OTHER_MACHINE | ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes ALIAS 'relay trust THIS_MACHINE'
   relay connect --ssh ALIAS --peer OTHER_MACHINE
   ```

5. Run `relay peers` until it shows `"connected": true`. This takes a few seconds. If it is still `false` after 20 seconds, look at the log of this machine:

   | Started with | Log |
   | --- | --- |
   | Homebrew | `$(brew --prefix)/var/log/agent-relay.log` |
   | Linux service | `journalctl --user -u agent-relay.service -n 20` |
   | macOS service | `~/Library/Logs/agent-relay.log` |

   Common causes: Relay is not running on the other machine, `relay` is not found there, or SSH only works in your user's own terminal. The background service needs an SSH key that it can use without a password.

More about this is in the [manual setup](manual-setup.md#connect-over-ssh).

## 6. Tell your user

- The address of this session, such as `reviewer@macbook`.
- How to add another agent: start a new session, here or on a connected machine, and say "Register this session with relay as backend."
- How to use it: "Ask reviewer to check my last commit."
- That Claude Code or Codex may ask before it answers a message. Your user can change that, and the decision is theirs. Give them this link: https://github.com/nielspeter/agent-relay/blob/main/docs/sessions.md#let-codex-answer-without-asking-you
- Anything you could not do, and why.
