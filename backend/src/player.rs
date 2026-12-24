use crate::{
    catalog::{Catalog, Track},
    midi::{self, Timeline},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf, sync::Arc, time::Duration};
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

struct Output {
    status: OutputStatus,
    sink: Box<MidiSink>,
}

impl Output {
    fn new(port: Option<&str>) -> Self {
        match port {
            None => Self {
                status: OutputStatus {
                    mode: "simulation",
                    label: "Preview output".into(),
                    available: true,
                    error: None,
                },
                sink: Box::new(|_| Ok(())),
            },
            Some(query) => {
                let create = || -> Result<Self> {
                    #[cfg(feature = "midi-output")]
                    {
                        let midi = midir::MidiOutput::new("Disklavier Player")?;
                        let matches: Vec<_> = midi
                            .ports()
                            .into_iter()
                            .filter_map(|port| {
                                let name = midi.port_name(&port).ok()?;
                                (name == query).then_some((port, name))
                            })
                            .collect();
                        anyhow::ensure!(
                            matches.len() == 1,
                            "expected one exact MIDI port match; run list-ports"
                        );
                        let (port, name) = matches.into_iter().next().unwrap();
                        let mut connection =
                            midi.connect(&port, "Disklavier Player").map_err(|e| {
                                anyhow::anyhow!("could not connect to MIDI output: {e}")
                            })?;
                        Ok(Self {
                            status: OutputStatus {
                                mode: "midi",
                                label: name,
                                available: true,
                                error: None,
                            },
                            sink: Box::new(move |bytes| {
                                connection.send(bytes).context("MIDI send failed")
                            }),
                        })
                    }
                    #[cfg(not(feature = "midi-output"))]
                    bail!("this build does not include the midi-output feature");
                };
                create().unwrap_or_else(|error| Self {
                    status: OutputStatus {
                        mode: "midi",
                        label: query.into(),
                        available: false,
                        error: Some(error.to_string()),
                    },
                    sink: Box::new(|_| bail!("MIDI output is unavailable")),
                })
            }
        }
    }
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
    recent: Vec<Track>,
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
        catalog: Arc<Catalog>,
        port: Option<&str>,
        shutdown: watch::Receiver<bool>,
        volume_path: PathBuf,
        piano_channel: u8,
    ) -> Result<Self> {
        let mut worker = Worker::new(catalog, Output::new(port), volume_path, piano_channel);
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
    catalog: Arc<Catalog>,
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
    fn new(catalog: Arc<Catalog>, output: Output, volume_path: PathBuf, piano_channel: u8) -> Self {
        Self {
            catalog,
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

    fn snapshot(&self) -> Snapshot {
        let status = match &self.active {
            None => Phase::Idle,
            Some(a) if a.started.is_some() => Phase::Playing,
            _ => Phase::Paused,
        };
        Snapshot {
            status,
            track: self.selected.clone(),
            queue: self.queue.iter().cloned().collect(),
            recent: self.recent.iter().cloned().collect(),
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
        let mut update = tokio::time::interval(Duration::from_millis(400));
        update.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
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
                    let result = self.handle(command).await.map_err(|e| e.to_string());
                    let snapshot = self.snapshot();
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
                anyhow::ensure!(self.queue.len() < 100, "Queue is full (100 tracks).");
                let track = self.track(&track_id)?;
                self.queue.push_back(QueueEntry {
                    id: self.next_entry_id,
                    track,
                });
                self.next_entry_id += 1;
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

    fn track(&self, id: &str) -> Result<Track> {
        self.catalog
            .get(id)
            .cloned()
            .context("Track was not found in this library.")
    }

    async fn begin(&mut self, track: Track) -> Result<()> {
        anyhow::ensure!(self.output.status.available, "MIDI output is unavailable.");
        self.active = None;
        self.release()?;
        let root = self.catalog.root.clone();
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
            anyhow::anyhow!(
                "That file could not be read. Check the library and restart the service."
            )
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
        if let Some(entry) = self.queue.front().cloned() {
            self.begin(entry.track).await?;
            self.queue.pop_front();
        } else {
            self.active = None;
            self.release()?;
        }
        Ok(())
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
        self.output.status.error = Some("MIDI delivery failed. Check the adapter and restart the player. If notes remain held, use the piano's local controls.".into());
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
    use std::sync::Mutex;

    #[tokio::test]
    async fn controls_are_independent_and_saved_without_emitting_midi_while_idle() {
        let tmp = tempfile::tempdir().unwrap();
        let catalog = Arc::new(Catalog::scan(tmp.path()).unwrap());
        let sent = Arc::new(Mutex::new(Vec::new()));
        let messages = sent.clone();
        let mut out = Output::new(None);
        out.sink = Box::new(move |m| {
            messages.lock().unwrap().push(m.to_vec());
            Ok(())
        });
        let path = tmp.path().join("volume.json");
        let mut worker = Worker::new(catalog, out, path.clone(), 0);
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
        let catalog = Arc::new(Catalog::scan(tmp.path()).unwrap());
        let sent = Arc::new(Mutex::new(Vec::new()));
        let messages = sent.clone();
        let mut out = Output::new(None);
        out.sink = Box::new(move |m| {
            messages.lock().unwrap().push(m.to_vec());
            Ok(())
        });
        let mut worker = Worker::new(catalog, out, tmp.path().join("volume.json"), 0);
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
}
