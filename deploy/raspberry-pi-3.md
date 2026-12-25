# Raspberry Pi 3 deployment

This runbook covers Raspberry Pi 3 Model B setup. Preserve the original music library and PostgreSQL data before any reimage. Never restore a PostgreSQL data directory in place or point a different major PostgreSQL version at it.

If the service is already installed, use the [SSH update guide](ssh-updates.md); do not reimage the card.

## Compatibility gate

1. Confirm the physical board model before choosing the OS and Wi-Fi profile. Raspberry Pi OS documentation says Lite is command-line-only and 64-bit Raspberry Pi OS supports Pi 3; verify the actual Pi has working 64-bit firmware/kernel. Official guide: <https://www.raspberrypi.com/documentation/computers/os.html>.
2. The Pi 3 Model B is 2.4 GHz Wi-Fi only. The Pi 3 Model B+ supports 2.4 and 5 GHz Wi-Fi; use the official product brief for the exact board: <https://pip.raspberrypi.com/documents/RP-008338-DS-raspberry-pi-3-b-plus-product-brief.pdf>.
3. Use Raspberry Pi OS Lite, no desktop. The existing SSID must be broadcast on a band supported by the confirmed board. A Pi 3 Model B is 2.4 GHz only. Keep Wi-Fi secrets out of source control and all chat output.
4. Before formatting/writing a card, recheck its whole-disk device, removable status, capacity, and identity, and revalidate the image checksum. Keep a dedicated, guarded Pi 3 workflow. Never bypass another device’s identity checks.

## Rust/web release validation already performed

- In a Debian 12 ARM64 VM, `cargo test --locked` passed all five unit tests; `cargo build --release --locked --features midi-output` produced an AArch64 Linux binary linked to ALSA.
- The Vite production build completed with the bundled Node 22 runtime, and TypeScript `tsc --noEmit` passed.
- A local-only HTTP smoke test of the ARM64 binary served the website and reported 2,613 playable tracks, 2,616 MIDI files, and 21 collections from the preserved music copy. This validates ARM64/Linux application behavior, not the Raspberry Pi 3 board, its actual Wi-Fi, ALSA adapter, or piano.

## Preserve data, then deploy separately

- Keep the source PostgreSQL 15 data directory and MIDI files untouched. Current Rust service is a read-only overlay. It does not migrate or write to PostgreSQL; blob-only tracks are not playable. Do not restore the raw PostgreSQL cluster into another major version. On a safe copy, use a PostgreSQL 15-compatible server to start the cluster and `pg_dump -Fc`, then test restore into a separate database; do not operate on the preserved original.
- Install current Raspberry Pi OS Lite only after approval and target identity checks. Set a unique hostname, create a non-default user and SSH key, disable password SSH after confirming key access, update OS packages, enable mDNS, and set time zone. Install `build-essential pkg-config libasound2-dev alsa-utils avahi-daemon`.
- Build on the Pi with `cargo build --release --locked --features midi-output --manifest-path backend/Cargo.toml`, or deploy a confirmed compatible AArch64 release. Install frontend `web/dist/` and service files per `deploy/README.md`. Keep player idle/simulated until the correct MIDI port is verified, then test at the piano before enabling service startup.
- Reconnect the library as a separate data volume/copy only after checksum comparison against the preservation manifest. Configure a read-only PostgreSQL account against a tested restore, or initially omit the database URL. Do not expose the database to the LAN.
- First test boot, network reachability, website health/library APIs, and MIDI note/pedal release on the Pi 3. Use `http://<hostname>.local:8079` on the trusted LAN. Do not port-forward the HTTP control port.

## Card-write stop points

Do not proceed with any destructive write if (a) the Pi 3 model is unknown, (b) Wi-Fi band compatibility is unresolved, (c) required data backups are not checksum-verified, (d) the card does not match the confirmed whole-disk identity/capacity, or (e) the user has not explicitly authorized erasing this card.
