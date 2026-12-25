#!/bin/sh
# Offline updater rehearsal on Linux with a native release binary, in simulation.
# Usage: deploy/test-release.sh /path/to/native-release.tar.gz
set -eu
script=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)/apply-release.sh
archive=${1:?Supply a release archive}
work=$(mktemp -d)
cleanup() {
    if [ -s "$work/pid" ]; then kill "$(cat "$work/pid")" 2>/dev/null || :; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
export DISKLAVIER_UPDATE_ROOT=$work/app
export DISKLAVIER_UPDATE_URL=http://127.0.0.1:18091 DISKLAVIER_UPDATE_ATTEMPTS=4
export DISKLAVIER_TEST_TMP=$work
mkdir -p "$work/bin" "$work/app" "$work/music" "$work/initial" "$work/stage"
export PATH="$work/bin:$PATH"
tar -xzf "$archive" -C "$work/initial"
cat > "$work/bin/sudo" <<'WRAPPER'
#!/bin/sh
set -eu
[ "$*" = '-n /usr/bin/systemctl restart disklavier.service' ]
work=$DISKLAVIER_TEST_TMP
if [ -s "$work/pid" ]; then
    kill "$(cat "$work/pid")" 2>/dev/null || :
    for i in 1 2 3 4 5; do
        curl -fsS --max-time 1 "$DISKLAVIER_UPDATE_URL/health" >/dev/null 2>&1 || break
        sleep 1
    done
fi
release=$work/initial
[ ! -L "$work/app/current" ] || release=$(readlink -f "$work/app/current")
build=$(cat "$release/BUILD")
DISKLAVIER_BUILD=$build DISKLAVIER_STATE_DIR=$work/state \
    env -u DISKLAVIER_MIDI_PORT -u DISKLAVIER_MIDI_PORT_PREFIX -u DISKLAVIER_DATABASE_URL "$release/disklavier-player" \
    serve --music-root "$work/music" --web-root "$release/web" --bind 127.0.0.1:18091 > "$work/server.log" 2>&1 </dev/null &
echo $! > "$work/pid"
WRAPPER
chmod +x "$work/bin/sudo"
cat > "$work/bin/systemctl" <<'WRAPPER'
#!/bin/sh
set -eu
[ "$*" = 'show --property=ActiveState --value disklavier.service' ]
if [ -f "$DISKLAVIER_TEST_TMP/systemd-state" ]; then
    cat "$DISKLAVIER_TEST_TMP/systemd-state"
else
    printf 'active\n'
fi
WRAPPER
chmod +x "$work/bin/systemctl"
# Run in an isolated tree with a substitute service restart; no MIDI device is opened.
printf 'legacy\n' > "$work/initial/BUILD"
curl -fsS --max-time 1 "$DISKLAVIER_UPDATE_URL/health" >/dev/null 2>&1 && { echo 'Test port in use.' >&2; exit 1; }
sudo -n /usr/bin/systemctl restart disklavier.service
for i in 1 2 3 4 5; do
    if curl -fsS "$DISKLAVIER_UPDATE_URL/health" >/dev/null 2>&1; then break; fi
    sleep 1
done
sh "$script" install "$archive"
first=$(readlink "$work/app/current")
[ "$(curl -s -o /dev/null -w '%{http_code}' -H 'content-type: application/json' -H 'x-disklavier-control: 1' --data '{"action":"stop"}' "$DISKLAVIER_UPDATE_URL/api/player")" = 401 ]
cp -R "$work/initial/." "$work/stage/"
printf 'second-build\n' > "$work/stage/BUILD"
tar -czf "$work/second.tgz" -C "$work/stage" BUILD disklavier-player web
sh "$script" install "$work/second.tgz"
sh "$script" rollback
[ "$(readlink "$work/app/current")" = "$first" ]
printf 'broken-build\n' > "$work/stage/BUILD"
printf '#!/bin/sh\nexit 1\n' > "$work/stage/disklavier-player"
tar -czf "$work/broken.tgz" -C "$work/stage" BUILD disklavier-player web
if sh "$script" install "$work/broken.tgz"; then echo 'Broken release unexpectedly passed.' >&2; exit 1; fi
[ "$(readlink "$work/app/current")" = "$first" ]
curl -fsS "$DISKLAVIER_UPDATE_URL/health" | grep -F "${first#releases/}"
if sh "$script" recover; then echo 'Offline recovery accepted an active unit.' >&2; exit 1; fi
printf 'failed\n' > "$work/systemd-state"
if sh "$script" recover; then echo 'Offline recovery accepted a live HTTP player.' >&2; exit 1; fi
kill "$(cat "$work/pid")"
for i in 1 2 3 4 5; do
    curl -fsS --max-time 1 "$DISKLAVIER_UPDATE_URL/health" >/dev/null 2>&1 || break
    sleep 1
done
if sh "$script" rollback; then echo 'Normal rollback accepted an unreachable player.' >&2; exit 1; fi
sh "$script" recover
[ "$(readlink "$work/app/current")" = releases/second-build ]
[ ! -L "$work/app/previous" ]
curl -fsS "$DISKLAVIER_UPDATE_URL/health" | grep -F 'second-build'
echo 'Install, explicit rollback, failed-release recovery, and guarded offline rollback passed.'
