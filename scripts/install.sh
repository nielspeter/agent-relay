#!/bin/sh
# Run from a verified release archive. Service management stays explicit.
set -eu
umask 077
cd "$(dirname "$0")/.."
upgrade=no
migrate=no
codex=no
claude=no
usage() { echo "Usage: scripts/install.sh [--upgrade [--migrate-services]] [--codex-skill] [--claude-skill]"; }
fail() { echo "$*" >&2; exit 1; }
for option in "$@"; do
    case "$option" in
        --migrate-services) migrate=yes ;;
        --upgrade) upgrade=yes ;;
        --codex-skill) codex=yes ;;
        --claude-skill) claude=yes ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
bin="$HOME/.local/bin"
state=${RELAY_HOME:-"$HOME/.agent-relay"}
exists() { test -e "$1" || test -L "$1"; }
if test -z "${RELAY_HOME:-}" && exists "$HOME/.remote-a2a"; then
    if exists "$state"; then fail "Both relay homes exist. Select one with RELAY_HOME before upgrading."; fi
    state="$HOME/.remote-a2a"
    test ! -L "$state" && test -d "$state" && test -f "$state/relay.sqlite" && test -s "$state/relay.sqlite" && test ! -L "$state/relay.sqlite" ||
        fail "Check the legacy relay directory before upgrading."
    echo "The next default relay start will migrate $state to $HOME/.agent-relay"
fi
units="$HOME/.config/systemd/user"
unit="$units/remote-a2a.service"
new_unit="$units/agent-relay.service"
env_file="$HOME/.config/remote-a2a/environment"
new_env="$HOME/.config/agent-relay/environment"
agents="$HOME/Library/LaunchAgents"
plist="$agents/dev.remote-a2a.relay.plist"
new_plist="$agents/dev.nielspeter.agent-relay.plist"
check_move() {
    test -f "$1" && test ! -L "$1" || fail "Expected a regular file at $1"
    if exists "$2"; then fail "Refusing to overwrite $2"; fi
}
if test "$migrate" = yes; then
    test "$upgrade" = yes || fail "--migrate-services requires --upgrade"
    if exists "$unit"; then
        check_move "$unit" "$new_unit"
        grep -Fxq 'EnvironmentFile=-%h/.config/remote-a2a/environment' "$unit" ||
            fail "Custom systemd unit. Migrate manually."
        if exists "$unit.d" || exists "$new_unit.d"; then fail "Review systemd drop-ins manually."; fi
        if exists "$units/default.target.wants/remote-a2a.service"; then
            fail "Run systemctl --user disable --now remote-a2a.service first."
        fi
        if exists "$new_env"; then fail "Review existing $new_env before migrating."; fi
        if exists "$env_file"; then check_move "$env_file" "$new_env"; fi
    fi
    if exists "$plist"; then
        check_move "$plist" "$new_plist"
        grep -Fq '<string>dev.remote-a2a.relay</string>' "$plist" ||
            fail "Custom LaunchAgent. Migrate manually."
    fi
elif exists "$unit" || exists "$plist"; then
    echo "Legacy service files found. See docs/services.md before switching services."
fi
codex_skill="$HOME/.agents/skills/relay/SKILL.md"
claude_skill="$HOME/.claude/skills/relay/SKILL.md"
test -x ./relay || fail "Extract a release archive before installing."
./relay --version
check_target() {
    test ! -L "$1" || fail "Refusing to replace symlink $1"
    if test -e "$1"; then
        test -f "$1" || fail "Expected a file at $1"
        if ! cmp -s "$1" "$2"; then
            test "$upgrade" = yes || fail "$1 already exists. Review it before using --upgrade."
        fi
    fi
}
check_target "$bin/relay" ./relay
if test "$codex" = yes; then check_target "$codex_skill" skills/relay/SKILL.md; fi
if test "$claude" = yes; then check_target "$claude_skill" skills/relay/SKILL.md; fi
replace=no
if test -f "$bin/relay" && ! cmp -s "$bin/relay" ./relay; then replace=yes; fi
if test "$replace" = yes || test "$upgrade" = yes; then
    test ! -S "$state/api.sock" && test ! -S "$state/peer.sock" || fail "Stop the relay service before upgrading."
fi
mkdir -p "$bin"
backup=
ensure_backup() {
    if test -z "$backup"; then
        backup=$(mktemp -d "$HOME/.agent-relay-backup.XXXXXXXX")
        echo "Backup in $backup"
    fi
}
save_file() {
    ensure_backup
    cp -p "$1" "$backup/$2"
    cmp -s "$1" "$backup/$2" || fail "Backup verification failed"
}
if test "$replace" = yes; then save_file "$bin/relay" relay; fi
if test "$upgrade" = yes && test -d "$state"; then
    ensure_backup
    cp -RP "$state" "$backup/state"
fi
if test "$migrate" = yes; then
    if exists "$unit"; then
        save_file "$unit" remote-a2a.service
        sed 's|^EnvironmentFile=-%h/.config/remote-a2a/environment$|EnvironmentFile=-%h/.config/agent-relay/environment|' "$unit" > "$backup/agent-relay.service"
        if exists "$env_file"; then save_file "$env_file" environment; fi
    fi
    if exists "$plist"; then
        save_file "$plist" dev.remote-a2a.relay.plist
        sed -e 's|<string>dev\.remote-a2a\.relay</string>|<string>dev.nielspeter.agent-relay</string>|' \
            -e 's|/Library/Logs/remote-a2a\.log</string>|/Library/Logs/agent-relay.log</string>|' "$plist" > "$backup/dev.nielspeter.agent-relay.plist"
        if command -v plutil >/dev/null; then plutil -lint "$backup/dev.nielspeter.agent-relay.plist"; fi
    fi
fi
stage=
trap 'if test -n "$stage"; then rm -f "$stage"; fi' EXIT
install_file() {
    if test -f "$2" && cmp -s "$1" "$2"; then return; fi
    mkdir -p "$(dirname "$2")"
    stage=$(mktemp "$2.XXXXXXXX")
    cp "$1" "$stage"
    chmod "$3" "$stage"
    cmp -s "$1" "$stage" || fail "Staged file differs"
    mv -f "$stage" "$2"
    stage=
    echo "Installed $2"
}
install_skill() {
    if test -f "$1" && ! cmp -s skills/relay/SKILL.md "$1"; then save_file "$1" "$2"; fi
    install_file skills/relay/SKILL.md "$1" 600
}
if test "$codex" = yes; then install_skill "$codex_skill" codex-SKILL.md; fi
if test "$claude" = yes; then install_skill "$claude_skill" claude-SKILL.md; fi
install_file ./relay "$bin/relay" 755
if test "$migrate" = yes; then
    if exists "$unit"; then
        if exists "$env_file"; then install_file "$backup/environment" "$new_env" 600; fi
        install_file "$backup/agent-relay.service" "$new_unit" 644
        rm "$unit"
        if exists "$env_file"; then rm "$env_file"; fi
        echo "Run systemctl --user daemon-reload and enable agent-relay.service."
    fi
    if exists "$plist"; then
        install_file "$backup/dev.nielspeter.agent-relay.plist" "$new_plist" 600
        rm "$plist"
        echo "Bootstrap $new_plist per docs/services.md."
    fi
fi
# install.sh at the top of the repository says what to do after a first install.
if test "$upgrade" = yes || test -z "${RELAY_BOOTSTRAP:-}"; then
    echo "Check $bin/relay --version and start your relay service."
fi
