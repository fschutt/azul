//! The sound of a recording: the voices that agreed, mixed turn by turn as the call plays them, and written by a thread of its own.
//!
//! The playout thread hands over one turn of 20 ms ([`Tape::turn`]) and never waits: when the disk is too slow, a turn is lost, counted, and
//! silence in the file, so that everything after it stays at its time. The writer keeps the file playable: once a second the header says
//! how much is in it, so a crash costs a second at most. The file is WAV, 48 kHz, mono, 16 bit (345 MB an hour).

use std::{
    collections::{BTreeSet, VecDeque},
    fs::File,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError},
};

/// Samples of a second.
pub const RATE: u32 = 48_000;
/// Samples of a turn: 20 ms.
pub const TURN: usize = 960;
/// How many turns may wait for the disk: 5 s.
const WAITING: usize = 250;
/// How much of this device's own voice may wait for its turn: 200 ms, as a jitter buffer keeps.
const MINE_AT_MOST: usize = TURN * 10;
/// The bytes of the header.
const HEADER: u64 = 44;
/// The most bytes of sound a WAV header can name, in whole turns.
const MOST_BYTES: u64 = (u32::MAX as u64 - HEADER) / (TURN as u64 * 2) * (TURN as u64 * 2);

/// One turn: its place in the recording, and its samples.
pub type Turn = (u64, Vec<i16>);

/// The end of the playout thread.
#[derive(Debug)]
pub struct Tape {
    voices: BTreeSet<u64>,
    mine: VecDeque<f32>,
    at: u64,
    lost: u64,
    out: SyncSender<Turn>,
}

impl Tape {
    /// A tape with nobody on it, and the writer's end.
    #[must_use]
    pub fn new() -> (Tape, Receiver<Turn>) {
        let (out, turns) = sync_channel(WAITING);
        (Tape { voices: BTreeSet::new(), mine: VecDeque::new(), at: 0, lost: 0, out }, turns)
    }

    /// Whose voices go on it from now on (`Recordings::voices`).
    pub fn set_voices(&mut self, voices: BTreeSet<u64>) {
        self.voices = voices;
    }

    /// This device's own voice, mono at `rate`. Who records is in the recording.
    pub fn push_mine(&mut self, rate: u32, samples: &[f32]) {
        self.mine.extend(at_rate(rate, samples));
        while self.mine.len() > MINE_AT_MOST {
            self.mine.pop_front();
        }
    }

    /// The next turn: what is played of each voice (key, rate, samples), of which only those that agreed are mixed. False when the writer
    /// is gone (the disk is full, the file was refused): the recording is over.
    pub fn turn<'a>(&mut self, played: impl IntoIterator<Item = (u64, u32, &'a [i16])>) -> bool {
        let mut mix = vec![0.0f32; TURN];
        for (key, rate, samples) in played {
            if self.voices.contains(&key) {
                let voice: Vec<f32> = samples.iter().map(|v| f32::from(*v) / 32_768.0).collect();
                for (m, v) in mix.iter_mut().zip(at_rate(rate, &voice)) {
                    *m += v;
                }
            }
        }
        for m in &mut mix {
            *m += self.mine.pop_front().unwrap_or(0.0);
        }
        let turn = mix.into_iter().map(|v| (v * 32_767.0).clamp(-32_768.0, 32_767.0) as i16).collect();
        let at = self.at;
        self.at += 1;
        match self.out.try_send((at, turn)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.lost += 1;
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// The turns the disk was too slow for.
    #[must_use]
    pub fn lost(&self) -> u64 {
        self.lost
    }
}

/// `samples` at `rate` as samples at [`RATE`], each between its two neighbours.
fn at_rate(rate: u32, samples: &[f32]) -> Vec<f32> {
    if rate == RATE || rate == 0 || samples.is_empty() {
        return samples.to_vec();
    }
    let count = (samples.len() as u64 * u64::from(RATE) / u64::from(rate)) as usize;
    let step = f64::from(rate) / f64::from(RATE);
    (0..count)
        .map(|i| {
            let place = i as f64 * step;
            let (left, part) = (place as usize, (place.fract()) as f32);
            let a = samples[left.min(samples.len() - 1)];
            let b = samples[(left + 1).min(samples.len() - 1)];
            a + (b - a) * part
        })
        .collect()
}

/// The header of a file with `bytes` of sound.
fn header(bytes: u32) -> [u8; HEADER as usize] {
    let mut h = [0; HEADER as usize];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(bytes + HEADER as u32 - 8).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(RATE * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..].copy_from_slice(&bytes.to_le_bytes());
    h
}

/// Writes every turn to `path` until the tape is let go; the length in ms. A file that is there is not touched.
///
/// # Errors
///
/// What the disk said. What was written before it stays, and plays.
pub fn write(path: &Path, turns: &Receiver<Turn>) -> io::Result<u64> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    file.write_all(&header(0))?;
    let result = write_turns(&mut file, turns);
    let bytes = file.stream_position()?.saturating_sub(HEADER).min(MOST_BYTES);
    // (whole turns only: a full disk can cut the last one in the middle)
    let bytes = bytes / (TURN as u64 * 2) * (TURN as u64 * 2);
    seal(&mut file, bytes)?;
    file.sync_all()?;
    result.map(|()| bytes * 1_000 / (u64::from(RATE) * 2))
}

fn write_turns(file: &mut File, turns: &Receiver<Turn>) -> io::Result<()> {
    let mut written = 0u64;
    for (at, samples) in turns {
        // the turns that were lost are silence
        while written <= at {
            if (written + 1) * TURN as u64 * 2 > MOST_BYTES {
                return Ok(());
            }
            let bytes: Vec<u8> = if written == at { samples.iter().flat_map(|v| v.to_le_bytes()).collect() } else { vec![0; TURN * 2] };
            file.write_all(&bytes)?;
            written += 1;
            if written.is_multiple_of(50) {
                seal(file, written * TURN as u64 * 2)?;
            }
        }
    }
    Ok(())
}

/// Writes how much sound is in the file into its header, and goes back to the end of it.
fn seal(file: &mut File, bytes: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(bytes as u32))?;
    file.seek(SeekFrom::Start(HEADER + bytes))?;
    Ok(())
}

#[cfg(test)]
#[path = "record_tape_test.rs"]
mod record_tape_test;
