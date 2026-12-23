//! What a microphone gives, in the rate and the channels the app asked for.
//!
//! A device chooses its own format (WASAPI its mix format, often 44.1 kHz or stereo; AVFoundation the device's), and every frame of the
//! microphone widget is labelled with the format it was asked for: without this a voice was heard at another speed.

use std::collections::VecDeque;

/// A stream in one format, made into another. It goes on from one buffer to the next, so nothing is lost between them.
#[derive(Debug)]
pub(super) struct AsAsked {
    from_rate: u32,
    from_channels: usize,
    to_rate: u32,
    to_channels: usize,
    /// The last `mean_of` frames, in the channels asked for: their mean leaves out what the lower rate cannot carry.
    recent: VecDeque<f32>,
    mean_of: usize,
    /// The frame before; the next one that goes out lies between it and the one that comes.
    before: Vec<f32>,
    /// How far behind `before` that is, in parts of a frame: 0 to `to_rate`.
    at: u64,
}

impl AsAsked {
    pub(super) fn new(from_rate: u32, from_channels: usize, to_rate: u32, to_channels: usize) -> Self {
        let (from_rate, to_rate) = (from_rate.max(1), to_rate.max(1));
        Self {
            from_rate,
            from_channels: from_channels.max(1),
            to_rate,
            to_channels: to_channels.max(1),
            recent: VecDeque::new(),
            mean_of: (from_rate / to_rate).max(1) as usize,
            before: Vec::new(),
            at: 0,
        }
    }

    /// Whether it still makes the right thing of a device that gives `rate` and `channels` (one can change its format while it runs).
    #[cfg(any(target_os = "ios", target_os = "macos", test))]
    pub(super) fn is_from(&self, rate: u32, channels: usize) -> bool {
        (self.from_rate, self.from_channels) == (rate.max(1), channels.max(1))
    }

    /// Adds the interleaved `samples` of the device to `out`.
    pub(super) fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        if self.from_rate == self.to_rate && self.from_channels == self.to_channels {
            out.extend_from_slice(samples);
            return;
        }
        for frame in samples.chunks_exact(self.from_channels) {
            self.take_in(frame);
            if self.from_rate == self.to_rate {
                out.extend(self.recent.iter());
                continue;
            }
            let now = self.mean();
            if !self.before.is_empty() {
                while self.at < u64::from(self.to_rate) {
                    let part = self.at as f32 / self.to_rate as f32;
                    out.extend(self.before.iter().zip(&now).map(|(before, now)| before + (now - before) * part));
                    self.at += u64::from(self.from_rate);
                }
                self.at -= u64::from(self.to_rate);
            }
            self.before = now;
        }
    }

    /// A frame of the device, in the channels asked for: one channel is the mean of all, a channel that the device does not have is a copy
    /// of its last one.
    fn take_in(&mut self, frame: &[f32]) {
        if self.recent.len() == self.mean_of * self.to_channels {
            self.recent.drain(..self.to_channels);
        }
        if self.to_channels == 1 {
            self.recent.push_back(frame.iter().sum::<f32>() / frame.len() as f32);
        } else {
            self.recent.extend((0..self.to_channels).map(|channel| frame[channel.min(frame.len() - 1)]));
        }
    }

    fn mean(&self) -> Vec<f32> {
        let frames = (self.recent.len() / self.to_channels) as f32;
        (0..self.to_channels).map(|channel| self.recent.iter().skip(channel).step_by(self.to_channels).sum::<f32>() / frames).collect()
    }
}

#[cfg(test)]
#[path = "as_asked_test.rs"]
mod as_asked_test;
