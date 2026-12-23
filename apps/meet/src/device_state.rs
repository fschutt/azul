//! What this device's microphone and camera do. One that is on and gives nothing is told on its button and in its menu: a person must not
//! talk to nobody, or think that the others see them.

use super::*;

/// How long nothing may come from a device that is on, ms: a headset over the air needs up to three seconds to wake up, a camera two.
const QUIET_MS: u64 = 4_000;

/// One word for every end it can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DeviceState {
    /// The person has it off, and nothing else listens.
    #[default]
    Off,
    /// The system does not let AzMeet use it.
    NotAllowed,
    /// There is none.
    NoDevice,
    /// It was switched on, and nothing has come yet.
    Starting,
    /// Sound or pictures come.
    Runs,
    /// Nothing comes: it was pulled out, another app holds it, or it does not open.
    Nothing,
}

impl DeviceState {
    /// Whether the person has to do something so that they are heard or seen.
    pub(crate) const fn is_trouble(self) -> bool {
        match self {
            Self::NotAllowed | Self::NoDevice | Self::Nothing => true,
            Self::Off | Self::Starting | Self::Runs => false,
        }
    }
}

/// When it was switched on, and when something came last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DeviceClock {
    on_since: Option<u64>,
    heard_at: Option<u64>,
    /// What the window shows.
    shown: DeviceState,
}

impl DeviceClock {
    /// A chunk of sound or a picture came.
    pub(crate) fn heard(&mut self, now: u64) {
        self.heard_at = Some(now);
    }

    /// The state at `now` of a device that is `wanted`, or not.
    fn at(&mut self, wanted: bool, now: u64) -> DeviceState {
        if !wanted {
            *self = Self { shown: self.shown, ..Self::default() };
            return DeviceState::Off;
        }
        let on_since = *self.on_since.get_or_insert(now);
        match self.heard_at {
            Some(at) if now.saturating_sub(at) < QUIET_MS => DeviceState::Runs,
            Some(_) => DeviceState::Nothing,
            None if now.saturating_sub(on_since) < QUIET_MS => DeviceState::Starting,
            None => DeviceState::Nothing,
        }
    }

    /// Takes the state at `now`. True when the window shows another one.
    fn look(&mut self, wanted: bool, now: u64) -> bool {
        let shown = self.at(wanted, now);
        std::mem::replace(&mut self.shown, shown) != shown
    }
}

/// The microphone's state now.
pub(crate) fn microphone(s: &MeetState) -> DeviceState {
    if s.mic_denied {
        return DeviceState::NotAllowed;
    }
    // a synthetic microphone needs no device
    if s.tone_mic {
        return if s.mic_on { DeviceState::Runs } else { DeviceState::Off };
    }
    if s.devices_listed && s.mics.is_empty() {
        return DeviceState::NoDevice;
    }
    s.mic_clock.shown
}

/// The camera's state now.
pub(crate) fn camera(s: &MeetState) -> DeviceState {
    if s.camera_denied {
        return DeviceState::NotAllowed;
    }
    // the test pattern needs no device
    if s.pattern_video {
        return if s.cam_on { DeviceState::Runs } else { DeviceState::Off };
    }
    s.cam_clock.shown
}

/// Looks at the clocks. True when the window changes.
pub(crate) fn tick(s: &mut MeetState) -> bool {
    // a run without devices opens none, so nothing can come
    let listens = s.play_audio && !s.tone_mic && (s.mic_on || s.sound_check.records());
    let previewed = s.room.as_ref().is_some_and(|room| match room.stage {
        Stage::Waiting | Stage::InRoom | Stage::Ended => true,
        Stage::Start | Stage::Opening => false,
    });
    let looks = s.play_audio && !s.pattern_video && s.cam_on && previewed;
    let now = now_ms(s);
    let heard = s.mic_clock.look(listens, now);
    s.cam_clock.look(looks, now) || heard
}

#[cfg(test)]
#[path = "device_state_test.rs"]
mod device_state_test;
