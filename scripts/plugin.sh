#!/bin/sh
set -eu
binary=relay
if [ -x "${HERDR_PLUGIN_ROOT:?}/relay" ]; then
    binary="$HERDR_PLUGIN_ROOT/relay"
elif [ -x "$HOME/.local/bin/relay" ]; then
    binary="$HOME/.local/bin/relay"
fi
case "$1" in
    publish) exec "$binary" register --pane "${HERDR_PANE_ID:?Select a live agent first}" ;;
    directory)
        "$binary" agents || echo "Start the relay service first."
        "$binary" peers || true
        printf '\nPress Enter to close '
        read -r _ || true
        ;;
    *) exit 2 ;;
esac
