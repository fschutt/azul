//! What a proof run asks of the audio that arrives: whether the right sound came from the right
//! person, and how long it took. Pure: it sees only the 20 ms packets a jitter buffer hands to the
//! playout (16-bit samples) and the clock, so the unit tests need no window and no sound card.
//!
//! Every test participant has a pitch of its own (`--tone-hz`), so a listener tells who made a
//! sound by its pitch alone. With `--tone-pulse` the tone sounds for the first 200 ms of every second
//! of the computer's clock (`audio::PULSE_ON_MS`): on one computer an onset heard at clock `t` was
//! made `t mod 1000` ms earlier, so the remainder is the delay from the microphone to the speaker
//! (the resolution is one packet, 20 ms).

use std::collections::VecDeque;

/// A packet whose RMS (1.0 is full scale) is above this carries sound.
const ACTIVE_RMS: f32 = 0.02;
/// A rising crossing counts after a sample below minus this and one above plus this: noise around
/// zero (the codec's, a quiet room's) makes no extra crossings.
const SCHMITT: f32 = 0.05;
/// The pitch is read from this many of the newest periods (about a second of a 440 Hz tone).
const PERIODS_KEPT: usize = 500;
/// Crossings further apart than this many milliseconds are no period of a tone (it is a pulse's start).
const MAX_PERIOD_MS: u64 = 20;
/// A period counts when it is within a tenth (1 / this) of the middle period.
const PERIOD_SPREAD_DIVISOR: u64 = 10;
/// The loudness is the loudest of this many newest packets (one second).
const LEVELS_KEPT: usize = 50;
/// The clock of this many newest onsets is kept.
const ONSETS_KEPT: usize = 32;

/// The audio of one origin as the playout took it.
#[derive(Debug, Clone, Default)]
pub struct AudioProbe {
    /// Packets taken, and of those the ones with sound.
    pub packets: u64,
    pub active_packets: u64,
    /// Samples taken.
    pub samples: u64,
    rate: u32,
    /// Where the last rising crossing was (a sample index of the whole stream).
    last_crossing: Option<u64>,
    /// The Schmitt trigger: after a sample above the threshold, after one below it, not yet.
    high: Option<bool>,
    /// The newest periods between rising crossings, in samples.
    periods: VecDeque<u32>,
    /// The RMS of the newest packets.
    levels: VecDeque<f32>,
    first_sound_ms: Option<u64>,
    last_sound_ms: Option<u64>,
    was_active: bool,
    onsets: VecDeque<u64>,
}

impl AudioProbe {
    pub fn new() -> Self {
        AudioProbe::default()
    }

    /// Takes one packet of `samples` at `sample_rate`, played at `wall_ms` (the computer's clock,
    /// ms since 1970).
    pub fn feed(&mut self, sample_rate: u32, samples: &[i16], wall_ms: u64) {
        if samples.is_empty() || sample_rate == 0 {
            return;
        }
        self.rate = sample_rate;
        let before = self.samples;
        let max_period = u64::from(sample_rate) * MAX_PERIOD_MS / 1000;
        self.packets += 1;
        self.samples += samples.len() as u64;
        let mut energy = 0.0_f64;
        for (i, &raw) in samples.iter().enumerate() {
            let x = f32::from(raw) / 32768.0;
            energy += f64::from(x) * f64::from(x);
            if x > SCHMITT {
                if self.high == Some(false) {
                    let place = before + i as u64;
                    if let Some(last) = self.last_crossing {
                        let period = place - last;
                        if period <= max_period {
                            self.periods.push_back(period as u32);
                            if self.periods.len() > PERIODS_KEPT {
                                self.periods.pop_front();
                            }
                        }
                    }
                    self.last_crossing = Some(place);
                }
                self.high = Some(true);
            } else if x < -SCHMITT {
                self.high = Some(false);
            }
        }
        let rms = (energy / samples.len() as f64).sqrt() as f32;
        self.levels.push_back(rms);
        if self.levels.len() > LEVELS_KEPT {
            self.levels.pop_front();
        }
        let active = rms > ACTIVE_RMS;
        if active {
            self.active_packets += 1;
            self.first_sound_ms.get_or_insert(wall_ms);
            self.last_sound_ms = Some(wall_ms);
            if !self.was_active {
                self.onsets.push_back(wall_ms);
                if self.onsets.len() > ONSETS_KEPT {
                    self.onsets.pop_front();
                }
            }
        }
        self.was_active = active;
    }

    /// The pitch of what arrived, in Hz, from the newest periods; `None` before a tenth of a
    /// second of tone. A period that is more than a tenth off the middle one is not counted: a
    /// lost packet or the codec's repair of it breaks the wave there, and that break is no pitch.
    pub fn tone_hz(&self) -> Option<f32> {
        // 40 periods: a tenth of a second of 400 Hz
        if self.periods.len() < 40 {
            return None;
        }
        let mut sorted: Vec<u32> = self.periods.iter().copied().collect();
        sorted.sort_unstable();
        let middle = u64::from(sorted[sorted.len() / 2]);
        let (mut count, mut total) = (0_u64, 0_u64);
        for period in sorted.iter().map(|p| u64::from(*p)) {
            if period.abs_diff(middle) * PERIOD_SPREAD_DIVISOR <= middle {
                count += 1;
                total += period;
            }
        }
        if count < 40 || total == 0 {
            return None;
        }
        Some(self.rate as f32 * count as f32 / total as f32)
    }

    /// The loudest recent packet, in dB below full scale (0 is full scale; -90 is silence).
    pub fn level_db(&self) -> f32 {
        let peak = self.levels.iter().fold(0.0_f32, |m, l| m.max(*l));
        if peak <= 0.000_03 {
            -90.0
        } else {
            20.0 * peak.log10()
        }
    }

    /// The clock at which the first and the last sound was played.
    pub fn sound_span_ms(&self) -> Option<(u64, u64)> {
        Some((self.first_sound_ms?, self.last_sound_ms?))
    }

    /// The clock at which the newest onsets (silence, then sound) were played, oldest first.
    pub fn onsets(&self) -> Vec<u64> {
        self.onsets.iter().copied().collect()
    }
}

#[cfg(test)]
#[path = "audio_probe_test.rs"]
mod audio_probe_test;
