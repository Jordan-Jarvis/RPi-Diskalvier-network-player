#!/bin/sh
set -eu
app=/opt/disklavier/app
if [ ! -L "$app/current" ]; then
    exec /opt/disklavier/start-player.sh
fi
# Resolve once so assets and binary belong to the same release.
release=$(readlink -f "$app/current")
binary=$release/disklavier-player
DISKLAVIER_BUILD=$(cat "$release/BUILD")
DISKLAVIER_WEB_ROOT=$release/web
export DISKLAVIER_BUILD DISKLAVIER_WEB_ROOT
if [ -n "${DISKLAVIER_MIDI_PORT_PREFIX:-}" ]; then
    port=""
    tries=0
    while [ "$tries" -lt 20 ]; do
        port=$("$binary" list-ports 2>/dev/null | awk -v p="$DISKLAVIER_MIDI_PORT_PREFIX" '
            index($0,p)==1 { result=$0; count++ } END { if (count==1) print result }')
        [ -n "$port" ] && break
        tries=$((tries + 1))
        sleep 1
    done
    DISKLAVIER_MIDI_PORT=${port:-$DISKLAVIER_MIDI_PORT_PREFIX}
    export DISKLAVIER_MIDI_PORT
fi
exec "$binary" serve
