//! Platform microphone capture source for speech recognition: `AVAudioEngine` tap on macOS/iOS and 16 kHz mono ALSA on Linux.

use super::builtin::MicrophoneSource;

/// The microphone of this platform.
#[must_use]
pub(super) fn platform_source() -> Box<dyn MicrophoneSource> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        Box::new(super::apple::AppleMicrophoneSource)
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::Source)
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
    {
        Box::new(none::Source)
    }
}

/// A platform whose microphone the built-in recognizer cannot use yet.
#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
mod none {
    use super::{super::builtin::Microphone, super::recognizer::Outcome, MicrophoneSource};

    pub(super) struct Source;

    impl MicrophoneSource for Source {
        fn open(&mut self) -> Result<Box<dyn Microphone>, (Outcome, String)> {
            Err((
                Outcome::Unavailable,
                "the built-in recognizer has no microphone on this platform yet".to_string(),
            ))
        }
    }
}

/// ALSA's default capture device, asked for 16 kHz mono (ALSA converts).
#[cfg(target_os = "linux")]
mod linux {
    use super::{
        super::{
            builtin::{Microphone, MODEL_RATE},
            recognizer::Outcome,
        },
        MicrophoneSource,
    };
    use azul_layout::widgets::capture_common::AudioRead;

    pub(super) struct Source;

    impl MicrophoneSource for Source {
        fn open(&mut self) -> Result<Box<dyn Microphone>, (Outcome, String)> {
            let Some(raw) = crate::desktop::extra::audio::raw_microphone() else {
                return Err((Outcome::Unavailable, "this build has no microphone backend".to_string()));
            };
            match (raw.open)(MODEL_RATE, 1, "") {
                Ok(handle) => Ok(Box::new(Capture { raw, handle })),
                Err(why) => Err((Outcome::Unavailable, format!("no microphone could be opened: {why}"))),
            }
        }
    }

    struct Capture {
        raw: crate::desktop::extra::audio::RawMicrophone,
        handle: u64,
    }

    impl Microphone for Capture {
        fn rate(&self) -> u32 {
            MODEL_RATE
        }

        fn read(&mut self, out: &mut Vec<f32>, _wait_ms: u32) -> Result<(), String> {
            // The device blocks for a chunk of about 64 ms.
            match (self.raw.read)(self.handle, out) {
                AudioRead::Frames(_) => Ok(()),
                AudioRead::NothingYet => {
                    out.clear();
                    Ok(())
                }
                AudioRead::Gone => Err(String::from("the microphone is gone")),
            }
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            (self.raw.close)(self.handle);
        }
    }
}
