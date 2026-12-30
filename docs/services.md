# Running as a user service

Start once with `relay start --host NAME` and verify the host and local Herdr visibility. Stop that foreground process with Ctrl+C before starting a service. The templates assume the binary is installed in `~/.local/bin` and the default relay home is used.

The relay runs outside Herdr. For pane delivery, the service invokes the Herdr CLI, which can find the default server socket on its own. Set `HERDR_BIN_PATH` if the executable is outside the service's PATH. Set `HERDR_SOCKET_PATH` only if you need to select a specific socket. Verify `relay local` lists the expected agents. Check noninteractive SSH authentication on the initiating host. Keep keys and tokens out of service arguments.

If Herdr becomes unreachable, the relay keeps running. Manual mailboxes remain usable. Previously queued pane messages wait for the same agent session to become ready, subject to expiry. A successful Herdr listing that shows a missing or replaced agent removes its registration and rejects pending deliveries. Verify the replacement before registering it again. Check `relay inbox --sent` before resending anything.

For standalone Codex delivery, ensure the service can run `codex queue --help` and uses the same `CODEX_HOME` as the agent. If Codex is installed through a Node version manager, include the directory containing both `codex` and `node` in the service PATH. Set a complete absolute PATH in the Linux environment file or the Mac plist. Restart the service after changes. Registration checks for queue support. Herdr and Claude delivery do not depend on Codex.

## Linux

Review `packaging/remote-a2a.service`. Add `--tailscale` after `start` in the installed unit if desired. Set optional environment variables as individual `NAME=value` lines in `~/.config/remote-a2a/environment`.

```sh
mkdir -p ~/.config/systemd/user
install -m 644 packaging/remote-a2a.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now remote-a2a.service
systemctl --user status remote-a2a.service
journalctl --user -u remote-a2a.service
```

Restart with `systemctl --user restart remote-a2a.service`. Check `relay peers` and `relay agents` after reconnection. Check `loginctl show-user "$USER" -p Linger` to see whether the user manager runs outside login sessions.

Disable with `systemctl --user disable --now remote-a2a.service` before switching back to a foreground relay. Remove the installed unit and run `systemctl --user daemon-reload` to finish removal.

## macOS

Copy `packaging/dev.remote-a2a.relay.plist` to `~/Library/LaunchAgents/`. Replace each `__HOME__` placeholder with your absolute home directory. Add any required Herdr variables to the environment dictionary. For Tailscale add a separate `<string>--tailscale</string>` argument immediately after the `start` argument.

```sh
plist="$HOME/Library/LaunchAgents/dev.remote-a2a.relay.plist"
plutil -lint "$plist"
launchctl bootstrap "gui/$(id -u)" "$plist"
launchctl print "gui/$(id -u)/dev.remote-a2a.relay"
```

Logs go to `~/Library/Logs/remote-a2a.log`. Disable with `launchctl bootout "gui/$(id -u)" "$plist"`. Remove the installed plist after unloading it.

## Upgrade or remove

Verify the release archive and extract it. Stop the service with `systemctl --user stop remote-a2a.service` on Linux or the macOS bootout command above. From the extracted package run `sh scripts/install.sh --upgrade`. Set `RELAY_HOME` to the same value as the service if using a custom state directory. Add `--codex-skill` or `--claude-skill` to update the selected skill copies.

When replacing a different executable, the installer saves the old binary and existing stopped state to a private `~/.remote-a2a-backup.XXXXXXXX` directory. It saves any changed skill files selected for upgrade too. Keep this directory private. Check its contents before relying on it. The installer refuses a binary upgrade if it finds either relay socket. It leaves service configuration in place.

Restart with `systemctl --user start remote-a2a.service` on Linux or the macOS bootstrap command above. Run `relay --version`, `relay doctor`, `relay peers` and `relay agents`. If the new executable cannot start, stop the service, restore the saved executable and restart. Restoring an older state directory also discards subsequent messages, so preserve the current state before any recovery.

For complete removal, revoke each host at both ends, disconnect any MCP registration, unlink the local Herdr plugin, stop the service and remove the installed executable. Retain the database only if you intend to keep its messages and pairing state.
