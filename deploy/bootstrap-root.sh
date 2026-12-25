#!/bin/sh
# For an existing Pi with the initial Disklavier Rust service installed.
set -eu
[ "$(id -u)" -eq 0 ] || { echo 'Run with sudo.' >&2; exit 1; }
user=${1:?Usage: sudo ./bootstrap-root.sh DEPLOY_USER}
case "$user" in *[!a-zA-Z0-9_-]*|root|-*|'') exit 2;; esac
[ "$(id -u "$user")" -ge 1000 ] && [ "$user" != disklavier ] || exit 2
src=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
[ -x /opt/disklavier/start-player.sh ] && [ -f /etc/disklavier/player.env ] || {
    echo 'Existing Pi player installation not found; see deploy/README.md.' >&2; exit 1;
}
for dependency in curl flock python3; do command -v "$dependency" >/dev/null; done
sudoers=$(mktemp)
trap 'rm -f -- "$sudoers"' EXIT
printf '%s ALL=(root) NOPASSWD: /usr/bin/systemctl restart disklavier.service\n' "$user" > "$sudoers"
/usr/sbin/visudo -cf "$sudoers"
install -d -o "$user" -g "$(id -gn "$user")" -m 0755 /opt/disklavier/app
install -d -o disklavier -g disklavier -m 0700 /var/lib/disklavier
install -o root -g root -m 0755 "$src/start-release.sh" /opt/disklavier/start-release.sh
install -o root -g root -m 0755 "$src/apply-release.sh" /opt/disklavier/apply-release.sh
install -o root -g root -m 0755 "$src/disklavier-passwd" /usr/local/sbin/disklavier-passwd
install -d -m 0755 /etc/systemd/system/disklavier.service.d
cat > /etc/systemd/system/disklavier.service.d/20-releases.conf <<'DROPIN'
[Service]
ExecStart=
ExecStart=/opt/disklavier/start-release.sh
StateDirectory=disklavier
StateDirectoryMode=0700
DROPIN
# Let the website add, rename and move songs. The player's own account has to own the music
# folder, and the service sandbox has to be told that folder may be written. Only a data folder
# that is clearly not part of the system is changed, because this runs chown -R as root.
music=$(sed -n 's/^DISKLAVIER_MUSIC_ROOT=//p' /etc/disklavier/player.env | tail -n 1)
music=${music#\"}
music=${music%\"}
if [ -n "$music" ] && real=$(readlink -f -- "$music") && [ -d "$real" ]; then
    case "$real" in
        *[!A-Za-z0-9/._-]*)
            echo "Library editing not enabled: the music folder path has unusual characters." >&2 ;;
        /srv/*/*|/mnt/*/*|/media/*/*|/opt/*/*|/var/lib/*/*)
            chown -R disklavier:disklavier -- "$real"
            cat > /etc/systemd/system/disklavier.service.d/30-library-write.conf <<DROPIN
[Service]
ReadWritePaths=-$real
DROPIN
            echo "Library editing enabled for $real." ;;
        *)
            echo "Library editing not enabled: $real is not under /srv, /mnt, /media, /opt or /var/lib." >&2 ;;
    esac
else
    echo "Library editing not enabled: the music folder was not found." >&2
fi
install -o root -g root -m 0440 "$sudoers" /etc/sudoers.d/disklavier-deploy
/usr/bin/systemctl daemon-reload
printf 'SSH updates enabled for %s. The current service was not restarted.\n' "$user"
