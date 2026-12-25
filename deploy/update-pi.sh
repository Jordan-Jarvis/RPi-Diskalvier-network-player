#!/bin/sh
set -eu
host=${1:?Usage: deploy/update-pi.sh SSH_HOST RELEASE.tar.gz|--rollback|--recover}
package=${2:?Specify a release archive, --rollback or --recover}
case "$host" in ''|-*|*[!a-zA-Z0-9_.@-]*) echo 'Use an SSH host alias or user@hostname.' >&2; exit 2;; esac
remote=/opt/disklavier/apply-release.sh
case "$package" in
    --rollback) exec ssh -o BatchMode=yes "$host" "$remote rollback" ;;
    --recover) exec ssh -o BatchMode=yes "$host" "$remote recover" ;;
esac
[ -f "$package" ] || { echo 'Release archive not found.' >&2; exit 2; }
# Stream to a private temporary file before acquiring the remote deployment lock.
ssh -o BatchMode=yes "$host" "set -eu; temp=\$(mktemp); trap 'rm -f -- \"\$temp\"' EXIT; cat > \"\$temp\"; $remote install \"\$temp\"" < "$package"
