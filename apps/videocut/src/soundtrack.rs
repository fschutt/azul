//! The sound of an export. azul's MP4 muxer writes a video track only, so the mix of the audio
//! tracks goes into a WAV file (16 bit, 48 kHz, stereo) beside the video, as long as it is.

use std::ops::Range;

use crate::{
    model::Frame,
    sound::{Mixer, Source, Span, BLOCK, RATE},
};

/// The bytes of the WAV header.
const HEADER: usize = 44;

/// Whether anything of `spans` sounds in `frames` at `fps`.
#[must_use]
pub fn sounds(spans: &[Span], frames: &Range<Frame>, fps: u32) -> bool {
    let (from, to) = (seconds(frames.start, fps), seconds(frames.end, fps));
    spans.iter().any(|s| s.start_s < to && s.end_s > from)
}

#[allow(clippy::cast_precision_loss)]
fn seconds(frame: Frame, fps: u32) -> f64 {
    frame as f64 / f64::from(fps.max(1))
}

/// The mix of `spans` over `frames` as a WAV file; `None` when nothing sounds there.
///
/// # Errors
///
/// A key of the words: the export was cancelled, or it is longer than a WAV can be.
pub fn wav<F: FnMut(u64) -> Option<Box<dyn Source>>>(
    spans: Vec<Span>,
    frames: &Range<Frame>,
    fps: u32,
    open: F,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Vec<u8>>, &'static str> {
    if !sounds(&spans, frames, fps) {
        return Ok(None);
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let total = (seconds(frames.end - frames.start, fps) * f64::from(RATE)).round() as usize;
    let data = total.checked_mul(4).and_then(|n| u32::try_from(n).ok()).filter(|n| *n < u32::MAX - 64);
    let Some(data) = data else {
        return Err("azvideocut-sound-too-long");
    };
    let mut out = Vec::with_capacity(HEADER + data as usize);
    out.extend_from_slice(&header(data));
    let mut mixer = Mixer::new(spans, seconds(frames.start, fps), open);
    let mut left = total;
    while left > 0 {
        if cancelled() {
            return Err("azvideocut-export-cancelled");
        }
        let n = left.min(BLOCK);
        for sample in mixer.block(n) {
            #[allow(clippy::cast_possible_truncation)]
            let v = (sample * f32::from(i16::MAX)).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        left -= n;
    }
    Ok(Some(out))
}

/// The header of a 16 bit stereo WAV with `data` bytes of samples.
fn header(data: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEADER);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(data + 36).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&RATE.to_le_bytes());
    h.extend_from_slice(&(RATE * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    h
}

#[cfg(test)]
#[path = "soundtrack_tests.rs"]
mod tests;
