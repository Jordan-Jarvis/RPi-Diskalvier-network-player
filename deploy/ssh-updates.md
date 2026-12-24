# Update an existing Pi 3 over SSH

No SD-card work is needed. The updater installs the executable and website together under `/opt/disklavier/app/releases`. It does not replace the songs in `/srv/disklavier/music`, the database, `/var/lib/disklavier`, or `/etc/disklavier/player.env`. Only install release archives you built or trust: they run with the player's library, state, and MIDI permissions.

## One-time setup

Set up SSH public-key login for your Pi account. If you already have a key for this Pi, skip generation. Otherwise, create a dedicated key without overwriting an existing key:

```sh
ssh-keygen -t ed25519 -f ~/.ssh/disklavier_pi3_deploy
ssh-copy-id -i ~/.ssh/disklavier_pi3_deploy.pub pi3@disklavier-pi3.local
```

If `ssh-copy-id` isn't installed, you can append the **public** key over an interactive SSH connection:

```sh
ssh pi3@disklavier-pi3.local 'umask 077; mkdir -p ~/.ssh; cat >> ~/.ssh/authorized_keys' < ~/.ssh/disklavier_pi3_deploy.pub
```

Add the following entry to your SSH config, or adapt your existing entry. If you set a passphrase, load the key into your SSH agent before doing unattended updates (`ssh-add ~/.ssh/disklavier_pi3_deploy`).

```sshconfig
Host disklavier-pi3
    HostName disklavier-pi3.local
    User pi3
    IdentityFile ~/.ssh/disklavier_pi3_deploy
    IdentitiesOnly yes
```

From the checked-out repo, run `./deploy/bootstrap-pi.sh disklavier-pi3`. Type the Pi’s sudo password into your own terminal when prompted. This installs the release launcher, creates private persistent state for the service, and grants the deploy account passwordless sudo for **only** `systemctl restart disklavier.service`. It does not restart the existing player. The Pi needs `curl`, `flock` (util-linux), `python3`, and the existing Disklavier systemd install.

## Build, update, roll back

```sh
./deploy/build-release.sh /tmp/disklavier-release.tar.gz
./deploy/update-pi.sh disklavier-pi3 /tmp/disklavier-release.tar.gz
# If you need to switch back to the previous packaged release:
./deploy/update-pi.sh disklavier-pi3 --rollback
```

The build needs Node 22.12+ and either an ARM64 Linux host with Rust and ALSA development files, or a running ARM64 Lima build VM that mounts the checkout (`DISKLAVIER_BUILD_VM`, default `disklavier-build`). The updater uses SSH batch mode and refuses to switch while the player reports active or paused playback. Keep other controllers idle during the brief restart. The script verifies the build ID, the website, and that previously available MIDI output is still available. On failed checks it restores the previous selection and restarts it. During the **first** update, automatic rollback falls back to the original install; manual rollback requires two packaged releases. Sessions, the queue, and recent plays reset on restart; the password and volume settings persist.

## Diagnose an outage or recover a failed unit

```sh
ssh disklavier-pi3 'systemctl status disklavier.service --no-pager; journalctl -u disklavier.service -b -n 80 --no-pager'
curl -fsS --max-time 5 http://disklavier-pi3.local:8079/health
```

`systemctl` can show `active` while the service is still indexing the library. Wait for `Disklavier web player ready` in the journal. HTTP health confirms the website is up; it does not confirm playback or the piano. If the website loads but the piano is silent, look for **Paused** (press **Resume** to continue), then check **Settings → Connections**, the USB adapter, and the piano's power, MIDI IN cable and receive channel. A detected USB port does not prove the piano is receiving MIDI. The player retries a missing port or detected write failure without automatically resuming playback.

If the unit is `failed` or `inactive`, HTTP health is unreachable, and a previous packaged release exists, run `./deploy/update-pi.sh disklavier-pi3 --recover`. This requires the updated helper installed by `bootstrap-pi.sh`. It does not override the normal playback guard on an active or starting unit. The failed release stays on disk for inspection but is no longer offered as a rollback target. Use the journal to investigate before attempting recovery.

## Set or reset the player password

After the first successful release, run `ssh -t disklavier-pi3 sudo disklavier-passwd` while the piano is idle. Enter a new password at the private prompt. This briefly stops the service; it is not the SSH password. Then sign in from **Settings → Playback access**. The library stays open to browsers without a password. Password changes in Settings sign out other browsers.

Alternatively, for first-time setup, run `ssh -N -L 18079:127.0.0.1:8079 disklavier-pi3`, then open `http://127.0.0.1:18079` on your computer and create the password in Settings. Initial creation from an ordinary LAN page is disabled so a visitor cannot claim an unconfigured player. Use a password you don’t use elsewhere; the LAN site uses HTTP. Never port-forward it to the internet.

The old access-key setting is ignored by the updated player. Leave it in the root-only environment file until you're ready to retire the original fallback. Once that fallback is retired, remove the `DISKLAVIER_ACCESS_KEY` line with `sudoedit /etc/disklavier/player.env` without copying it anywhere.

## Add songs and collections from the website

Signed in, the **Library** page has **Upload MIDI** and **New collection**. Each collection page has **Add MIDI files** and **Rename**, and every song row has a **Move** button. Songs are saved as ordinary `.mid` files, one folder per collection, in the player's music folder (`/srv/disklavier/music`). Other devices that have the site open update on their own.

- Nothing is ever overwritten. A different song with the same name is saved as `Name (2).mid`, and the same file added twice is kept once.
- Only `.mid` and `.midi` files up to 8 MB that contain notes are accepted. Names are cleaned so nothing can leave the music folder.
- Only an empty collection can be deleted, and nothing in the site deletes songs. Renaming a collection renames its folder; moving a song moves its file and its star-rating file.
- It works when the library is read from files, as on this Pi. With a connected PostgreSQL catalog the library stays read-only, because renamed or moved files would no longer match its rows.

The player normally can't write to its music folder, so this needs a **one-time** step. Run `./deploy/bootstrap-pi.sh disklavier-pi3` again (it is safe to repeat), then install a release. The script gives the player's account ownership of the music folder and lets the service write there; it refuses to touch anything that isn't clearly a data folder. Afterwards **Settings → Library → Editing on this site** says **On**. If it says **Off**, the one-time step hasn't been applied yet.

Songs you add exist only on the Pi's SD card, so copy the library to your computer now and then:

```sh
rsync -a disklavier-pi3:/srv/disklavier/music/ ~/Documents/Disklavier-music-backup/
```

## Listen-test both volume controls

In **Settings → Volume**, **Acoustic piano** (25–100%) scales the velocity of new strikes on the piano receive channel; it is not a mute. **Generated sounds** (0–100%) scales MIDI channel volume on the other channels. The default acoustic receive channel is 1 (`DISKLAVIER_PIANO_CHANNEL`). These are MIDI controls, not hardware master-volume controls. If the Disklavier also routes channel 1 to its tone generator, the generated slider won't mute that copy; the control unit's routing needs to be verified on the piano. Start with a short familiar track, adjust one slider at a time, and test Stop.
