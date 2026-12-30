#!/bin/sh
# Run from a verified release archive. Service management stays explicit.
set -eu
umask 077
cd "$(dirname "$0")/.."
upgrade=no
codex=no
claude=no
usage() { echo "Usage: scripts/install.sh [--upgrade] [--codex-skill] [--claude-skill]"; }
fail() { echo "$*" >&2; exit 1; }
for option in "$@"; do
    case "$option" in
        --upgrade) upgrade=yes ;;
        --codex-skill) codex=yes ;;
        --claude-skill) claude=yes ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
bin="$HOME/.local/bin"
state=${RELAY_HOME:-"$HOME/.remote-a2a"}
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
if test -f "$bin/relay" && ! cmp -s "$bin/relay" ./relay; then
    test ! -S "$state/api.sock" && test ! -S "$state/peer.sock" || fail "Stop the relay service before upgrading."
fi
mkdir -p "$bin"
backup=
save_file() {
    if test -z "$backup"; then
        backup=$(mktemp -d "$HOME/.remote-a2a-backup.XXXXXXXX")
        echo "Backup in $backup"
    fi
    cp -p "$1" "$backup/$2"
    cmp -s "$1" "$backup/$2" || fail "Backup verification failed"
}
if test -f "$bin/relay" && ! cmp -s "$bin/relay" ./relay; then
    save_file "$bin/relay" relay
    if test -d "$state"; then cp -RP "$state" "$backup/state"; fi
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
echo "Check $bin/relay --version and start your relay service."
