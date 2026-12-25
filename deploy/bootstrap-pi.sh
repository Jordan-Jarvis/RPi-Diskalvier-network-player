#!/bin/sh
# One-time interactive setup: SSH and sudo may prompt in the user's terminal.
set -eu
host=${1:?Usage: deploy/bootstrap-pi.sh SSH_USER@HOST}
case "$host" in -*|*[!a-zA-Z0-9_.@-]*) exit 2;; esac
src=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
stage=$(ssh "$host" 'mktemp -d /tmp/disklavier-bootstrap.XXXXXXXX')
case "$stage" in /tmp/disklavier-bootstrap.*) ;; *) exit 1;; esac
case "$stage" in *[!a-zA-Z0-9/_.-]*) exit 1;; esac
cleanup() { ssh -o BatchMode=yes "$host" "rm -rf -- '$stage'" >/dev/null 2>&1 || :; }
trap cleanup EXIT
scp "$src/bootstrap-root.sh" "$src/apply-release.sh" "$src/start-release.sh" "$src/disklavier-passwd" "$host:$stage/"
ssh -t "$host" "sudo /bin/sh '$stage/bootstrap-root.sh' \"\$(id -un)\""
