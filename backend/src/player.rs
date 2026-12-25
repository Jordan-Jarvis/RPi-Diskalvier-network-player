use crate::{
    catalog::Track,
    library::Library,
    midi::{self, Timeline},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::Instant,
};

#[derive(Clone, Debug, Serialize)]
pub struct OutputStatus {
    mode: &'static str,
    label: String,
    available: bool,
    error: Option<String>,
}

type MidiSink = dyn FnMut(&[u8]) -> Result<()> + Send;
type MidiConnector = dyn Fn() -> Result<(String, Box<MidiSink>)> + Send;

const MIDI_RETRY: Duration = Duration::from_secs(3);

struct Output {
    status: OutputStatus,
    sink: Box<MidiSink>,
    connector: Option<Box<MidiConnector>>,
}

impl Output {
    fn new(port: Option<&str>, prefix: Option<&str>) -> Self {
        let (query, is_prefix) = match (port, prefix) {
            // The previous release launcher passes both after resolving the prefix itself.
            (_, Some(prefix)) => (prefix, true),
            (Some(port), None) => (port, false),
            (None, None) => {
                return Self {
                    status: OutputStatus {
                        mode: "simulation",
                        label: "Preview output".into(),
                        available: true,
                        error: None,
                    },
                    sink: Box::new(|_| Ok(())),
                    connector: None,
                };
            }
        };
        let label = query.to_owned();
        #[cfg(feature = "midi-output")]
        let connector: Option<Box<MidiConnector>> = {
            let query = label.clone();
            Some(Box::new(move || connect(&query, is_prefix)))
        };
        #[cfg(not(feature = "midi-output"))]
        let connector = {
            let _ = is_prefix;
            None
        };
        let mut output = Self::unavailable(label, connector);
        if output.connector.is_some() {
            output.retry();
        } else {
            tracing::warn!(output = %output.status.label, "MIDI output configured but not supported by this build");
            output.status.error = Some("This build does not include MIDI output.".into());
        }
        output
    }

    fn unavailable(label: String, connector: Option<Box<MidiConnector>>) -> Self {
        Self {
            status: OutputStatus {
                mode: "midi",
                label,
                available: false,
                error: None,
            },
            sink: Box::new(|_| bail!("MIDI output is unavailable")),
            connector,
        }
    }

    fn retry(&mut self) -> bool {
        let Some(connector) = &self.connector else {
            return false;
        };
        match connector() {
            Ok((label, sink)) => {
                tracing::info!(output = %label, "MIDI output connected");
                self.sink = sink;
                self.status = OutputStatus {
                    mode: "midi",
                    label,
                    available: true,
                    error: None,
                };
                true
            }
            Err(err) => {
                let message = format!(
                    "{err}. Check the USB MIDI adapter and configured port; the player will retry. If any notes remain held, use the piano's local controls."
                );
                if self.status.error.as_deref() == Some(&message) {
                    return false;
                }
                tracing::warn!(%err, output = %self.status.label, "MIDI output unavailable; retrying");
                self.status.error = Some(message);
                true
            }
        }
    }
}

#[cfg(feature = "midi-output")]
fn connect(query: &str, is_prefix: bool) -> Result<(String, Box<MidiSink>)> {
    anyhow::ensure!(!query.is_empty(), "MIDI port name or prefix is empty");
    let midi =
        midir::MidiOutput::new("Disklavier Player").context("Could not open the MIDI system")?;
    let mut ports = midi.ports().into_iter().filter_map(|port| {
        let name = midi.port_name(&port).ok()?;
        let matches = if is_prefix {
            name.starts_with(query)
        } else {
            name == query
        };
        matches.then_some((port, name))
    });
    let (port, name) = ports
        .next()
        .context("Configured MIDI output was not found")?;
    anyhow::ensure!(
        ports.next().is_none(),
        "Configured MIDI output matches multiple ports"
    );
    let mut connection = midi
        .connect(&port, "Disklavier Player")
        .map_err(|err| anyhow::anyhow!("Could not connect to MIDI output: {err}"))?;
    Ok((
        name,
        Box::new(move |bytes| connection.send(bytes).context("MIDI send failed")),
    ))
}

pub fn list_ports() -> Result<()> {
    #[cfg(feature = "midi-output")]
    {
        let midi = midir::MidiOutput::new("Disklavier Player")?;
        for port in midi.ports() {
            println!("{}", midi.port_name(&port)?);
        }
        Ok(())
    }
    #[cfg(not(feature = "midi-output"))]
    bail!("rebuild with --features midi-output to list ports");
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Playing,
    Paused,
}

#[derive(Clone, Debug, Serialize)]
struct QueueEntry {
    id: u64,
    track: Track,
}

/// Whole collections are queued at once; the library is smaller than this.
const QUEUE_LIMIT: usize = 5_000;
/// Browsers receive only the next tracks with every status update, plus the total.
const QUEUE_VIEW: usize = 100;

/// A queued file that is missing or damaged. It is skipped so a playlist keeps going.
#[derive(Debug)]
struct Unreadable;

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("That file could not be read. Check the library and restart the service.")
    }
}

impl std::error::Error for Unreadable {}

fn shuffle_in_place<T>(items: &mut [T]) -> Result<()> {
    if items.len() < 2 {
        return Ok(());
    }
    let mut random = vec![0_u8; items.len() * 8];
    getrandom::fill(&mut random)
        .map_err(|err| anyhow::anyhow!("OS randomness unavailable: {err}"))?;
    // Fisher–Yates; with 64 random bits per swap the modulo bias is negligible.
    for i in (1..items.len()).rev() {
        let bytes: [u8; 8] = random[i * 8..(i + 1) * 8].try_into().expect("eight bytes");
        items.swap(i, (u64::from_le_bytes(bytes) % (i as u64 + 1)) as usize);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
struct Volume {
    acoustic: u8,
    generated: u8,
}

impl Default for Volume {
    fn default() -> Self {
        Self {
            acoustic: 100,
            generated: 100,
        }
    }
}

impl Volume {
    fn validate(self) -> Result<Self> {
        anyhow::ensure!(
            (25..=100).contains(&self.acoustic),
            "Acoustic volume must be 25–100%."
        );
        anyhow::ensure!(
            self.generated <= 100,
            "Generated sounds volume must be 0–100%."
        );
        Ok(self)
    }
}

fn scale(value: u8, percent: u8) -> u8 {
    ((u16::from(value) * u16::from(percent) + 50) / 100) as u8
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    status: Phase,
    track: Option<Track>,
    queue: Vec<QueueEntry>,
    queue_total: usize,
    recent: Vec<Track>,
    library_version: u64,
    position: f64,
    duration: f64,
    output: OutputStatus,
    volume: Volume,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Play {
        track_id: String,
    },
    Enqueue {
        track_id: String,
    },
    Remove {
        entry_id: u64,
    },
    Pause,
    Resume,
    Stop,
    Next,
    Clear,
    /// Replace the queue with a collection or search result, then start it.
    PlayAll {
        collection: Option<String>,
        q: Option<String>,
        #[serde(default)]
        shuffle: bool,
    },
    SetVolume {
        acoustic: Option<u8>,
        generated: Option<u8>,
    },
}

pub struct Request {
    command: Command,
    reply: oneshot::Sender<Result<Snapshot, String>>,
}

#[derive(Clone)]
pub struct Player {
    pub snapshots: watch::Receiver<Snapshot>,
    tx: mpsc::Sender<Request>,
}

impl Player {
    pub fn start(
        library: Library,
        port: Option<&str>,
        prefix: Option<&str>,
        shutdown: watch::Receiver<bool>,
        volume_path: PathBuf,
        piano_channel: u8,
    ) -> Result<Self> {
        let mut worker = Worker::new(
            library,
            Output::new(port, prefix),
            volume_path,
            piano_channel,
        );
        worker.volume = crate::state::read::<Volume>(&worker.volume_path)?
            .unwrap_or_default()
            .validate()?;
        let (state_tx, snapshots) = watch::channel(worker.snapshot());
        let (tx, rx) = mpsc::channel(32);
        tokio::spawn(worker.run(rx, state_tx, shutdown));
        Ok(Self { snapshots, tx })
    }

    pub async fn command(&self, command: Command) -> Result<Snapshot, String> {
        let (reply, response) = oneshot::channel();
        self.tx
            .try_send(Request { command, reply })
            .map_err(|_| "The piano is busy or the playback service is shutting down.")?;
        response
            .await
            .map_err(|_| "The playback service is unavailable.")?
    }
}

struct Active {
    timeline: Timeline,
    cursor: usize,
    offset: Duration,
    started: Option<Instant>,
}

impl Active {
    fn position(&self) -> Duration {
        (self.offset
            + self
                .started
                .map(|start| start.elapsed())
                .unwrap_or_default())
        .min(self.timeline.duration)
    }
}

struct Worker {
    library: Library,
    output: Output,
    active: Option<Active>,
    selected: Option<Track>,
    queue: VecDeque<QueueEntry>,
    next_entry_id: u64,
    recent: VecDeque<Track>,
    notes: [[bool; 128]; 16],
    used_channels: [bool; 16],
    volume_path: PathBuf,
    volume: Volume,
    piano_channel: u8,
    channel_levels: [u8; 16],
    adjusted_levels: [bool; 16],
}

impl Worker {
    fn new(library: Library, output: Output, volume_path: PathBuf, piano_channel: u8) -> Self {
        Self {
            library,
            output,
            active: None,
            selected: None,
            queue: VecDeque::new(),
            next_entry_id: 1,
            recent: VecDeque::new(),
            notes: [[false; 128]; 16],
            used_channels: [false; 16],
            volume_path,
            volume: Volume::default(),
            piano_channel,
            channel_levels: [100; 16],
            adjusted_levels: [false; 16],
        }
    }

    fn phase(&self) -> Phase {
        match &self.active {
            None => Phase::Idle,
            Some(a) if a.started.is_some() => Phase::Playing,
            _ => Phase::Paused,
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            status: self.phase(),
            track: self.selected.clone(),
            queue: self.queue.iter().take(QUEUE_VIEW).cloned().collect(),
            queue_total: self.queue.len(),
            recent: self.recent.iter().cloned().collect(),
            library_version: self.library.version(),
            position: self
                .active
                .as_ref()
                .map(|a| a.position().as_secs_f64())
                .unwrap_or_default(),
            duration: self
                .active
                .as_ref()
                .map(|a| a.timeline.duration.as_secs_f64())
                .or_else(|| self.selected.as_ref().map(|t| t.duration))
                .unwrap_or_default(),
            output: self.output.status.clone(),
            volume: self.volume,
        }
    }

    async fn run(
        mut self,
        mut rx: mpsc::Receiver<Request>,
        states: watch::Sender<Snapshot>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        let mut library_changes = self.library.subscribe();
        let mut update = tokio::time::interval(Duration::from_millis(400));
        update.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut retry = tokio::time::interval_at(Instant::now() + MIDI_RETRY, MIDI_RETRY);
        retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let deadline = self.active.as_ref().and_then(|a| {
                a.started.map(|start| {
                    let target = a
                        .timeline
                        .events
                        .get(a.cursor)
                        .map(|event| event.at)
                        .unwrap_or(a.timeline.duration);
                    start + target.saturating_sub(a.offset)
                })
            });
            tokio::select! {
                biased;
                _ = shutdown.changed() => break,
                request = rx.recv() => {
                    let Some(Request { command, reply }) = request else { break };
                    let before = self.phase();
                    let result = self.handle(command).await.map_err(|e| e.to_string());
                    let snapshot = self.snapshot();
                    if before != snapshot.status {
                        tracing::info!(from = ?before, to = ?snapshot.status, "Playback state changed after a control request");
                    }
                    states.send_replace(snapshot.clone());
                    let _ = reply.send(result.map(|_| snapshot));
                }
                _ = wait_for(deadline) => {
                    if let Err(err) = self.dispatch().await {
                        tracing::warn!(%err, "playback interrupted");
                        self.active = None;
                        states.send_replace(self.snapshot());
                    } else if !self.active.as_ref().is_some_and(|a| a.started.is_some()) || self.active.as_ref().is_some_and(|a| a.cursor == 0) {
                        states.send_replace(self.snapshot());
                    }
                }
                _ = library_changes.changed() => {
                    states.send_replace(self.snapshot());
                }
                _ = retry.tick(), if self.output.connector.is_some() => {
                    if !self.output.status.available && self.output.retry() {
                        states.send_replace(self.snapshot());
                    }
                }
                _ = update.tick() => {
                    if self.active.as_ref().is_some_and(|a| a.started.is_some()) { states.send_replace(self.snapshot()); }
                }
            }
        }
        let _ = self.release();
        self.active = None;
        states.send_replace(self.snapshot());
    }

    async fn handle(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Play { track_id } => self.begin(self.track(&track_id)?).await?,
            Command::Enqueue { track_id } => {
                anyhow::ensure!(
                    self.queue.len() < QUEUE_LIMIT,
                    "Queue is full ({QUEUE_LIMIT} tracks)."
                );
                let track = self.track(&track_id)?;
                let entry = self.entry(track);
                self.queue.push_back(entry);
            }
            Command::PlayAll {
                collection,
                q,
                shuffle,
            } => {
                anyhow::ensure!(self.output.status.available, "MIDI output is unavailable.");
                let query = q.as_deref().map(str::trim).unwrap_or_default();
                anyhow::ensure!(
                    query.chars().count() <= 120,
                    "Search is limited to 120 characters."
                );
                let catalog = self.library.snapshot();
                if let Some(id) = collection.as_deref() {
                    anyhow::ensure!(
                        catalog.collections.iter().any(|c| c.id == id),
                        "That collection is no longer available."
                    );
                }
                // The same order the website lists; nothing changes until the list is valid.
                let (found, _) = catalog.browse(collection.as_deref(), query, 0, usize::MAX);
                let mut tracks: Vec<Track> = found.into_iter().cloned().collect();
                anyhow::ensure!(!tracks.is_empty(), "There are no tracks to play.");
                if shuffle {
                    shuffle_in_place(&mut tracks)?;
                }
                tracks.truncate(QUEUE_LIMIT);
                self.queue = tracks.into_iter().map(|track| self.entry(track)).collect();
                self.next().await?;
            }
            Command::Remove { entry_id } => {
                let index = self
                    .queue
                    .iter()
                    .position(|entry| entry.id == entry_id)
                    .context("That queue item is no longer available.")?;
                self.queue.remove(index);
            }
            Command::Clear => self.queue.clear(),
            Command::Pause => {
                if let Some(a) = &mut self.active
                    && a.started.is_some()
                {
                    a.offset = a.position();
                    a.started = None;
                    self.release()?;
                }
            }
            Command::Resume => {
                anyhow::ensure!(self.output.status.available, "MIDI output is unavailable.");
                if let Some(a) = &mut self.active {
                    a.started.get_or_insert_with(Instant::now);
                } else if let Some(track) = self.selected.clone() {
                    self.begin(track).await?;
                } else {
                    self.next().await?;
                }
            }
            Command::Stop => {
                self.active = None;
                self.release()?;
            }
            Command::Next => self.next().await?,
            Command::SetVolume {
                acoustic,
                generated,
            } => {
                anyhow::ensure!(
                    acoustic.is_some() || generated.is_some(),
                    "Choose a volume to change."
                );
                let volume = Volume {
                    acoustic: acoustic.unwrap_or(self.volume.acoustic),
                    generated: generated.unwrap_or(self.volume.generated),
                }
                .validate()?;
                if volume != self.volume {
                    let path = self.volume_path.clone();
                    tokio::task::spawn_blocking(move || crate::state::save(&path, &volume))
                        .await?
                        .map_err(|err| {
                            tracing::warn!(%err, "unable to save volume");
                            anyhow::anyhow!("Could not save the volume settings.")
                        })?;
                    let generated_changed = volume.generated != self.volume.generated;
                    self.volume = volume;
                    if generated_changed {
                        for ch in 0..16 {
                            if ch != self.piano_channel
                                && self.used_channels[ch as usize]
                                && let Err(err) = self.apply_channel_volume(ch)
                            {
                                let _ = self.release();
                                return self.output_failed(err);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn entry(&mut self, track: Track) -> QueueEntry {
        let id = self.next_entry_id;
        self.next_entry_id += 1;
        QueueEntry { id, track }
    }

    fn track(&self, id: &str) -> Result<Track> {
        self.library
            .snapshot()
            .get(id)
            .cloned()
            .context("Track was not found in this library.")
    }

    async fn begin(&mut self, track: Track) -> Result<()> {
        anyhow::ensure!(self.output.status.available, "MIDI output is unavailable.");
        self.active = None;
        self.release()?;
        let catalog = self.library.snapshot();
        // The file may have moved since this song was queued; the catalog knows where it is now.
        let track = catalog.get(&track.id).cloned().unwrap_or(track);
        let root = catalog.root.clone();
        let path = root.join(&track.path);
        let timeline = tokio::task::spawn_blocking(move || {
            let path = path.canonicalize()?;
            anyhow::ensure!(
                path.starts_with(root) && path.is_file(),
                "invalid library path"
            );
            let timeline = midi::read(&path)?;
            anyhow::ensure!(
                !timeline.events.is_empty() && timeline.duration > Duration::ZERO,
                "no timed MIDI events"
            );
            Ok::<_, anyhow::Error>(timeline)
        })
        .await?
        .map_err(|err| {
            tracing::warn!(%err, "unable to read selected track");
            anyhow::Error::new(Unreadable)
        })?;
        self.recent.retain(|t| t.id != track.id);
        self.recent.push_front(track.clone());
        self.recent.truncate(8);
        self.selected = Some(track.clone());
        self.active = Some(Active {
            timeline,
            cursor: 0,
            offset: Duration::ZERO,
            started: Some(Instant::now()),
        });
        Ok(())
    }

    async fn next(&mut self) -> Result<()> {
        if self.queue.is_empty() {
            self.active = None;
            self.release()?;
            return Ok(());
        }
        anyhow::ensure!(self.output.status.available, "MIDI output is unavailable.");
        while let Some(entry) = self.queue.front().cloned() {
            match self.begin(entry.track).await {
                Ok(()) => {
                    self.queue.pop_front();
                    return Ok(());
                }
                // A missing or damaged file must not stop the rest of a playlist.
                Err(err) if err.is::<Unreadable>() => {
                    self.queue.pop_front();
                }
                Err(err) => return Err(err),
            }
        }
        self.active = None;
        self.release()?;
        bail!("The queued tracks could not be read. Check the library and restart the service.")
    }

    async fn dispatch(&mut self) -> Result<()> {
        let Some(a) = &mut self.active else {
            return Ok(());
        };
        if let Some(event) = a.timeline.events.get(a.cursor) {
            let mut bytes = event.bytes.clone();
            a.cursor += 1;
            if let Err(err) = self.send_event(&mut bytes) {
                let _ = self.release();
                return self.output_failed(err);
            }
        } else {
            self.active = None;
            self.release()?;
            self.next().await?;
        }
        Ok(())
    }

    fn apply_channel_volume(&mut self, ch: u8) -> Result<()> {
        let index = ch as usize;
        (self.output.sink)(&[
            0xb0 | ch,
            7,
            scale(self.channel_levels[index], self.volume.generated),
        ])?;
        self.adjusted_levels[index] = self.volume.generated != 100;
        Ok(())
    }

    fn send_event(&mut self, bytes: &mut [u8]) -> Result<()> {
        let ch = bytes[0] & 0x0f;
        let index = ch as usize;
        match bytes {
            [status, _, velocity]
                if ch == self.piano_channel && *status & 0xf0 == 0x90 && *velocity != 0 =>
            {
                *velocity = scale(*velocity, self.volume.acoustic).max(1);
            }
            [status, 7, value] if ch != self.piano_channel && *status & 0xf0 == 0xb0 => {
                self.channel_levels[index] = *value;
                *value = scale(*value, self.volume.generated);
                self.adjusted_levels[index] = self.volume.generated != 100;
            }
            _ => {
                if ch != self.piano_channel
                    && self.volume.generated != 100
                    && !self.adjusted_levels[index]
                {
                    self.apply_channel_volume(ch)?;
                }
            }
        }
        self.track_note(bytes);
        (self.output.sink)(bytes)
    }

    fn track_note(&mut self, bytes: &[u8]) {
        let channel = (bytes[0] & 0x0f) as usize;
        self.used_channels[channel] = true;
        match bytes {
            [status, note, velocity] if status & 0xf0 == 0x90 => {
                self.notes[channel][*note as usize] = *velocity != 0
            }
            [status, note, _] if status & 0xf0 == 0x80 => {
                self.notes[channel][*note as usize] = false
            }
            _ => {}
        }
    }

    fn release(&mut self) -> Result<()> {
        let mut error = None;
        let sink = &mut self.output.sink;
        for (channel, used) in self.used_channels.iter_mut().enumerate() {
            if !*used {
                continue;
            }
            let ch = channel as u8;
            // Sustain, sostenuto and hold 2 off, explicit note-offs, then all-notes-off.
            for cc in [64, 66, 69] {
                if let Err(e) = sink(&[0xb0 | ch, cc, 0]) {
                    error = Some(e);
                }
            }
            for (note, active) in self.notes[channel].iter_mut().enumerate() {
                if *active {
                    if let Err(e) = sink(&[0x80 | ch, note as u8, 0]) {
                        error = Some(e);
                    }
                    *active = false;
                }
            }
            if let Err(e) = sink(&[0xb0 | ch, 123, 0]) {
                error = Some(e);
            }
            if self.adjusted_levels[channel] {
                if let Err(e) = sink(&[0xb0 | ch, 7, self.channel_levels[channel]]) {
                    error = Some(e);
                }
                self.adjusted_levels[channel] = false;
            }
            *used = false;
        }
        if let Some(err) = error {
            return self.output_failed(err);
        }
        Ok(())
    }

    fn output_failed(&mut self, err: anyhow::Error) -> Result<()> {
        tracing::error!(%err, "MIDI device unavailable");
        self.active = None;
        self.output.status.available = false;
        self.output.sink = Box::new(|_| bail!("MIDI output is unavailable"));
        self.output.status.error = Some("MIDI delivery failed. Check the adapter; the player will retry without restarting playback. If notes remain held, use the piano's local controls.".into());
        bail!("MIDI output failed; check the connection.")
    }
}

async fn wait_for(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    } else {
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use std::sync::{Arc, Mutex};

    #[tokio::test(start_paused = true)]
    async fn missing_midi_output_is_retried_without_starting_playback() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::new(Catalog::scan(tmp.path()).unwrap());
        let attempts = Arc::new(Mutex::new(0));
        let calls = attempts.clone();
        let sent = Arc::new(Mutex::new(0));
        let messages = sent.clone();
        let connector: Box<MidiConnector> = Box::new(move || {
            let mut calls = calls.lock().unwrap();
            *calls += 1;
            if *calls < 3 {
                bail!("Adapter missing");
            }
            let messages = messages.clone();
            Ok((
                "USB Midi 21:0".into(),
                Box::new(move |_| {
                    *messages.lock().unwrap() += 1;
                    Ok(())
                }),
            ))
        });
        let mut output = Output::unavailable("USB Midi".into(), Some(connector));
        assert!(output.retry());
        assert!(!output.status.available);
        let worker = Worker::new(library, output, tmp.path().join("volume.json"), 0);
        let (states, mut snapshots) = watch::channel(worker.snapshot());
        let (_tx, rx) = mpsc::channel(1);
        let (stop, shutdown) = watch::channel(false);
        let task = tokio::spawn(worker.run(rx, states, shutdown));
        let state =
            tokio::time::timeout(MIDI_RETRY * 3, snapshots.wait_for(|s| s.output.available))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(state.output.label, "USB Midi 21:0");
        assert!(state.output.error.is_none());
        assert_eq!(state.status, Phase::Idle);
        drop(state);
        stop.send(true).unwrap();
        task.await.unwrap();
        assert_eq!(*sent.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn controls_are_independent_and_saved_without_emitting_midi_while_idle() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::new(Catalog::scan(tmp.path()).unwrap());
        let sent = Arc::new(Mutex::new(Vec::new()));
        let messages = sent.clone();
        let mut out = Output::new(None, None);
        out.sink = Box::new(move |m| {
            messages.lock().unwrap().push(m.to_vec());
            Ok(())
        });
        let path = tmp.path().join("volume.json");
        let mut worker = Worker::new(library, out, path.clone(), 0);
        worker
            .handle(Command::SetVolume {
                acoustic: Some(50),
                generated: None,
            })
            .await
            .unwrap();
        worker
            .handle(Command::SetVolume {
                acoustic: None,
                generated: Some(0),
            })
            .await
            .unwrap();
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(
            crate::state::read::<Volume>(&path).unwrap().unwrap(),
            Volume {
                acoustic: 50,
                generated: 0
            }
        );
        worker.send_event(&mut [0x90, 60, 90]).unwrap();
        worker.send_event(&mut [0x90, 61, 1]).unwrap();
        worker.send_event(&mut [0x90, 60, 0]).unwrap();
        worker.send_event(&mut [0xb1, 7, 85]).unwrap();
        worker.send_event(&mut [0x91, 60, 90]).unwrap();
        worker
            .handle(Command::SetVolume {
                acoustic: None,
                generated: Some(50),
            })
            .await
            .unwrap();
        assert_eq!(
            *sent.lock().unwrap(),
            [
                vec![0x90, 60, 45],
                vec![0x90, 61, 1],
                vec![0x90, 60, 0],
                vec![0xb1, 7, 0],
                vec![0x91, 60, 90],
                vec![0xb1, 7, 43]
            ]
        );
        worker.release().unwrap();
        assert_eq!(sent.lock().unwrap().last().unwrap(), &[0xb1, 7, 85]);
    }

    #[tokio::test(start_paused = true)]
    async fn pause_interrupts_long_rest_and_releases_notes_and_pedals() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::new(Catalog::scan(tmp.path()).unwrap());
        let sent = Arc::new(Mutex::new(Vec::new()));
        let messages = sent.clone();
        let mut out = Output::new(None, None);
        out.sink = Box::new(move |m| {
            messages.lock().unwrap().push(m.to_vec());
            Ok(())
        });
        let mut worker = Worker::new(library, out, tmp.path().join("volume.json"), 0);
        let track = Track {
            id: "t".into(),
            title: "Long rest".into(),
            collection_id: "c".into(),
            collection: "Test".into(),
            duration: 120.,
            bpm: 120,
            rating: None,
            play_count: None,
            path: "none".into(),
        };
        worker.selected = Some(track.clone());
        worker.active = Some(Active {
            timeline: Timeline {
                events: vec![
                    midi::Event {
                        at: Duration::ZERO,
                        bytes: vec![0x90, 60, 90],
                    },
                    midi::Event {
                        at: Duration::from_secs(120),
                        bytes: vec![0x80, 60, 0],
                    },
                ],
                duration: Duration::from_secs(120),
                bpm: 120,
            },
            cursor: 0,
            offset: Duration::ZERO,
            started: Some(Instant::now()),
        });
        worker.dispatch().await.unwrap();
        let (tx, rx) = mpsc::channel(4);
        let (states, state_rx) = watch::channel(worker.snapshot());
        let (shutdown, stop) = watch::channel(false);
        let task = tokio::spawn(worker.run(rx, states, stop));
        let client = Player {
            snapshots: state_rx,
            tx,
        };
        let start = Instant::now();
        let status = client.command(Command::Pause).await.unwrap();
        assert_eq!(status.status, Phase::Paused);
        assert!(Instant::now() - start < Duration::from_secs(1));
        assert!(sent.lock().unwrap().contains(&vec![0xb0, 64, 0]));
        assert!(sent.lock().unwrap().contains(&vec![0x80, 60, 0]));
        assert_eq!(
            client.command(Command::Stop).await.unwrap().status,
            Phase::Idle
        );
        shutdown.send(true).unwrap();
        task.await.unwrap();
    }

    fn library(folders: &[(&str, &[&str])]) -> (tempfile::TempDir, Library) {
        let music = tempfile::tempdir().unwrap();
        // One note: on at the start, off after a quarter note.
        let notes = [0, 0x90, 60, 90, 0x60, 0x80, 60, 0, 0, 0xff, 0x2f, 0];
        for (folder, names) in folders {
            std::fs::create_dir_all(music.path().join(folder)).unwrap();
            for name in *names {
                std::fs::write(
                    music.path().join(folder).join(format!("{name}.mid")),
                    crate::midi::tests::fixture(&[&notes]),
                )
                .unwrap();
            }
        }
        let library = Library::new(Catalog::scan(music.path()).unwrap());
        (music, library)
    }

    fn worker_for(library: &Library, state: &tempfile::TempDir) -> Worker {
        Worker::new(
            library.clone(),
            Output::new(None, None),
            state.path().join("volume.json"),
            0,
        )
    }

    fn collection_id(catalog: &Catalog, name: &str) -> String {
        catalog
            .collections
            .iter()
            .find(|c| c.name == name)
            .unwrap()
            .id
            .clone()
    }

    /// Track IDs in the order the website lists a collection.
    fn listed(catalog: &Catalog, collection: &str) -> Vec<String> {
        catalog
            .browse(Some(collection), "", 0, usize::MAX)
            .0
            .iter()
            .map(|t| t.id.clone())
            .collect()
    }

    fn play_all(collection: &str, shuffle: bool) -> Command {
        Command::PlayAll {
            collection: Some(collection.into()),
            q: None,
            shuffle,
        }
    }

    #[tokio::test]
    async fn play_all_starts_the_first_track_queues_the_rest_and_plays_them_through() {
        let (_music, library) =
            library(&[("Carols", &["a", "b", "c", "d"]), ("Jazz", &["e", "f"])]);
        let catalog = library.snapshot();
        let state = tempfile::tempdir().unwrap();
        let mut worker = worker_for(&library, &state);
        let carols = collection_id(&catalog, "Carols");
        let order = listed(&catalog, &carols);
        assert_eq!(order.len(), 4);

        // An older queue is replaced, not extended.
        let jazz = collection_id(&catalog, "Jazz");
        let stale = listed(&catalog, &jazz).remove(0);
        worker
            .handle(Command::Enqueue { track_id: stale })
            .await
            .unwrap();
        worker.handle(play_all(&carols, false)).await.unwrap();

        let snapshot = worker.snapshot();
        assert_eq!(snapshot.status, Phase::Playing);
        assert_eq!(snapshot.track.as_ref().unwrap().id, order[0]);
        let queued: Vec<_> = snapshot.queue.iter().map(|e| e.track.id.clone()).collect();
        assert_eq!(queued, order[1..]);
        assert_eq!(snapshot.queue_total, 3);
        let mut entry_ids: Vec<_> = snapshot.queue.iter().map(|e| e.id).collect();
        entry_ids.dedup();
        assert_eq!(entry_ids.len(), 3);

        // Every track follows the one before it, then playback goes idle.
        let mut played = vec![order[0].clone()];
        for _ in 0..40 {
            if worker.active.is_none() {
                break;
            }
            worker.dispatch().await.unwrap();
            let current = worker.selected.as_ref().unwrap().id.clone();
            if played.last() != Some(&current) {
                played.push(current);
            }
        }
        assert_eq!(played, order);
        assert_eq!(worker.snapshot().status, Phase::Idle);
        assert!(worker.queue.is_empty());
    }

    #[tokio::test]
    async fn shuffle_plays_each_track_once_in_a_different_order() {
        let names: Vec<String> = (1..=12).map(|n| format!("song{n:02}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_music, library) = library(&[("Many", &names)]);
        let catalog = library.snapshot();
        let state = tempfile::tempdir().unwrap();
        let mut worker = worker_for(&library, &state);
        let many = collection_id(&catalog, "Many");
        let listed_order = listed(&catalog, &many);
        let mut sorted = listed_order.clone();
        sorted.sort();

        let mut orders = Vec::new();
        for _ in 0..4 {
            worker.handle(play_all(&many, true)).await.unwrap();
            let mut order = vec![worker.selected.as_ref().unwrap().id.clone()];
            order.extend(worker.queue.iter().map(|e| e.track.id.clone()));
            let mut check = order.clone();
            check.sort();
            assert_eq!(check, sorted, "every track appears exactly once");
            orders.push(order);
        }
        assert!(orders.iter().any(|order| *order != listed_order));
        assert!(orders.windows(2).any(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn shuffle_keeps_every_item_and_handles_tiny_lists() {
        let mut none: Vec<u8> = Vec::new();
        shuffle_in_place(&mut none).unwrap();
        let mut one = vec![7];
        shuffle_in_place(&mut one).unwrap();
        assert_eq!(one, [7]);
        let mut many: Vec<u32> = (0..500).collect();
        shuffle_in_place(&mut many).unwrap();
        assert_ne!(many, (0..500).collect::<Vec<_>>());
        many.sort();
        assert_eq!(many, (0..500).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn search_results_can_be_played_and_bad_requests_keep_the_queue() {
        let (_music, library) = library(&[("Carols", &["a", "b"]), ("Jazz", &["e", "f", "g"])]);
        let state = tempfile::tempdir().unwrap();
        let mut worker = worker_for(&library, &state);
        worker
            .handle(Command::PlayAll {
                collection: None,
                q: Some("  jazz ".into()),
                shuffle: false,
            })
            .await
            .unwrap();
        assert_eq!(worker.snapshot().queue_total, 2);
        assert_eq!(worker.selected.as_ref().unwrap().collection, "Jazz");

        let before: Vec<_> = worker.queue.iter().map(|e| e.id).collect();
        for command in [
            Command::PlayAll {
                collection: Some("folder-missing".into()),
                q: None,
                shuffle: false,
            },
            Command::PlayAll {
                collection: None,
                q: Some("no such piece anywhere".into()),
                shuffle: true,
            },
            Command::PlayAll {
                collection: None,
                q: Some("x".repeat(121)),
                shuffle: false,
            },
        ] {
            assert!(worker.handle(command).await.is_err());
        }
        assert_eq!(
            worker.queue.iter().map(|e| e.id).collect::<Vec<_>>(),
            before
        );
        assert_eq!(worker.snapshot().status, Phase::Playing);

        // No query and no collection means the whole library.
        worker
            .handle(Command::PlayAll {
                collection: None,
                q: None,
                shuffle: true,
            })
            .await
            .unwrap();
        assert_eq!(worker.snapshot().queue_total, 4);
    }

    #[tokio::test]
    async fn a_damaged_file_is_skipped_at_the_start_and_in_the_middle_of_a_playlist() {
        let (music, library) = library(&[("Carols", &["a", "b", "c", "d"])]);
        let catalog = library.snapshot();
        let state = tempfile::tempdir().unwrap();
        let mut worker = worker_for(&library, &state);
        let carols = collection_id(&catalog, "Carols");
        let order = listed(&catalog, &carols);
        let damage = |id: &str| {
            let track = catalog.get(id).unwrap();
            std::fs::write(music.path().join(&track.path), b"not midi").unwrap();
        };
        damage(&order[0]);
        damage(&order[2]);

        worker.handle(play_all(&carols, false)).await.unwrap();
        assert_eq!(worker.selected.as_ref().unwrap().id, order[1]);
        // The damaged third track is still queued; it is passed over when it comes up.
        assert_eq!(worker.snapshot().queue_total, 2);

        // When the second track ends, the damaged third is passed over for the fourth.
        let mut reached_last = false;
        for _ in 0..10 {
            worker.dispatch().await.unwrap();
            if worker.selected.as_ref().unwrap().id == order[3] {
                reached_last = true;
                break;
            }
        }
        assert!(reached_last);
        assert!(worker.queue.is_empty());
        assert_eq!(worker.snapshot().status, Phase::Playing);

        // If nothing left can be read, playback stops with a message.
        damage(&order[3]);
        worker
            .handle(Command::Enqueue {
                track_id: order[3].clone(),
            })
            .await
            .unwrap();
        let err = worker.handle(Command::Next).await.unwrap_err();
        assert!(err.to_string().contains("could not be read"));
        assert_eq!(worker.snapshot().status, Phase::Idle);
        assert!(worker.queue.is_empty());
    }

    #[tokio::test]
    async fn large_queues_are_counted_but_only_the_next_tracks_are_published() {
        let (_music, library) = library(&[("Carols", &["a"])]);
        let catalog = library.snapshot();
        let state = tempfile::tempdir().unwrap();
        let mut worker = worker_for(&library, &state);
        let track = catalog.tracks[0].clone();
        worker.queue = (0..QUEUE_LIMIT as u64)
            .map(|id| QueueEntry {
                id,
                track: track.clone(),
            })
            .collect();
        let snapshot = worker.snapshot();
        assert_eq!(snapshot.queue.len(), QUEUE_VIEW);
        assert_eq!(snapshot.queue_total, QUEUE_LIMIT);
        assert_eq!(snapshot.queue[0].id, 0);
        let err = worker
            .handle(Command::Enqueue {
                track_id: track.id.clone(),
            })
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Queue is full"));
    }

    #[tokio::test]
    async fn queued_songs_still_play_after_their_files_move_or_their_collection_is_renamed() {
        let (_music, library) = library(&[("Carols", &["a", "b"]), ("Jazz", &["c"])]);
        let catalog = library.snapshot();
        let state = tempfile::tempdir().unwrap();
        let mut worker = worker_for(&library, &state);
        let carols = collection_id(&catalog, "Carols");
        let jazz = collection_id(&catalog, "Jazz");
        let order = listed(&catalog, &carols);
        for id in &order {
            worker
                .handle(Command::Enqueue {
                    track_id: id.clone(),
                })
                .await
                .unwrap();
        }
        library.move_track(&order[0], &jazz).await.unwrap();
        library
            .rename_collection(&carols, "Winter Carols")
            .await
            .unwrap();

        // The first was moved to Jazz, the second sits in the renamed folder: both still play.
        worker.handle(Command::Next).await.unwrap();
        assert_eq!(worker.selected.as_ref().unwrap().id, order[0]);
        assert_eq!(worker.selected.as_ref().unwrap().collection, "Jazz");
        assert_eq!(worker.snapshot().status, Phase::Playing);
        worker.handle(Command::Next).await.unwrap();
        assert_eq!(worker.selected.as_ref().unwrap().id, order[1]);
        assert_eq!(
            worker.selected.as_ref().unwrap().collection,
            "Winter Carols"
        );
        assert_eq!(worker.snapshot().status, Phase::Playing);
        assert_eq!(worker.snapshot().library_version, 2);
    }

    #[tokio::test]
    async fn open_pages_are_told_when_the_library_changes() {
        let (_music, library) = library(&[("Carols", &["a"])]);
        let state = tempfile::tempdir().unwrap();
        let worker = worker_for(&library, &state);
        let (requests, rx) = mpsc::channel(4); // kept open so the worker keeps running
        let (states, mut published) = watch::channel(worker.snapshot());
        let (shutdown, stop) = watch::channel(false);
        let task = tokio::spawn(worker.run(rx, states, stop));
        assert_eq!(published.borrow().library_version, 0);

        library.create_collection("Party Mix").await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(2),
            published.wait_for(|snapshot| snapshot.library_version == 1),
        )
        .await
        .expect("the change is published")
        .unwrap();

        shutdown.send(true).unwrap();
        task.await.unwrap();
        drop(requests);
    }
}
