#!/bin/sh
# Install the latest Agent Relay release for this user, without root:
#   curl -fsSL https://raw.githubusercontent.com/nielspeter/agent-relay/main/install.sh | sh
# Options go to the installer in the package, for example: | sh -s -- --upgrade
# RELAY_VERSION=0.3.2 selects a version. RELAY_DOWNLOAD selects another place for the packages.
set -eu

fail() { echo "$*" >&2; exit 1; }

# Everything is in a function, so that an incomplete download runs nothing.
main() {
    repo=https://github.com/nielspeter/agent-relay
    case "$(uname -s) $(uname -m)" in
        "Darwin arm64") target=aarch64-apple-darwin ;;
        "Linux x86_64") target=x86_64-unknown-linux-gnu ;;
        "Linux aarch64" | "Linux arm64") target=aarch64-unknown-linux-gnu ;;
        *) fail "There is no Agent Relay package for $(uname -s) on $(uname -m)." ;;
    esac
    if test "$(uname -s)" = Linux; then
        glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}')
        echo "${glibc:-0}" | awk -F. '{exit !($1 > 2 || ($1 == 2 && $2 >= 39))}' ||
            fail "The package needs glibc 2.39, as in Ubuntu 24.04 or Debian 13. This system has ${glibc:-another C library}.
Build it with Cargo instead: $repo/blob/main/docs/manual-setup.md#with-cargo"
    fi
    version=${RELAY_VERSION:-}
    if test -z "$version"; then
        latest=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repo/releases/latest") ||
            fail "Cannot reach $repo"
        version=${latest##*/v}
    fi
    name="agent-relay-$version-$target"
    from=${RELAY_DOWNLOAD:-"$repo/releases/download/v$version"}
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    echo "Downloading Agent Relay $version for $target"
    for file in "$name.tar.gz" "$name.tar.gz.sha256"; do
        curl -fsSL -o "$work/$file" "$from/$file" || fail "Cannot download $from/$file"
    done
    if command -v sha256sum >/dev/null; then sum="sha256sum"; else sum="shasum -a 256"; fi
    (cd "$work" && $sum -c "$name.tar.gz.sha256" >/dev/null) || fail "The checksum of the package is wrong."
    tar -xzf "$work/$name.tar.gz" -C "$work"
    # The message at the end replaces the hint of the package installer, except after an upgrade.
    RELAY_BOOTSTRAP=1 sh "$work/$name/scripts/install.sh" "$@"

    # Service templates, for running Relay in the background.
    share="$HOME/.local/share/agent-relay"
    mkdir -p "$share/packaging"
    cp "$work/$name"/packaging/* "$share/packaging/"

    if test "$(uname -s)" = Linux && ! { ldconfig -p 2>/dev/null || /sbin/ldconfig -p 2>/dev/null; } | grep -q 'libsqlite3\.so\.0'; then
        echo "Relay also needs SQLite. Install the package libsqlite3-0 (Debian, Ubuntu) or sqlite-libs (Fedora)."
    fi
    case ":$PATH:" in
        *":$HOME/.local/bin:"*) ;;
        *) echo "Add $HOME/.local/bin to your PATH, or log out and in again." ;;
    esac
    cat <<MESSAGE

Now tell Claude Code or Codex:

  Set up Agent Relay on this machine and register this session as reviewer.
  Follow $repo/blob/main/docs/agent-setup.md
MESSAGE
}

main "$@"
