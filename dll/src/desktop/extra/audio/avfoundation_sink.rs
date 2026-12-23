//! Apple (iOS + macOS) audio playback via `objc2` `AVAudioEngine` (since `cpal` requires SDK
//! headers when cross-compiling). Feeds an `AVAudioPlayerNode` into the engine's main mixer.
//!
//! Constraints:
//! - `AVAudioPlayerNode` requires the standard (deinterleaved `f32`) format; scheduling interleaved
//!   buffers can crash or fail silently, so `play` copies interleaved input into planar buffers.
//! - `scheduleBuffer:completionHandler:` queues unboundedly, so `in_flight` tracks pending buffers
//!   via completion callbacks and drops frames once `MAX_IN_FLIGHT` is reached.

use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering},
    Arc, Once,
};

use block2::RcBlock;
use objc2::{rc::Retained, AllocAnyThread};
use objc2_avf_audio::{AVAudioEngine, AVAudioFormat, AVAudioPCMBuffer, AVAudioPlayerNode};

/// Max scheduled-but-unplayed buffers (~160 ms at 20 ms frames) before `play` drops frames
/// to keep playback bounded near realtime.
const MAX_IN_FLIGHT: usize = 8;

/// An open AVAudioEngine playback graph for `AudioSink::play`.
pub(super) struct AvfSink {
    engine: Retained<AVAudioEngine>,
    player: Retained<AVAudioPlayerNode>,
    format: Retained<AVAudioFormat>,
    channels: u16,
    /// Buffers scheduled on the player node whose completion handler has not fired yet.
    in_flight: Arc<AtomicUsize>,
    /// Sample frames in those buffers: what is queued and not heard yet
    /// (`OutputDevice::queued_frames`, a player's clock).
    frames_in_flight: Arc<AtomicU64>,
    /// Incremented by `clear` so completion handlers from pre-clear buffers are ignored.
    generation: Arc<AtomicU64>,
}

// Single-threaded use assumed (same assertion as the cpal/AAudio sinks).
unsafe impl Send for AvfSink {}
unsafe impl Sync for AvfSink {}

impl AvfSink {
    /// Build and start an engine with a player node connected to the main mixer in standard
    /// deinterleaved `f32` format (rejects more than 2 channels).
    ///
    /// `device` is the HAL's id of the output (macOS); `None`: the system's own.
    pub(super) fn open(rate: u32, channels: u16, device: Option<u32>) -> Result<AvfSink, String> {
        // iOS: the default session is silenced by the Ring/Silent switch and the screen lock; the
        // playback category is what a sink that must be heard needs (a no-op on macOS).
        if let Err(why) = crate::desktop::extra::audio_session::activate(
            crate::desktop::extra::audio_session::SessionUse::Playback,
        ) {
            crate::plog_warn!("[audio] {why}: playing in the default session");
        }
        match device {
            Some(id) => Self::start(rate, channels, Some(id)).or_else(|why| {
                crate::plog_warn!("[audio] the chosen speaker does not open ({why}): the system's own is used");
                Self::start(rate, channels, None)
            }),
            None => Self::start(rate, channels, None),
        }
    }

    /// An engine that plays on `device`, or on the system's own.
    fn start(rate: u32, channels: u16, device: Option<u32>) -> Result<AvfSink, String> {
        let ch = channels.max(1) as u32;
        let sample_rate = if rate == 0 { 48_000.0 } else { rate as f64 };
        unsafe {
            let format = match AVAudioFormat::initStandardFormatWithSampleRate_channels(
                AVAudioFormat::alloc(),
                sample_rate,
                ch,
            ) {
                Some(f) => f,
                None => {
                    return Err(format!(
                        "AVAudioEngine cannot play {} Hz x {} channels (its player takes at most \
                         2 channels)",
                        sample_rate, ch
                    ));
                }
            };
            let engine = AVAudioEngine::new();
            let player = AVAudioPlayerNode::new();
            if let Some(id) = device {
                set_output_device(&engine, id)?;
            }
            engine.attachNode(&player);
            let mixer = engine.mainMixerNode();
            engine.connect_to_format(&player, &mixer, Some(&format));
            engine.prepare();
            if engine.startAndReturnError().is_err() {
                return Err(String::from(
                    "AVAudioEngine did not start: no audio output device, or the device refused \
                     the format",
                ));
            }
            player.play();
            Ok(AvfSink {
                engine,
                player,
                format,
                channels: channels.max(1),
                in_flight: Arc::new(AtomicUsize::new(0)),
                frames_in_flight: Arc::new(AtomicU64::new(0)),
                generation: Arc::new(AtomicU64::new(0)),
            })
        }
    }
}

/// Puts the engine's output on the HAL device `id`. To be done before the engine starts.
#[cfg(target_os = "macos")]
fn set_output_device(engine: &AVAudioEngine, id: u32) -> Result<(), String> {
    use objc2::{msg_send, runtime::AnyObject};
    use objc2_foundation::NSError;
    // SAFETY: the output node has an `AUAudioUnit` (macOS 10.13), whose `setDeviceID:error:` takes an `AudioObjectID` (u32).
    unsafe {
        let node = engine.outputNode();
        let unit: objc2::rc::Retained<AnyObject> = msg_send![&*node, AUAudioUnit];
        let set: Result<(), objc2::rc::Retained<NSError>> = msg_send![&*unit, setDeviceID: id, error: _];
        set.map_err(|e| format!("the chosen speaker cannot be used ({})", e.localizedDescription()))
    }
}

/// A phone plays where its system says.
#[cfg(not(target_os = "macos"))]
fn set_output_device(_engine: &AVAudioEngine, _id: u32) -> Result<(), String> {
    Err(String::from("this system chooses the speaker itself"))
}

impl super::OutputDevice for AvfSink {
    /// Deinterleave `samples` into a standard-format PCM buffer and schedule it, dropping the
    /// frame (logged once) if `MAX_IN_FLIGHT` buffers are already queued or allocation fails.
    fn play(&self, samples: &[f32]) -> bool {
        let ch = self.channels.max(1) as usize;
        let frames = samples.len() / ch;
        if frames == 0 {
            return false;
        }
        // Backpressure: never let the scheduled backlog grow past the cap.
        if self.in_flight.load(Ordering::Acquire) >= MAX_IN_FLIGHT {
            static DROPPED: Once = Once::new();
            DROPPED.call_once(|| {
                crate::plog_warn!(
                    "[audio] sink backlog full ({} buffers in flight) - dropping frames (producer \
                     faster than realtime; logged once)",
                    MAX_IN_FLIGHT
                );
            });
            return false;
        }
        unsafe {
            let buf = match AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
                AVAudioPCMBuffer::alloc(),
                &self.format,
                frames as u32,
            ) {
                Some(b) => b,
                None => return false,
            };
            let data = buf.floatChannelData();
            if data.is_null() {
                return false;
            }
            // Standard format = deinterleaved: `data` is an array of `ch`
            // per-channel plane pointers. Strided copy interleaved → planar.
            let planes = std::slice::from_raw_parts(data, ch);
            for (c, plane) in planes.iter().enumerate() {
                let plane = plane.as_ptr();
                for f in 0..frames {
                    *plane.add(f) = samples[f * ch + c];
                }
            }
            buf.setFrameLength(frames as u32);

            // Track the buffer until its completion block fires (AVFoundation retains its own copy
            // of the block); pre-`clear` buffers check `generation` and skip decrementing.
            self.in_flight.fetch_add(1, Ordering::AcqRel);
            self.frames_in_flight
                .fetch_add(frames as u64, Ordering::AcqRel);
            let in_flight = self.in_flight.clone();
            let frames_in_flight = self.frames_in_flight.clone();
            let generation = self.generation.clone();
            let scheduled_in = generation.load(Ordering::Acquire);
            let done = RcBlock::new(move || {
                if generation.load(Ordering::Acquire) == scheduled_in {
                    in_flight.fetch_sub(1, Ordering::AcqRel);
                    frames_in_flight.fetch_sub(frames as u64, Ordering::AcqRel);
                }
            });
            self.player
                .scheduleBuffer_completionHandler(&buf, RcBlock::as_ptr(&done));
        }
        true
    }

    fn queued_frames(&self) -> Option<u64> {
        Some(self.frames_in_flight.load(Ordering::Acquire))
    }

    /// `pause` holds the player node's time and its scheduled buffers;
    /// `play` resumes them.
    fn set_paused(&self, paused: bool) -> bool {
        unsafe {
            if paused {
                self.player.pause();
            } else {
                self.player.play();
            }
        }
        true
    }

    /// Advance `generation`, stop the player node to drop queued buffers, and reset counters.
    fn clear(&self) -> bool {
        self.generation.fetch_add(1, Ordering::AcqRel);
        unsafe { self.player.stop() };
        self.in_flight.store(0, Ordering::Release);
        self.frames_in_flight.store(0, Ordering::Release);
        unsafe { self.player.play() };
        true
    }
}

impl Drop for AvfSink {
    fn drop(&mut self) {
        unsafe { self.engine.stop() };
    }
}
