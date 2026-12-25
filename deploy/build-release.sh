#!/bin/sh
# Build the site locally; use native ARM64 Linux or the configured Lima build VM for Rust.
set -eu
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
out=${1:?Usage: deploy/build-release.sh OUTPUT.tar.gz}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
rev=$(git -C "$root" rev-parse --short HEAD)
if [ -n "$(git -C "$root" status --porcelain)" ]; then rev=$rev-dirty; fi
id=$(date -u '+%Y%m%dT%H%M%SZ')-$rev
(cd "$root/web" && npm ci && npm run build) >&2
mkdir "$work/web"
cp -R "$root/web/dist/." "$work/web/"
if [ "$(uname -s)-$(uname -m)" = Linux-aarch64 ]; then
    cargo build --release --locked --features midi-output --manifest-path "$root/backend/Cargo.toml" >&2
    cp "$root/backend/target/release/disklavier-player" "$work/"
else
    vm=${DISKLAVIER_BUILD_VM:-disklavier-build}
    limactl shell "$vm" sh -c '
        set -eu
        out=$HOME/src/disklavier-update/backend
        mkdir -p "$out"
        rsync -a --exclude .local --exclude target "$1/backend/" "$out/"
        cd "$out"
        . "$HOME/.cargo/env"
        cargo build --release --locked --features midi-output >&2
        cat target/release/disklavier-player
    ' sh "$root" > "$work/disklavier-player"
fi
printf '%s\n' "$id" > "$work/BUILD"
chmod 0755 "$work/disklavier-player"
case $(uname -s) in
    Darwin) COPYFILE_DISABLE=1 tar --no-xattrs -czf "$out" -C "$work" BUILD disklavier-player web ;;
    *) tar -czf "$out" -C "$work" BUILD disklavier-player web ;;
esac
printf '%s (%s)\n' "$out" "$id"
