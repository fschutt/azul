//! A voice message as a file: IMA ADPCM in a WAV file, four bits a sample, a format every system has played for thirty years, and one
//! this program writes and reads itself - a message recorded on one system is heard on every other. And the picture of its loudness.
//! Plain Rust, tested without a sound card.

/// The rate a recording is kept at, and the one a message longer than [`FINE_MS`] is sent at.
pub(crate) const RATE: u32 = 16_000;
const COARSE_RATE: u32 = 8_000;
/// The longest message that is sent at [`RATE`]: it stays under the size of a file inside a message.
const FINE_MS: u64 = 30_000;
/// The longest voice message (ms).
pub(crate) const MAX_MS: u64 = 60_000;
/// The longest sound that is read, whoever wrote it: five minutes at the rate of a compact disc.
const MAX_SAMPLES: usize = 300 * 44_100;
/// The bytes of a block, and the samples it holds: one in its head, two in each byte after it.
const BLOCK: usize = 256;
const BLOCK_SAMPLES: usize = (BLOCK - 4) * 2 + 1;
/// The format number of IMA ADPCM in a WAV file.
const IMA: u16 = 0x11;
/// The bars of the picture.
pub(crate) const BARS: usize = 48;

/// How far a step changes with a code.
static TURN: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
static STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173,
    190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
    2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818,
    18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Where the coder and the reader stand: the last sample and the place in the table of steps.
#[derive(Debug, Clone, Copy, Default)]
struct Track {
    last: i32,
    step: i32,
}

impl Track {
    /// The sample a code stands for.
    fn read(&mut self, code: u8) -> i16 {
        let step = STEP[self.step as usize];
        let mut change = step >> 3;
        for (bit, part) in [(1, step >> 2), (2, step >> 1), (4, step)] {
            if code & bit != 0 {
                change += part;
            }
        }
        let next = if code & 8 == 0 { self.last + change } else { self.last - change };
        self.last = next.clamp(-32_768, 32_767);
        self.step = (self.step + TURN[usize::from(code & 15)]).clamp(0, 88);
        self.last as i16
    }

    /// The code for the next sample.
    fn write(&mut self, sample: i16) -> u8 {
        let step = STEP[self.step as usize];
        let mut left = i32::from(sample) - self.last;
        let mut code = 0;
        if left < 0 {
            code = 8;
            left = -left;
        }
        for (bit, part) in [(4, step), (2, step >> 1), (1, step >> 2)] {
            if left >= part {
                code |= bit;
                left -= part;
            }
        }
        self.read(code);
        code
    }
}

/// `samples` at half their rate, each the mean of two.
fn halved(samples: &[i16]) -> Vec<i16> {
    samples.chunks(2).map(|c| (c.iter().map(|s| i32::from(*s)).sum::<i32>() / c.len() as i32) as i16).collect()
}

/// A recording at [`RATE`] as a file; a long one at half the rate.
pub(crate) fn write(samples: &[i16]) -> Vec<u8> {
    if length_ms(samples.len()) > FINE_MS {
        file(&halved(samples), COARSE_RATE)
    } else {
        file(samples, RATE)
    }
}

fn file(samples: &[i16], rate: u32) -> Vec<u8> {
    let blocks = samples.len().div_ceil(BLOCK_SAMPLES);
    let data = blocks * BLOCK;
    let mut out = Vec::with_capacity(data + 60);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(data as u32 + 52).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&20_u32.to_le_bytes());
    out.extend_from_slice(&IMA.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * BLOCK as u32 / BLOCK_SAMPLES as u32).to_le_bytes());
    out.extend_from_slice(&(BLOCK as u16).to_le_bytes());
    out.extend_from_slice(&4_u16.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&(BLOCK_SAMPLES as u16).to_le_bytes());
    out.extend_from_slice(b"fact");
    out.extend_from_slice(&4_u32.to_le_bytes());
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data as u32).to_le_bytes());
    let mut track = Track::default();
    for block in samples.chunks(BLOCK_SAMPLES) {
        let first = block[0];
        track.last = i32::from(first);
        out.extend_from_slice(&first.to_le_bytes());
        out.extend_from_slice(&[track.step as u8, 0]);
        let mut codes = [0_u8; BLOCK - 4];
        // a last block that is not full is filled with the sample it ends with
        let end = block.last().copied().unwrap_or_default();
        for n in 0..BLOCK_SAMPLES - 1 {
            let code = track.write(block.get(n + 1).copied().unwrap_or(end));
            codes[n / 2] |= if n % 2 == 0 { code } else { code << 4 };
        }
        out.extend_from_slice(&codes);
    }
    out
}

/// The samples of a voice message and their rate; none when the file is something else, damaged, or longer than is read.
pub(crate) fn read(bytes: &[u8]) -> Option<(Vec<i16>, u32)> {
    let u16_at = |b: &[u8], at: usize| Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]));
    let u32_at = |b: &[u8], at: usize| Some(u32::from_le_bytes([*b.get(at)?, *b.get(at + 1)?, *b.get(at + 2)?, *b.get(at + 3)?]));
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return None;
    }
    let (mut rate, mut block, mut length, mut at) = (0, 0, usize::MAX, 12);
    loop {
        let name = bytes.get(at..at + 4)?;
        let size = u32_at(bytes, at + 4)? as usize;
        let body = bytes.get(at + 8..(at + 8).checked_add(size)?)?;
        match name {
            b"fmt " => {
                if u16_at(body, 0)? != IMA || u16_at(body, 2)? != 1 || u16_at(body, 14)? != 4 {
                    return None;
                }
                rate = u32_at(body, 4)?;
                block = usize::from(u16_at(body, 12)?);
            }
            b"fact" => length = u32_at(body, 0)? as usize,
            b"data" => {
                if !(4_000..=48_000).contains(&rate) || !(8..=4_096).contains(&block) {
                    return None;
                }
                let mut out = Vec::new();
                for part in body.chunks_exact(block) {
                    let first = i16::from_le_bytes([part[0], part[1]]);
                    let mut track = Track { last: i32::from(first), step: i32::from(part[2].min(88)) };
                    out.push(first);
                    for byte in &part[4..] {
                        out.push(track.read(byte & 15));
                        out.push(track.read(byte >> 4));
                    }
                    if out.len() > MAX_SAMPLES {
                        return None;
                    }
                }
                out.truncate(length);
                return (!out.is_empty()).then_some((out, rate));
            }
            _ => {}
        }
        // a chunk of odd length has a byte after it
        at += 8 + size + size % 2;
    }
}

/// How long so many samples of a recording are, ms.
pub(crate) fn length_ms(samples: usize) -> u64 {
    samples as u64 * 1000 / u64::from(RATE)
}

/// Brings the microphone's chunks to one channel at [`RATE`], each sample the mean of the ones that fall on it.
#[derive(Debug, Default)]
pub(crate) struct Intake {
    /// How far into the next sample the last chunk came, in parts of the microphone's rate.
    part: u32,
    sum: f32,
    count: u32,
}

impl Intake {
    /// Takes `samples` of `channels` interleaved channels at `rate`; the samples that are whole now go into `out`.
    pub(crate) fn take(&mut self, samples: &[f32], channels: u16, rate: u32, out: &mut Vec<i16>) {
        let channels = usize::from(channels.max(1));
        let rate = rate.max(RATE);
        for frame in samples.chunks(channels) {
            let mono = frame.iter().sum::<f32>() / frame.len() as f32;
            self.sum += if mono.is_finite() { mono } else { 0.0 };
            self.count += 1;
            self.part += RATE;
            if self.part >= rate {
                self.part -= rate;
                out.push(((self.sum / self.count as f32).clamp(-1.0, 1.0) * 32_767.0) as i16);
                self.sum = 0.0;
                self.count = 0;
            }
        }
    }
}

/// The loudness of a recording as letters, `a` silence to `z` the loudest it has: what a message carries.
pub(crate) fn wave_text(levels: &[f32]) -> String {
    if levels.is_empty() {
        return String::new();
    }
    let loudest = levels.iter().copied().fold(0.02_f32, f32::max);
    let bars = BARS.min(levels.len());
    (0..bars)
        .map(|i| {
            let part = &levels[i * levels.len() / bars..((i + 1) * levels.len() / bars).max(i * levels.len() / bars + 1)];
            let level = part.iter().copied().fold(0.0_f32, f32::max) / loudest;
            char::from(b'a' + (level.clamp(0.0, 1.0).sqrt() * 25.0).round() as u8)
        })
        .collect()
}

/// The heights of the bars for a picture `height` px tall, at most `most`: where there are more, each is the loudest of its part.
pub(crate) fn bars(wave: &str, height: f32, most: usize) -> Vec<f32> {
    let levels: Vec<u8> = wave.bytes().filter(u8::is_ascii_lowercase).take(azul_room_core::entry::MAX_WAVE_BARS).collect();
    let count = levels.len().min(most.max(1));
    (0..count)
        .map(|i| {
            let part = &levels[i * levels.len() / count..(i + 1) * levels.len() / count];
            let loudest = part.iter().copied().max().unwrap_or(b'a');
            3.0 + f32::from(loudest - b'a') / 25.0 * (height - 3.0)
        })
        .collect()
}

#[cfg(test)]
#[path = "voice_test.rs"]
mod voice_test;
