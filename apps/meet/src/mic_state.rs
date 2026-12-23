//! What this device's microphone does. A microphone that is on and gives nothing is told on its button and in its menu: a person must not
//! talk to nobody.

use super::*;

/// How long nothing may come from a microphone that is on, ms: a headset over the air needs up to three seconds to wake up.
const QUIET_MS: u64 = 4_000;

/// One word for every end it can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MicState {
    /// The person has it off, and nothing else listens.
    #[default]
    Off,
    /// The system does not let AzMeet hear it.
    NotAllowed,
    /// There is none.
    NoDevice,
    /// It was switched on, and nothing has come yet.
    Starting,
    /// Sound comes.
    Runs,
    /// Nothing comes: it was pulled out, another app holds it, or it does not open.
    NoSound,
}

impl MicState {
    /// Whether the person has to do something so that they are heard.
    pub(crate) const fn is_trouble(self) -> bool {
        match self {
            Self::NotAllowed | Self::NoDevice | Self::NoSound => true,
            Self::Off | Self::Starting | Self::Runs => false,
        }
    }
}

/// When it was switched on, and when it was heard last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MicClock {
    on_since: Option<u64>,
    heard_at: Option<u64>,
    /// What the window shows.
    shown: MicState,
}

impl MicClock {
    /// A chunk came.
    pub(crate) fn heard(&mut self, now: u64) {
        self.heard_at = Some(now);
    }

    /// The state at `now` of a microphone that somebody listens to, or nobody.
    fn at(&mut self, listens: bool, now: u64) -> MicState {
        if !listens {
            *self = Self { shown: self.shown, ..Self::default() };
            return MicState::Off;
        }
        let on_since = *self.on_since.get_or_insert(now);
        match self.heard_at {
            Some(at) if now.saturating_sub(at) < QUIET_MS => MicState::Runs,
            Some(_) => MicState::NoSound,
            None if now.saturating_sub(on_since) < QUIET_MS => MicState::Starting,
            None => MicState::NoSound,
        }
    }
}

/// The microphone's state now.
pub(crate) fn state(s: &MeetState) -> MicState {
    if s.mic_denied {
        return MicState::NotAllowed;
    }
    // a synthetic microphone needs no device
    if s.tone_mic {
        return if s.mic_on { MicState::Runs } else { MicState::Off };
    }
    if s.devices_listed && s.mics.is_empty() {
        return MicState::NoDevice;
    }
    s.mic_clock.shown
}

/// Looks at the clock. True when the window changes.
pub(crate) fn tick(s: &mut MeetState) -> bool {
    // a run without devices mounts none, so nothing can come
    let listens = s.play_audio && !s.tone_mic && (s.mic_on || s.sound_check.records());
    let now = now_ms(s);
    let shown = s.mic_clock.at(listens, now);
    std::mem::replace(&mut s.mic_clock.shown, shown) != shown
}

#[cfg(test)]
#[path = "mic_state_test.rs"]
mod mic_state_test;
