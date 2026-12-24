use anyhow::{Context, Result, bail};
use midly::{Format, MetaMessage, Smf, Timing, TrackEventKind, live::LiveEvent};
use std::{fs, io::Read, path::Path, time::Duration};

pub(crate) const FILE_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub struct Event {
    pub at: Duration,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct Timeline {
    pub events: Vec<Event>,
    pub duration: Duration,
    pub bpm: u32,
}

pub(crate) struct Metadata {
    pub duration: Duration,
    pub bpm: u32,
    pub has_channel_events: bool,
}

pub fn read(path: &Path) -> Result<Timeline> {
    parse(&read_bytes(path)?)
}

pub(crate) fn inspect(path: &Path) -> Result<Metadata> {
    analyze(&read_bytes(path)?, false).map(|(metadata, _)| metadata)
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(FILE_LIMIT + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > FILE_LIMIT {
        bail!("MIDI file exceeds the 8 MiB limit");
    }
    Ok(data)
}

pub(crate) fn parse(data: &[u8]) -> Result<Timeline> {
    let (metadata, events) = analyze(data, true)?;
    Ok(Timeline {
        events,
        duration: metadata.duration,
        bpm: metadata.bpm,
    })
}

fn analyze(data: &[u8], playback: bool) -> Result<(Metadata, Vec<Event>)> {
    let smf = Smf::parse(data).context("invalid Standard MIDI File")?;
    let Timing::Metrical(resolution) = smf.header.timing else {
        bail!("SMPTE timing is not supported yet")
    };
    let ppqn = u128::from(resolution.as_int());
    if ppqn == 0 || smf.header.format == Format::Sequential || smf.tracks.is_empty() {
        bail!("expected a Type 0 or Type 1 MIDI file with metrical timing and a track");
    }
    let mut merged = Vec::new();
    let mut end_tick = 0;
    let mut has_channel_events = false;
    for (track_index, track) in smf.tracks.iter().enumerate() {
        let mut tick = 0_u64;
        for (order, event) in track.iter().enumerate() {
            tick += u64::from(event.delta.as_int());
            match event.kind {
                TrackEventKind::Meta(MetaMessage::Tempo(value)) if value.as_int() > 0 => {
                    merged.push((tick, track_index, order, event.kind));
                }
                TrackEventKind::Midi { .. } => {
                    has_channel_events = true;
                    if playback {
                        merged.push((tick, track_index, order, event.kind));
                    }
                }
                // Do not forward vendor-specific SysEx/escape or file metadata.
                _ => {}
            }
        }
        end_tick = end_tick.max(tick);
    }
    merged.sort_unstable_by_key(|&(tick, track, order, _)| (tick, track, order));
    let mut position = 0_u64;
    let mut nanos_scaled = 0_u128;
    let mut tempo = 500_000_u32;
    let mut initial_tempo = tempo;
    let mut events = Vec::new();
    for (tick, _, _, kind) in merged {
        nanos_scaled += u128::from(tick - position) * u128::from(tempo) * 1000;
        position = tick;
        match kind {
            TrackEventKind::Meta(MetaMessage::Tempo(value)) if value.as_int() > 0 => {
                tempo = value.as_int();
                if tick == 0 {
                    initial_tempo = tempo;
                }
            }
            TrackEventKind::Midi { channel, message } => {
                let mut bytes = Vec::with_capacity(3);
                LiveEvent::Midi { channel, message }.write_std(&mut bytes)?;
                events.push(Event {
                    at: as_duration(nanos_scaled / ppqn)?,
                    bytes,
                });
            }
            _ => {}
        }
    }
    nanos_scaled += u128::from(end_tick - position) * u128::from(tempo) * 1000;
    let metadata = Metadata {
        duration: as_duration(nanos_scaled / ppqn)?,
        bpm: (60_000_000 + initial_tempo / 2) / initial_tempo,
        has_channel_events,
    };
    Ok((metadata, events))
}

fn as_duration(nanoseconds: u128) -> Result<Duration> {
    let ns = u64::try_from(nanoseconds).context("MIDI duration overflow")?;
    let duration = Duration::from_nanos(ns);
    if duration > Duration::from_secs(24 * 3600) {
        bail!("MIDI duration exceeds 24 hours");
    }
    Ok(duration)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn fixture(tracks: &[&[u8]]) -> Vec<u8> {
        let mut out = b"MThd\0\0\0\x06\0".to_vec();
        out.push(u8::from(tracks.len() > 1));
        out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0, 96]);
        for track in tracks {
            out.extend_from_slice(b"MTrk");
            out.extend_from_slice(&(track.len() as u32).to_be_bytes());
            out.extend_from_slice(track);
        }
        out
    }

    #[test]
    fn merges_tracks_and_preserves_tempo_and_trailing_time() {
        let tempo = [0x60, 0xff, 0x51, 3, 0x0f, 0x42, 0x40, 0, 0xff, 0x2f, 0];
        let notes = [
            0, 0x90, 60, 90, 0x81, 0x40, 0x90, 60, 0, 0x60, 0xff, 0x2f, 0,
        ];
        let data = fixture(&[&tempo, &notes]);
        let timeline = parse(&data).unwrap();
        assert_eq!(timeline.bpm, 120);
        assert_eq!(timeline.events[0].at, Duration::ZERO);
        assert_eq!(timeline.events[1].at, Duration::from_millis(1500));
        assert_eq!(timeline.events[1].bytes, [0x90, 60, 0]);
        assert_eq!(timeline.duration, Duration::from_millis(2500));
        let (metadata, events) = analyze(&data, false).unwrap();
        assert!(events.is_empty());
        assert!(metadata.has_channel_events);
        assert_eq!(metadata.duration, timeline.duration);
        assert_eq!(metadata.bpm, timeline.bpm);
    }

    #[test]
    fn invalid_file_fails() {
        assert!(parse(b"not midi").is_err());
    }
}
