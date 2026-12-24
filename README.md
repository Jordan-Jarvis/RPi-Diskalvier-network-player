# RPi-Diskalvier-network-player

## Rust web player preview

The new player keeps the MIDI library untouched and can read the existing PostgreSQL schema. For a silent preview from the repository root (Node 22.12+ and current stable Rust):

```sh
(cd web && npm ci && npm run build)
cargo run --locked --manifest-path backend/Cargo.toml -- serve
```

Open **http://127.0.0.1:8079/**. Browse and search without signing in. In **Settings → Playback access**, create a local player password to enable play/pause, queue, and volume. Every collection card, collection page and search result also has **Play all** and **Shuffle**, which fill Up Next with the whole list in one step. Once signed in you can also upload MIDI files from your phone or computer, make collections, rename them and move songs between them; the files are saved in the music folder you point the player at (see the [SSH update guide](deploy/ssh-updates.md) for the one-time Pi setup, and note that the repository’s own `music/` folder is edited too if you run the preview against it). This mode sends no MIDI and produces no audio. Multiple tabs share the same player. Ctrl+C stops the server.

```sh
cargo run --locked --manifest-path backend/Cargo.toml -- index --dry-run
cargo test --locked --manifest-path backend/Cargo.toml
cargo build --locked --manifest-path backend/Cargo.toml
(cd web && npx playwright install chromium && npm test)
```

For an existing PostgreSQL catalog, a LAN install, and physical MIDI, see the [deployment and data preservation guide](deploy/README.md) the [SSH update guide](deploy/ssh-updates.md), and the [Raspberry Pi 3 setup notes](deploy/raspberry-pi-3.md). The original Python project is retained below for reference and rollback.

## Legacy Python project

(inspired by Florian Bador)
This player allows for a Raspberry Pi to host a Midi player/recorder server. This plays using the serial MIDI port used for various instruments and DOES NOT CONTAIN A SYNTHYSIZER! It was designed to update a player piano from Yamaha that still took floppy disks for playback. You can route it to a local synth like timidity if you need support for a synth.
It has a web interface and REST support for future Alexa and Google home integration.
![](./static/screenshot.png)

Very much a WIP

Currently the player works for selecting songs, playing them, scraping the tempo and other information from midi files, playing back a midi file from a given time (seek, not supported by standard libraries and deceivingly difficult to implement due to tempo changes and timings)
, downloading the songs, and changing the tempo.

Need to fix:
keys stuck down when pausing (sometimes), recording functionality, proper button updates on the web interface, better process management (sometimes a process gets stuck due to the API), tons of little bugs.

Need to add: Database support (to reduce memory overhead and launch time), Playlist support, input/output device selection, auto launch on startup, Google Assistant support (using IFTTT), instrument changer, secure connection (SSL), automated setup (GUI for config file).

If you want to try it out you can run the setu
