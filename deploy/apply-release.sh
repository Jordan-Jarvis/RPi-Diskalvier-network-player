#!/bin/sh
# Runs only as the non-root SSH deploy user. The release store contains
# application files only, never the library or password state.
set -eu
umask 022
[ "$(id -u)" -ne 0 ] || { echo 'Do not run release uploads as root.' >&2; exit 1; }
app=${DISKLAVIER_UPDATE_ROOT:-/opt/disklavier/app}
mode=${1:?Expected install, rollback or recover}
arg=${2:-}
health=${DISKLAVIER_UPDATE_URL:-http://127.0.0.1:8079}
exec 9>"$app/.deploy.lock"
flock -n 9 || { echo 'Another deploy is in progress.' >&2; exit 1; }

player_status() {
    response=$(curl -fsS --max-time 3 "$health/api/player") || return 1
    printf '%s\n' "$response" | python3 -c '
import json,sys
p=json.load(sys.stdin)
print(p["status"],p["output"]["mode"],p["output"]["available"])' 2>/dev/null
}
recovery_state() {
    state=$(systemctl show --property=ActiveState --value disklavier.service) || return 1
    case "$state" in
        failed|inactive) ;;
        *) echo "Service state is $state; offline recovery requires failed or inactive." >&2; return 1;;
    esac
    if curl -fsS --max-time 2 "$health/health" >/dev/null 2>&1; then
        echo 'The player still answers health checks; offline recovery refused.' >&2
        return 1
    fi
    return 0
}

safe_to_switch() {
    if [ "$mode" = recover ]; then
        recovery_state
    else
        current=$(player_status) || {
            echo 'Could not confirm playback is idle. No change made.' >&2; return 1;
        }
        case "$current" in
            idle\ *) printf '%s\n' "$current" ;;
            *) echo 'Player is not idle. Stop playback first; no change made.' >&2; return 1;;
        esac
    fi
}
initial=$(safe_to_switch) || exit 1

# Gracefully updated using a single rename on the same filesystem.
switch() {
    name=$1 target=$2
    if [ -n "$target" ]; then
        ln -s -- "$target" "$scratch/$name"
        mv -Tf -- "$scratch/$name" "$app/$name"
    else
        rm -f -- "$app/$name"
    fi
}
read_build() {
    curl -fsS --max-time 2 "$health/health" 2>/dev/null |
        python3 -c 'import json,sys; h=json.load(sys.stdin); assert h["status"]=="ok"; print(h.get("build", "legacy"))' 2>/dev/null
}
wait_for_build() {
    try=0
    while [ "$try" -lt "${DISKLAVIER_UPDATE_ATTEMPTS:-90}" ]; do
        if [ "$(read_build)" = "$1" ]; then return 0; fi
        try=$((try+1))
        sleep 1
    done
    return 1
}
old=$(readlink "$app/current" || :)
old_build=${old#releases/}
old_build=${old_build:-legacy}
scratch=$(mktemp -d "$app/.deploy.XXXXXXXX")
switched=no
cleanup() {
    result=$?
    trap - EXIT HUP INT TERM
    if [ "$switched" = yes ]; then
        echo 'Release did not pass health checks. Restoring the previous selection.' >&2
        if switch current "$old" && sudo -n /usr/bin/systemctl restart disklavier.service 9>&- && wait_for_build "$old_build"; then
            echo "Restored $old_build." >&2
        else
            echo 'Rollback health check failed; inspect systemctl status and the journal on the Pi.' >&2
        fi
    fi
    rm -rf -- "$scratch"
    exit "$result"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
case "$mode" in
    install)
        mkdir -m 0755 "$scratch/release"
        tar -xzf "$arg" --no-same-owner --no-same-permissions -C "$scratch/release"
        build=$(cat "$scratch/release/BUILD")
        case "$build" in ''|*[!A-Za-z0-9._-]*|.|..) echo 'Invalid release ID.' >&2; exit 2;; esac
        [ -x "$scratch/release/disklavier-player" ] && [ -f "$scratch/release/web/index.html" ]
        target=releases/$build
        [ ! -e "$app/$target" ] || { echo 'Release already exists; package a new release ID.' >&2; exit 1; }
        mkdir -p -- "$app/releases"
        mv -T -- "$scratch/release" "$app/$target"
        ;;
    rollback|recover)
        target=$(readlink "$app/previous") || { echo 'No previous password-enabled release.' >&2; exit 1; }
        build=$(cat "$app/$target/BUILD")
        ;;
    *) exit 2 ;;
esac
safe_to_switch >/dev/null || exit 1
switched=yes
switch current "$target"
sudo -n /usr/bin/systemctl restart disklavier.service 9>&-
wait_for_build "$build" || exit 1
curl -fsS --max-time 3 "$health/" >/dev/null
now=$(player_status)
case "$initial" in
    'idle midi True')
        case "$now" in
            *' midi True') ;;
            *) echo 'MIDI output was available before the update, but is not ready now.' >&2; exit 1;;
        esac
        ;;
esac
if [ "$mode" = recover ]; then
    # The former current release was offline; do not offer it as a healthy rollback target.
    switch previous ''
else
    switch previous "$old"
fi
switched=no
printf 'Release %s is healthy.\n' "$build"
