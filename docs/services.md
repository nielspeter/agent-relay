# Running as a user service

Start once with `relay start --host NAME` and verify the host and local Herdr visibility. Stop that foreground process with Ctrl+C before starting a service. The templates assume the binary is installed in `~/.local/bin` and the default relay home is used.

The relay runs outside Herdr. For pane delivery, the service invokes the Herdr CLI, which can find the default server socket on its own. Set `HERDR_BIN_PATH` if the executable is outside the service's PATH. Set `HERDR_SOCKET_PATH` only if you need to select a specific socket. Verify `relay local` lists the expected agents. Check noninteractive SSH authentication on the initiating host. Keep keys and tokens out of service arguments.

If Herdr becomes unreachable, the relay keeps running. Manual mailboxes remain usable. Previously queued pane messages wait for the same agent session to become ready, subject to expiry. A successful Herdr listing that shows a missing or replaced agent removes its registration and rejects pending deliveries. Verify the replacement before registering it again. Check `relay inbox --sent` before resending anything.

For standalone Codex delivery, ensure the service can run `codex queue --help` and uses the same `CODEX_HOME` as the agent. If Codex is installed through a Node version manager, include the directory containing both `codex` and `node` in the service PATH. Set a complete absolute PATH in the Linux environment file or the Mac plist. Restart the service after changes. Registration checks for queue support. Herdr and Claude delivery do not depend on Codex.

## Homebrew

If you installed Relay with Homebrew, run `brew services start agent-relay`. Logs go to `var/log/agent-relay.log` in the Homebrew directory. Use `brew services restart agent-relay` after `brew upgrade`. This service only finds programs in the Homebrew and system directories. If `codex` or `herdr` is installed elsewhere, use one of the setups below. Replace the path of `relay` with the output of `command -v relay`, and add their directories to the PATH.

## Linux

The install script puts the service files in `~/.local/share/agent-relay`. With Homebrew they are in `$(brew --prefix)/share/agent-relay`. Review `packaging/agent-relay.service` there. Add `--tailscale` after `start` in the installed unit if desired. Set optional environment variables as individual `NAME=value` lines in `~/.config/agent-relay/environment`.

```sh
cd ~/.local/share/agent-relay
mkdir -p ~/.config/systemd/user
install -m 644 packaging/agent-relay.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now agent-relay.service
systemctl --user status agent-relay.service
journalctl --user -u agent-relay.service
```

Restart with `systemctl --user restart agent-relay.service`. Check `relay peers` and `relay agents` after reconnection. Check `loginctl show-user "$USER" -p Linger` to see whether the user manager runs outside login sessions. With `Linger=no`, Relay stops when you log out. Run `loginctl enable-linger` to keep it running.

Disable with `systemctl --user disable --now agent-relay.service` before switching back to a foreground relay. Remove the installed unit and run `systemctl --user daemon-reload` to finish removal.

## macOS

Take the template from `~/.local/share/agent-relay`, or from `$(brew --prefix)/share/agent-relay` with Homebrew. The `sed` command fills in your home directory. Add any required Herdr variables to the environment dictionary. For Tailscale add a separate `<string>--tailscale</string>` argument immediately after the `start` argument.

```sh
plist="$HOME/Library/LaunchAgents/dev.nielspeter.agent-relay.plist"
mkdir -p "$HOME/Library/LaunchAgents"
sed "s|__HOME__|$HOME|g" ~/.local/share/agent-relay/packaging/dev.nielspeter.agent-relay.plist > "$plist"
plutil -lint "$plist"
launchctl bootstrap "gui/$(id -u)" "$plist"
launchctl print "gui/$(id -u)/dev.nielspeter.agent-relay"
```

Logs go to `~/Library/Logs/agent-relay.log`. Disable with `launchctl bootout "gui/$(id -u)" "$plist"`. Remove the installed plist after unloading it.

## Migrate from remote-a2a

Use these steps once for a host with an older service. Work on one host at a time. The CLI stays `relay` and the peer protocol is unchanged. Existing pairings continue to work across versions.

1. Disable the old service on the host you are upgrading. For a foreground daemon, stop it with Ctrl+C instead.

   **Linux**

   ```sh
   systemctl --user disable --now remote-a2a.service
   ```

   **macOS**

   ```sh
   launchctl bootout "gui/$(id -u)" "$HOME/Library/LaunchAgents/dev.remote-a2a.relay.plist"
   ```

2. From the verified, extracted archive run the installer. Add `--codex-skill` or `--claude-skill` for installed skills so they recognize the new notice label. If the service uses a custom `RELAY_HOME`, export the same absolute path first.

   ```sh
   sh scripts/install.sh --upgrade --migrate-services
   ```

   The installer prints the private backup directory. It saves the stopped state, changed executable, and service files it replaces. The flag migrates standard user service files in place, keeping options such as PATH and `--tailscale`. It moves the Linux environment file to `~/.config/agent-relay/environment` if present. The new Mac service logs to `~/Library/Logs/agent-relay.log`. Earlier logs stay in place. The installer leaves service control to you. Review custom units, drop-ins and nonstandard plists manually before migrating. Without the flag, service files keep their old names.

3. Start the renamed service. For a foreground relay use `relay start`.

   **Linux**

   ```sh
   systemctl --user daemon-reload
   systemctl --user enable --now agent-relay.service
   ```

   **macOS**

   ```sh
   launchctl bootstrap "gui/$(id -u)" "$HOME/Library/LaunchAgents/dev.nielspeter.agent-relay.plist"
   ```

4. Verify `relay doctor`, `relay peers` and `relay agents`. Restart MCP clients to pick up the new executable. If you linked the optional Herdr plugin, unlink the old `remote.a2a` entry before linking `agent.relay` from the new archive.

On first default startup the daemon locks the stopped `~/.remote-a2a` directory and moves it to `~/.agent-relay`. A database from that time has an older [format](#database-format), which the daemon refuses. Move `relay.sqlite` out of the directory first, then start with `--host NAME`, pair the hosts and register the agents again. A nonempty `RELAY_HOME` always selects that exact path and skips migration. If both directories exist, inspect them and move the unused one aside or explicitly select one. Relay never merges databases. For source installations, back up the stopped directory and service files yourself before upgrading.

To roll back, disable the new service and preserve a copy of the current data. Restore the original binary, skill files and service files from the backup. For a migrated default home, move the stopped directory back to `~/.remote-a2a` before restarting the old service. Restore the backup state only if necessary, since later messages would be lost.

## Database format

The daemon reads only its own database format and converts nothing. It refuses any other `relay.sqlite` without changing it, before it creates its sockets. To start fresh, stop the service and move the file away. Run `relay start --host NAME` once in the foreground, or add `--host NAME` to the service for the first start. Then pair the hosts and register the agents again. Earlier messages stay in the file you moved.

Version 0.3.0 introduced this format. Databases from 0.2.0 and earlier are refused. The peer protocol is the same, so hosts can be upgraded one at a time.

## Upgrade or remove

Verify the release archive and extract it. Stop the service with `systemctl --user stop agent-relay.service` on Linux or the macOS bootout command above. From the extracted package run `sh scripts/install.sh --upgrade`. Set `RELAY_HOME` to the same value as the service if using a custom state directory. Add `--codex-skill` or `--claude-skill` to update the selected skill copies.

On upgrade the installer saves the existing stopped state and any executable it replaces to a private `~/.agent-relay-backup.XXXXXXXX` directory. It saves any changed skill files selected for upgrade too. Keep this directory private. Check its contents before relying on it. The installer refuses a binary upgrade if it finds either relay socket. It leaves service configuration in place.

Restart with `systemctl --user start agent-relay.service` on Linux or the macOS bootstrap command above. Run `relay --version`, `relay doctor`, `relay peers` and `relay agents`. If the new executable cannot start, stop the service, restore the saved executable and restart. Restoring an older state directory also discards subsequent messages, so preserve the current state before any recovery.

For complete removal, revoke each host at both ends, disconnect any MCP registration, unlink the local Herdr plugin, stop the service and remove the installed executable. Retain the database only if you intend to keep its messages and pairing state.
