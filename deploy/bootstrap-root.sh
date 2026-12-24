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
install -o root -g root -m 0440 "$sudoers" /etc/sudoers.d/disklavier-deploy
/usr/bin/systemctl daemon-reload
printf 'SSH updates enabled for %s. The current service was not restarted.\n' "$user"
