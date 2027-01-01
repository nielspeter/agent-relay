#!/bin/sh
# Usage: scripts/package.sh TARGET [PATH_TO_BINARY]
set -eu
cd "$(dirname "$0")/.."
target=${1:?pass a Rust target triple}
case "$target" in
    aarch64-apple-darwin|aarch64-unknown-linux-gnu|x86_64-unknown-linux-gnu) ;;
    *) echo "Unsupported target: $target" >&2; exit 2 ;;
esac
version=$(awk -F '"' '/^version =/ {print $2; exit}' Cargo.toml)
name="agent-relay-$version-$target"
mkdir -p dist
stage=$(mktemp -d "$PWD/dist/.stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
dest="$stage/$name"
mkdir -p "$dest/scripts" "$dest/docs/images" "$dest/docs/recipes" "$dest/tests" "$dest/skills/relay" "$dest/packaging"
install -m 755 "${2:-target/$target/release/relay}" "$dest/relay"
cp README.md LICENSE herdr-plugin.toml "$dest/"
cp tests/history.py tests/mcp_prompts.py tests/mcp_identity.py tests/mcp_clients.py tests/install.py tests/smoke.py tests/standalone.py tests/restart.py tests/claude_socket.py tests/codex.py tests/codex_queue.py "$dest/tests/"
cp skills/relay/SKILL.md "$dest/skills/relay/"
cp docs/recipes/*.md "$dest/docs/recipes/"
cp docs/getting-started.md docs/agent-setup.md docs/manual-setup.md docs/messaging.md docs/security.md docs/history.md docs/addressing.md docs/protocol.md docs/services.md docs/sessions.md docs/testing.md "$dest/docs/"
cp docs/images/relay.svg "$dest/docs/images/"
cp scripts/plugin.sh scripts/install.sh "$dest/scripts/"
cp packaging/agent-relay.service packaging/dev.nielspeter.agent-relay.plist "$dest/packaging/"
cd "$stage"
COPYFILE_DISABLE=1 tar -czf "$name.tar.gz" "$name"
if command -v sha256sum >/dev/null; then
    sha256sum "$name.tar.gz" > "$name.tar.gz.sha256"
else
    shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256"
fi
mv "$name.tar.gz" "$name.tar.gz.sha256" ..
