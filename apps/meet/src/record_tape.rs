//! The sound of a recording: the voices that agreed, mixed turn by turn as the call plays them, and written by a thread of its own.
//!
//! The playout thread hands over one turn of 20 ms ([`Tape::turn`]) and never waits: when the disk is too slow, a turn is lost, counted, and
//! silence in the file, so that everything after it stays at its time. The writer keeps the file playable: once a second the header says
//! how much is in it, so a crash costs a second at most. The file is WAV, 48 kHz, mono, 16 bit (345 MB an hour).
//!
//! Every microphone of the call, the recorder's and the others', can pick up from a loudspeaker what somebody says who did not agree, and
//! an echo canceller takes most of it out, not all. So nobody goes on the tape while such a voice sounds and for a moment after ([`HUSH`]).
//! How long that was, and whose voice it was, stands in the file behind the sound ([`add_note`]).

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError},
};

/// Samples of a second.
pub const RATE: u32 = 48_000;
/// Samples of a turn: 20 ms.
pub const TURN: usize = 960;
/// How many turns may wait for the disk: 5 s.
const WAITING: usize = 250;
/// The length of a turn, ms.
const TURN_MS: u64 = 20;
/// How much of this device's own voice may wait for its turn: 200 ms, as a jitter buffer keeps.
const MINE_AT_MOST: usize = TURN * 10;
/// How much of it waits before the first turn takes some, 60 ms: the microphone gives it in chunks of its own length.
const MINE_AT_FIRST: usize = TURN * 3;
/// For how many turns after a voice that did not agree a microphone can still give it: 1 s. That is the way over the network to another
/// person's loudspeaker and back, or a slow loudspeaker here, and the jitter buffers.
const HUSH: u64 = 50;
/// From this loudness on a voice counts as sounding (of 1; -46 dB).
const SOUNDS: f32 = 0.005;
/// The rates a voice can have.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;
/// The bytes of the header.
const HEADER: u64 = 44;
/// The most bytes of the note behind the sound.
const MOST_NOTE: usize = 32 * 1024;
/// The bytes a note has around its words.
const AROUND_NOTE: usize = 22;
/// The most bytes of sound a WAV header can name with a note behind them, in whole turns.
const MOST_BYTES: u64 = (u32::MAX as u64 - HEADER - (MOST_NOTE + AROUND_NOTE) as u64) / (TURN as u64 * 2) * (TURN as u64 * 2);

/// One turn: its place in the recording, and its samples.
pub type Turn = (u64, Vec<i16>);

/// Whether somebody is in the call whose voice does not go on the tape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    Nobody,
    Somebody,
}

/// The end of the playout thread.
#[derive(Debug)]
pub struct Tape {
    /// Whose voice goes on it, from which turn on.
    voices: BTreeMap<u64, u64>,
    others: LeftOut,
    /// Until this turn the call can still give a microphone the voice of the last one who was left out.
    others_until: u64,
    mine: VecDeque<f32>,
    /// Enough of `mine` waits to begin with.
    flows: bool,
    /// Until this turn a voice that did not agree can be in a microphone.
    hush: u64,
    at: u64,
    lost: u64,
    left_out: u64,
    /// For how many turns a voice sounded and was not recorded.
    unheard: BTreeMap<u64, u64>,
    /// Something that can be heard came on it.
    heard: bool,
    /// The writer is gone: nothing comes on it any more.
    gone: bool,
    out: SyncSender<Turn>,
}

impl Tape {
    /// A tape with nobody on it, and the writer's end.
    #[must_use]
    pub fn new() -> (Tape, Receiver<Turn>) {
        let (out, turns) = sync_channel(WAITING);
        let tape = Tape { voices: BTreeMap::new(), others: LeftOut::Somebody, others_until: 0, mine: VecDeque::new(), flows: false, hush: 0, at: 0, lost: 0, left_out: 0, unheard: BTreeMap::new(), heard: false, gone: false, out };
        (tape, turns)
    }

    /// Whose voices go on it (`Recordings::voices`): one that is taken out at once, one that is new after what the call still had to play
    /// ([`crate::record::AFTER_A_YES_MS`]). `others`: whether anybody else is in the call.
    pub fn set_voices(&mut self, voices: &BTreeSet<u64>, others: LeftOut) {
        match (self.others, others) {
            (LeftOut::Somebody, LeftOut::Nobody) => self.others_until = self.at + HUSH,
            (LeftOut::Nobody, LeftOut::Nobody) | (_, LeftOut::Somebody) => {}
        }
        self.others = others;
        self.voices.retain(|key, _| voices.contains(key));
        let from = self.at + crate::record::AFTER_A_YES_MS / TURN_MS;
        for key in voices {
            self.voices.entry(*key).or_insert(from);
        }
    }

    /// This device's own voice, mono at `rate`. Who records is in the recording.
    pub fn push_mine(&mut self, rate: u32, samples: &[f32]) {
        self.mine.extend(at_rate(rate, samples, MINE_AT_MOST));
        while self.mine.len() > MINE_AT_MOST {
            self.mine.pop_front();
        }
    }

    /// The call skipped `turns` (the computer slept, a device blocked): they are silence, and everything after them stays at its time.
    ///
    /// Nothing was played meanwhile, so what the call still had to play at a yes, or after a voice that did not agree, is still to come:
    /// both waits go on. And one that did not agree can have spoken in the time that nobody played, also when they agreed or left
    /// before its end.
    pub fn skip(&mut self, turns: u64) {
        if turns == 0 {
            return;
        }
        let stood = self.at;
        self.at += turns;
        self.lost += turns;
        for from in self.voices.values_mut().filter(|from| **from > stood) {
            *from += turns;
        }
        match self.others {
            LeftOut::Somebody => self.hush = self.at + HUSH,
            LeftOut::Nobody if self.others_until > stood => self.hush = self.at + HUSH,
            LeftOut::Nobody if self.hush > stood => self.hush += turns,
            LeftOut::Nobody => {}
        }
    }

    /// The next turn: what is played of each voice (key, rate, samples), of which only those that agreed are mixed. False when the writer
    /// is gone (the disk is full, the file was refused): the recording is over.
    pub fn turn<'a>(&mut self, played: impl IntoIterator<Item = (u64, u32, &'a [i16])>) -> bool {
        if self.gone {
            return false;
        }
        let mut mix = vec![0.0f32; TURN];
        // one that did not agree can come in any order: the hush is known only after the last one
        for (key, rate, samples) in played {
            let voice: Vec<f32> = samples.iter().take(TURN * 4).map(|v| f32::from(*v) / 32_768.0).collect();
            if self.voices.get(&key).is_some_and(|from| *from <= self.at) {
                for (m, v) in mix.iter_mut().zip(at_rate(rate, &voice, TURN)) {
                    *m += v;
                }
            } else if sounds(&voice) {
                self.hush = self.at + HUSH;
                *self.unheard.entry(key).or_default() += 1;
            }
        }
        for (m, v) in mix.iter_mut().zip(self.next_of_mine().unwrap_or_default()) {
            *m += v;
        }
        if self.at < self.hush {
            self.left_out += u64::from(sounds(&mix));
            mix.fill(0.0);
        }
        self.heard |= sounds(&mix);
        let turn = mix.into_iter().map(|v| (v * 32_767.0).clamp(-32_768.0, 32_767.0) as i16).collect();
        let at = self.at;
        self.at += 1;
        match self.out.try_send((at, turn)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.lost += 1;
                true
            }
            Err(TrySendError::Disconnected(_)) => {
                self.gone = true;
                self.at = at;
                false
            }
        }
    }

    /// A turn of this device's own voice; none until enough of it waits, at the beginning and after a gap.
    fn next_of_mine(&mut self) -> Option<Vec<f32>> {
        self.flows = self.mine.len() >= if self.flows { TURN } else { MINE_AT_FIRST };
        self.flows.then(|| self.mine.drain(..TURN).collect())
    }

    /// Where the sound is, ms from its beginning.
    #[must_use]
    pub fn at_ms(&self) -> u64 {
        self.at * TURN_MS
    }

    /// Whether anything that can be heard is on it.
    #[must_use]
    pub const fn has_sound(&self) -> bool {
        self.heard
    }

    /// How much is silence because the disk was too slow or the call skipped it, ms.
    #[must_use]
    pub fn lost_ms(&self) -> u64 {
        self.lost * TURN_MS
    }

    /// How long voices that agreed were left out because of one that did not, ms.
    #[must_use]
    pub fn left_out_ms(&self) -> u64 {
        self.left_out * TURN_MS
    }

    /// How long the voice of `key` sounded without being recorded, ms.
    #[must_use]
    pub fn unheard_ms(&self, key: u64) -> u64 {
        self.unheard.get(&key).map_or(0, |turns| turns * TURN_MS)
    }
}

/// Whether anything can be heard in `samples`.
fn sounds(samples: &[f32]) -> bool {
    samples.iter().map(|v| v * v).sum::<f32>() > SOUNDS * SOUNDS * samples.len() as f32
}

/// `samples` at `rate` as samples at [`RATE`], each between its two neighbours, `most` of them. Nothing for a rate no voice has: it comes
/// from another computer.
fn at_rate(rate: u32, samples: &[f32], most: usize) -> Vec<f32> {
    if !RATES.contains(&rate) || samples.is_empty() {
        return Vec::new();
    }
    if rate == RATE {
        return samples[..samples.len().min(most)].to_vec();
    }
    let count = ((samples.len() as u64 * u64::from(RATE) / u64::from(rate)) as usize).min(most);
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

/// How a recording ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum End {
    /// The person stopped it, or left the call.
    Stopped,
    /// The file holds no more.
    FileFull,
    /// The disk holds no more.
    DiskFull,
    /// The system does not let AzMeet write there.
    NotAllowed,
    /// The disk said something else, in its words.
    Failed(String),
}

impl From<io::Error> for End {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Self::DiskFull,
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => Self::NotAllowed,
            // drop: the other kinds of the system have no words of their own here, its text is shown
            _ => Self::Failed(e.to_string()),
        }
    }
}

/// Writes every turn to `path` until the tape is let go, and calls `each_second` whenever a second of it is safe. A file that is there is
/// not touched. What was written before a fault of the disk stays, and plays.
///
/// # Errors
///
/// What the disk said when there is no file.
pub fn write(path: &Path, turns: &Receiver<Turn>, each_second: &mut dyn FnMut()) -> io::Result<End> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    let mut written = 0;
    let end = file.write_all(&header(0)).and_then(|()| write_turns(&mut file, turns, &mut written, each_second)).unwrap_or_else(End::from);
    // the whole turns: a full disk can cut the last one in the middle
    let bytes = written * TURN as u64 * 2;
    let sealed = seal(&mut file, bytes).and_then(|()| file.set_len(HEADER + bytes)).and_then(|()| file.sync_all());
    Ok(match (end, sealed) {
        (End::Stopped | End::FileFull, Err(e)) => End::from(e),
        (end, _) => end,
    })
}

/// Writes the turns, counts them in `written`, and says how it ended.
fn write_turns(file: &mut File, turns: &Receiver<Turn>, written: &mut u64, each_second: &mut dyn FnMut()) -> io::Result<End> {
    for (at, samples) in turns {
        // the turns that were lost are silence
        while *written <= at {
            if (*written + 1) * TURN as u64 * 2 > MOST_BYTES {
                return Ok(End::FileFull);
            }
            let bytes: Vec<u8> = if *written == at { samples.iter().flat_map(|v| v.to_le_bytes()).collect() } else { vec![0; TURN * 2] };
            file.write_all(&bytes)?;
            *written += 1;
            if written.is_multiple_of(50) {
                seal(file, *written * TURN as u64 * 2)?;
                each_second();
            }
        }
    }
    Ok(End::Stopped)
}

/// Writes how much sound is in the file into its header, and goes back to the end of it.
fn seal(file: &mut File, bytes: u64) -> io::Result<()> {
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header(bytes as u32))?;
    file.seek(SeekFrom::Start(HEADER + bytes))?;
    Ok(())
}

/// How long the sound in the file at `path` is, ms: what its header names.
///
/// # Errors
///
/// What the disk said.
pub fn sound_ms(path: &Path) -> io::Result<u64> {
    let mut head = [0; HEADER as usize];
    File::open(path)?.read_exact(&mut head)?;
    let bytes = u32::from_le_bytes([head[40], head[41], head[42], head[43]]);
    Ok(u64::from(bytes) / (TURN as u64 * 2) * TURN_MS)
}

/// Puts `note` into the finished file at `path`, behind the sound, where programs that show what a WAV file says of itself look for a
/// comment (`LIST`, `INFO`, `ICMT`). The sound is not touched: a file without its note plays as before.
///
/// # Errors
///
/// What the disk said.
pub fn add_note(path: &Path, note: &str) -> io::Result<()> {
    let mut words = note[..note.floor_char_boundary(MOST_NOTE)].as_bytes().to_vec();
    // it ends with a zero, and a piece of a WAV file has an even length
    let said = words.len() as u32 + 1;
    words.resize(words.len() + 1 + (said % 2) as usize, 0);
    let mut piece = Vec::with_capacity(words.len() + AROUND_NOTE);
    piece.extend_from_slice(b"LIST");
    piece.extend_from_slice(&(words.len() as u32 + 12).to_le_bytes());
    piece.extend_from_slice(b"INFOICMT");
    piece.extend_from_slice(&said.to_le_bytes());
    piece.extend_from_slice(&words);
    let mut file = File::options().write(true).open(path)?;
    let end = file.seek(SeekFrom::End(0))?;
    file.write_all(&piece)?;
    // only now the file says that it is longer
    let whole = u32::try_from(end + piece.len() as u64 - 8).map_err(io::Error::other)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&whole.to_le_bytes())?;
    file.sync_all()
}

/// Ends the file at `path`, whose program was killed: the header names all the whole turns in it, and `note` stands behind them
/// ([`add_note`]; an empty one is left out). Returns how long the sound is, ms. A file that has its note already is not touched, and
/// after a fault in the middle it can be called again.
///
/// # Errors
///
/// What the disk said, or that the file is no recording of this program.
pub fn finish(path: &Path, note: &str) -> io::Result<u64> {
    let turn = TURN as u64 * 2;
    let mut file = File::options().read(true).write(true).open(path)?;
    let mut head = [0; HEADER as usize];
    file.read_exact(&mut head)?;
    let number = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (whole, named) = (u64::from(number(4)), u64::from(number(40)));
    if head[..4] != header(0)[..4] || head[8..40] != header(0)[8..40] {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    if whole > named + HEADER - 8 {
        return Ok(named / turn * TURN_MS);
    }
    // Behind the sound that the header names is the last second, or a note that was cut in the middle.
    file.seek(SeekFrom::Start(HEADER + named))?;
    let mut next = Vec::new();
    Read::by_ref(&mut file).take(4).read_to_end(&mut next)?;
    let bytes = if next == b"LIST" {
        named
    } else {
        file.metadata()?.len().saturating_sub(HEADER).min(MOST_BYTES) / turn * turn
    };
    seal(&mut file, bytes)?;
    file.set_len(HEADER + bytes)?;
    file.sync_all()?;
    drop(file);
    if !note.is_empty() {
        add_note(path, note)?;
    }
    Ok(bytes / turn * TURN_MS)
}

#[cfg(test)]
#[path = "record_tape_test.rs"]
mod record_tape_test;
