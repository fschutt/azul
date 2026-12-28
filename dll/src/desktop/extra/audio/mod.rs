//! Audio playback handle (`AudioSink`), matching `MicrophoneWidget` for capture.
//!
//! `AudioSink` owns a platform output stream behind the C-ABI handle convention
//! (`ptr` + `run_destructor`): call [`AudioSink::open`], [`AudioSink::play`],
//! [`AudioSink::is_open`], and [`AudioSink::error_message`].
//!
//! Backends use `OutputDevice` (ALSA on Linux, WASAPI/cpal on Windows, AAudio on
//! Android, AVAudioEngine on Apple). If a device or backend cannot open, the handle
//! remains closed with a diagnostic `error_message()`; headless runs avoid platform audio.

use core::ffi::c_void;

use azul_core::audio::{AudioConfig, AudioFrame};
use azul_css::{AzString, OptionString, StringVec};

#[cfg(target_os = "android")]
mod aaudio;
/// What a read of an AAudio input stream means (pure, so it is tested on every host).
#[cfg(any(target_os = "android", test))]
mod aaudio_read;
#[cfg(target_os = "linux")]
mod alsa;
#[cfg(any(target_os = "ios", target_os = "macos"))]
mod avfoundation_mic;
#[cfg(all(
    any(target_os = "ios", target_os = "macos"),
    feature = "objc2-avf-audio"
))]
mod avfoundation_sink;
/// A microphone's own format made into the one asked for (pure, so it is tested on every host; ALSA and AAudio do it themselves).
#[cfg(any(target_os = "ios", target_os = "macos", target_os = "windows", test))]
mod as_asked;
#[cfg(target_os = "windows")]
mod cpal_mic;
#[cfg(target_os = "windows")]
mod cpal_sink;

// Opus voice coding: the `AudioEncoder` / `AudioDecoder` handles. Always
// present (codegen exposes them); open only where the platform ships an Opus
// engine (AudioToolbox on Apple).
pub mod codec;
pub use codec::{AudioDecoder, AudioEncoder};
// The AudioToolbox Opus engine behind them (dlopen'd, like VideoToolbox).
#[cfg(all(any(target_os = "macos", target_os = "ios"), feature = "libloading"))]
mod opus_apple;
// Acoustic echo cancellation: the `EchoCanceller` handle (pure Rust, every
// target).
pub mod echo;
pub use echo::EchoCanceller;
// The arithmetic of playing decoded audio (chunks, rates, channels, gain,
// levels, which track is heard): pure, every target.
pub(crate) mod playback;
// Audio files decoded (MP3 / AAC / FLAC / ...): the `AudioFileDecoder` handle,
// on Symphonia (feature `audio-decode`).
pub mod decode;
pub use decode::{AudioFileDecoder, AudioFileInfo, OptionAudioFileInfo};
// Playing audio files (gapless queue, seek, pause, volume, what is heard):
// the `AudioPlayer` handle, a decode thread feeding an `AudioSink`.
pub mod player;
pub use player::{AudioPlayer, AudioPlayerState};

/// Internal playback state behind an open `AudioSink` handle.
struct AudioSinkInner {
    /// Platform output stream, or `None` for a headless synthetic sink that discards audio.
    device: Option<Box<dyn OutputDevice>>,
    /// Frames the output took (see [`AudioSink::frames_played`]).
    frames_played: u64,
    /// The format the sink was opened for.
    config: AudioConfig,
    /// Sample frames (per channel) the output took and did not drop
    /// ([`AudioSink::clear`] takes the dropped ones back off).
    samples_taken: u64,
    /// The synthetic sink plays what it takes in real time, by this clock
    /// (a real device reports what it has queued itself).
    clock: playback::RealTimeClock,
    /// The monotonic origin of `clock`'s times.
    epoch: std::time::Instant,
}

impl AudioSinkInner {
    fn new(device: Option<Box<dyn OutputDevice>>, config: AudioConfig) -> Self {
        Self {
            device,
            frames_played: 0,
            config,
            samples_taken: 0,
            clock: playback::RealTimeClock::new(config.sample_rate),
            epoch: std::time::Instant::now(),
        }
    }

    /// Seconds since the sink opened (the synthetic clock's time).
    fn now_s(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Sample frames taken and not heard yet: the device's word, or the
    /// synthetic sink's real-time clock; a device that cannot tell has none.
    fn queued(&self) -> u64 {
        match &self.device {
            Some(device) => device
                .queued_frames()
                .unwrap_or(0)
                .min(self.samples_taken),
            None => self
                .samples_taken
                .saturating_sub(self.clock.played(self.samples_taken, self.now_s())),
        }
    }
}

/// One open platform output stream (ALSA, cpal / WASAPI, AAudio,
/// AVAudioEngine): the seam between the `AudioSink` handle and the device.
/// Each backend's `open` returns one of these, or a readable reason why not.
trait OutputDevice {
    /// Hands interleaved f32 `samples` to the device. False when the device
    /// did not take them (its queue is full, the write failed): that frame
    /// was never heard, so `frames_played` does not count it.
    fn play(&self, samples: &[f32]) -> bool;

    /// Sample frames (per channel) handed to the device and not heard yet;
    /// `None` when the device cannot tell (a blocking write that returns once
    /// the frames are nearly out): the sink then counts them as heard.
    fn queued_frames(&self) -> Option<u64> {
        None
    }

    /// Holds (`true`) or resumes (`false`) playback, keeping what is queued.
    /// False when this device cannot pause (the caller stops feeding it).
    fn set_paused(&self, paused: bool) -> bool {
        let _ = paused;
        false
    }

    /// Drops what is queued and not heard yet (a seek). False when this
    /// device cannot (what it has queued plays out).
    fn clear(&self) -> bool {
        false
    }
}

/// Says once per opening that a chosen device is not there and the system's own is used.
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn say_gone(what: &str, name: &str) {
    crate::plog_warn!("[audio] the {what} {name:?} is not there: the system's own is used");
}

/// Opens the chosen device, and the system's own where none is chosen, it is gone, or it does not open.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn chosen_or_own<D, T, E: core::fmt::Display>(
    what: &str,
    name: &str,
    chosen: Option<D>,
    own: impl FnOnce() -> Option<D>,
    none: E,
    open: impl Fn(D) -> Result<T, E>,
) -> Result<T, E> {
    match chosen {
        Some(device) => match open(device) {
            Ok(opened) => return Ok(opened),
            Err(why) => crate::plog_warn!("[audio] the {what} {name:?} does not open ({why}): the system's own is used"),
        },
        None if !name.is_empty() => say_gone(what, name),
        None => {}
    }
    own().map_or(Err(none), open)
}

/// This build's output device for `config`, the one called `device` (empty,
/// or gone: the system's own), or a readable reason there is
/// none (no device, no backend, or the device refuses the format).
fn platform_output(config: AudioConfig, device: &str) -> Result<Box<dyn OutputDevice>, String> {
    // a phone chooses the speaker itself
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let _ = device;
    #[cfg(target_os = "linux")]
    {
        alsa::AlsaPcm::open(config.sample_rate, u32::from(config.channels), device)
            .map(|pcm| Box::new(pcm) as Box<dyn OutputDevice>)
    }
    #[cfg(target_os = "windows")]
    {
        cpal_sink::CpalSink::open(config.sample_rate, config.channels, device)
            .map(|sink| Box::new(sink) as Box<dyn OutputDevice>)
    }
    #[cfg(target_os = "android")]
    {
        aaudio::AAudioSink::open(config.sample_rate, config.channels)
            .map(|sink| Box::new(sink) as Box<dyn OutputDevice>)
    }
    #[cfg(all(
        any(target_os = "ios", target_os = "macos"),
        feature = "objc2-avf-audio"
    ))]
    {
        #[cfg(target_os = "macos")]
        let id = output_id(device);
        #[cfg(not(target_os = "macos"))]
        let id = None;
        avfoundation_sink::AvfSink::open(config.sample_rate, config.channels, id)
            .map(|sink| Box::new(sink) as Box<dyn OutputDevice>)
    }
    #[cfg(all(
        any(target_os = "ios", target_os = "macos"),
        not(feature = "objc2-avf-audio")
    ))]
    {
        let _ = config;
        Err(String::from(
            "this build has no audio output (the dll was built without the objc2-avf-audio \
             feature)",
        ))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "android",
        target_os = "ios",
        target_os = "macos"
    )))]
    {
        let _ = config;
        Err(String::from(
            "this platform has no audio output backend in azul yet",
        ))
    }
}

/// Audio output stream handle opened via `AudioSink::open`, fed `AudioFrame`s with `play`, and stopped on drop (uses `run_destructor` + `Drop` for C ABI safety).
#[repr(C)]
pub struct AudioSink {
    /// Opaque pointer to the engine-side `AudioSinkInner` (or null when not
    /// open / on failure).
    pub ptr: *mut c_void,
    /// Why the sink did not open (`AudioSink::error_message`); `None` while
    /// open, after `close` and on a default handle. Sits before the 1-byte
    /// `run_destructor` so the struct has no padding between fields.
    pub error: OptionString,
    /// Whether this handle owns (and on drop frees) the engine resource.
    pub run_destructor: bool,
}

impl Clone for AudioSink {
    fn clone(&self) -> Self {
        // Non-owning shallow handle copy - only the original frees the engine
        // (the FFI handle convention). The reason is plain data: copied.
        AudioSink {
            ptr: self.ptr,
            error: self.error.clone(),
            run_destructor: false,
        }
    }
}

impl Default for AudioSink {
    fn default() -> Self {
        AudioSink {
            ptr: core::ptr::null_mut(),
            error: OptionString::None,
            run_destructor: false,
        }
    }
}

impl AudioSink {
    /// Opens an audio output stream for `config`; returns a closed handle on failure (`error_message` explains why).
    ///
    /// # Arguments
    ///
    /// * `config` - Config parameter (`AudioConfig`, passed as `AudioConfig`).
    ///
    /// # Returns
    ///
    /// A new `AudioSink` instance initialized via `open` (for example `AudioSink::open(...)`).
    pub fn open(config: AudioConfig) -> AudioSink {
        Self::open_on_device(config, AzString::from_const_str(""))
    }

    /// Opens an audio output stream for `config` on the speaker called `device`. One that is not there any more: the system's own is opened. A phone always uses the system's.
    ///
    /// # Arguments
    ///
    /// * `config` - Config parameter (`AudioConfig`, passed as `AudioConfig`).
    /// * `device` - A name out of `AudioDeviceList.outputs`; empty for the system's own speaker.
    ///
    /// # Returns
    ///
    /// A new `AudioSink` instance initialized via `open_on_device` (for example `AudioSink::open_on_device(...)`).
    pub fn open_on_device(config: AudioConfig, device: AzString) -> AudioSink {
        use azul_layout::request::mock::{self, DeviceKind, MockDevice};
        let mocked = mock::device(DeviceKind::AudioSink);
        if mocked == MockDevice::Unavailable {
            mock::record_unavailable_device(DeviceKind::AudioSink);
        }
        Self::open_as(config, device.as_str(), mocked)
    }

    /// [`open`](Self::open) once the mock store has decided what `open`
    /// resolves to (split out so tests need not arm the process-wide store).
    fn open_as(config: AudioConfig, name: &str, device: azul_layout::request::mock::MockDevice) -> AudioSink {
        use azul_layout::request::mock::{DeviceKind, MockDevice};
        match device {
            MockDevice::Real => Self::open_on(config, platform_output(config, name)),
            MockDevice::Unavailable => Self::closed(DeviceKind::AudioSink.unavailable_message()),
            MockDevice::Synthetic => {
                crate::plog_info!(
                    "[audio] headless run: a synthetic sink that counts frames, no device \
                     ({}Hz x{}ch)",
                    config.sample_rate,
                    config.channels
                );
                Self::from_inner(AudioSinkInner::new(None, config))
            }
        }
    }

    /// A sink on `output`: the platform device, or why there is none. The
    /// seam the tests open sinks through (a real device cannot be made to
    /// fail on demand).
    fn open_on(config: AudioConfig, output: Result<Box<dyn OutputDevice>, String>) -> AudioSink {
        match output {
            Ok(device) => {
                crate::plog_info!(
                    "[audio] sink open: {}Hz x{}ch (f32 interleaved)",
                    config.sample_rate,
                    config.channels
                );
                Self::from_inner(AudioSinkInner::new(Some(device), config))
            }
            Err(why) => {
                crate::plog_warn!(
                    "[audio] AudioSink::open ({}Hz x{}ch): {} - the handle is closed \
                     (is_open() false), nothing will play",
                    config.sample_rate,
                    config.channels,
                    why
                );
                Self::closed(why)
            }
        }
    }

    /// A closed handle that says `why`.
    fn closed(why: String) -> AudioSink {
        AudioSink {
            ptr: core::ptr::null_mut(),
            error: OptionString::Some(AzString::from(why)),
            run_destructor: false,
        }
    }

    fn from_inner(inner: AudioSinkInner) -> AudioSink {
        AudioSink {
            ptr: Box::into_raw(Box::new(inner)) as *mut c_void,
            error: OptionString::None,
            run_destructor: true,
        }
    }

    /// Whether the sink is open: an output device opened (or a headless run
    /// asked for the synthetic sink) and `close` has not been called.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    pub fn is_open(&self) -> bool {
        !self.ptr.is_null()
    }

    /// Submits an interleaved `f32` `AudioFrame` to the output device without blocking, returning `false` if closed or full.
    ///
    /// # Arguments
    ///
    /// * `frame` - Frame parameter (`AudioFrame`, passed as `AudioFrame`).
    ///
    /// # Returns
    ///
    /// `true` if `try_play` succeeded or matched, or `false` otherwise.
    pub fn try_play(&self, frame: AudioFrame) -> bool {
        let Some(inner) = (unsafe { (self.ptr as *mut AudioSinkInner).as_mut() }) else {
            return false;
        };
        let samples: &[f32] = frame.samples.as_ref();
        let frames = (samples.len() / usize::from(inner.config.channels.max(1))) as u64;
        let taken = match &inner.device {
            Some(device) => device.play(samples),
            // Headless synthetic sink: accepts every frame in real time without audio output.
            None => {
                let now = inner.now_s();
                inner.clock.on_take(inner.samples_taken, now);
                true
            }
        };
        if taken {
            inner.frames_played = inner.frames_played.wrapping_add(1);
            inner.samples_taken = inner.samples_taken.saturating_add(frames);
        }
        taken
    }

    /// Returns the number of sample frames queued in the output device and not yet played (`0` if closed or unreported by the backend).
    ///
    /// # Returns
    ///
    /// Computed `u64` result (for example `0` or `1`).
    pub fn queued_frames(&self) -> u64 {
        unsafe { (self.ptr as *const AudioSinkInner).as_ref() }.map_or(0, AudioSinkInner::queued)
    }

    /// Returns the number of sample frames per channel played so far (`0` on a closed handle).
    ///
    /// # Returns
    ///
    /// Computed `u64` result (for example `0` or `1`).
    pub fn samples_played(&self) -> u64 {
        unsafe { (self.ptr as *const AudioSinkInner).as_ref() }
            .map_or(0, |inner| inner.samples_taken.saturating_sub(inner.queued()))
    }

    /// Holds playback where it is, keeping what is queued (the position
    /// stops). False when the device cannot pause: stop feeding it instead,
    /// what is queued plays out.
    ///
    /// # Returns
    ///
    /// `true` if `pause` succeeded or matched, or `false` otherwise.
    pub fn pause(&self) -> bool {
        let Some(inner) = (unsafe { (self.ptr as *mut AudioSinkInner).as_mut() }) else {
            return false;
        };
        match &inner.device {
            Some(device) => device.set_paused(true),
            None => {
                let now = inner.now_s();
                inner.clock.pause(inner.samples_taken, now);
                true
            }
        }
    }

    /// Plays on after `pause`.
    pub fn resume(&self) {
        let Some(inner) = (unsafe { (self.ptr as *mut AudioSinkInner).as_mut() }) else {
            return;
        };
        match &inner.device {
            Some(device) => {
                let _ = device.set_paused(false);
            }
            None => {
                let now = inner.now_s();
                inner.clock.resume(now);
            }
        }
    }

    /// Discards queued unplayed audio frames without resetting `samples_played`, returning `false` if unsupported.
    ///
    /// # Returns
    ///
    /// `true` if `clear` succeeded or matched, or `false` otherwise.
    pub fn clear(&self) -> bool {
        let Some(inner) = (unsafe { (self.ptr as *mut AudioSinkInner).as_mut() }) else {
            return false;
        };
        let queued = inner.queued();
        let dropped = match &inner.device {
            Some(device) => device.clear(),
            None => true,
        };
        if dropped {
            // The dropped frames were never heard: what remains taken is
            // exactly what was played, so `samples_played` does not move.
            inner.samples_taken = inner.samples_taken.saturating_sub(queued);
            if inner.device.is_none() {
                inner.clock.clear(inner.samples_taken);
            }
        }
        dropped
    }

    /// The format the sink was opened for (`AudioConfig::default()` on a
    /// closed handle).
    ///
    /// # Returns
    ///
    /// Resulting `AudioConfig` value from `AudioSink::config`.
    pub fn config(&self) -> AudioConfig {
        unsafe { (self.ptr as *const AudioSinkInner).as_ref() }
            .map_or_else(AudioConfig::default, |inner| inner.config)
    }

    /// Sends interleaved `f32` samples in `frame` to the output device (no-op on a closed handle).
    ///
    /// # Arguments
    ///
    /// * `frame` - Frame parameter (`AudioFrame`, passed as `AudioFrame`).
    pub fn play(&self, frame: AudioFrame) {
        let _ = self.try_play(frame);
    }

    /// Returns the number of sample frames accepted by the output device so far (`0` on a closed handle).
    ///
    /// # Returns
    ///
    /// Computed `u64` result (for example `0` or `1`).
    pub fn frames_played(&self) -> u64 {
        unsafe { (self.ptr as *const AudioSinkInner).as_ref() }
            .map(|i| i.frames_played)
            .unwrap_or(0)
    }

    /// Returns a user-facing reason why the audio sink failed to open, or `None` while open, after `close`, or on a default handle.
    ///
    /// # Returns
    ///
    /// `OptionString::Some(String)` when available, or `OptionString::None` if absent.
    pub fn error_message(&self) -> OptionString {
        self.error.clone()
    }

    /// Stop playback + release the output. (Dropping the handle does this too;
    /// `close` is for explicit/FFI control.)
    pub fn close(&mut self) {
        self.drop_inner();
    }

    fn drop_inner(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            unsafe {
                drop(Box::from_raw(self.ptr as *mut AudioSinkInner));
            }
        }
        self.ptr = core::ptr::null_mut();
        self.run_destructor = false;
    }
}

impl Drop for AudioSink {
    fn drop(&mut self) {
        self.drop_inner();
    }
}

/// Register the platform microphone-capture backend with the layout seam, once.
/// Called by `App::run` with the App's services (`extra::ensure_platform_backends`), before the
/// first window, so `MicrophoneWidget` captures real audio where a backend exists (ALSA on
/// Linux); a no-op everywhere else (the widget keeps its test tone).
pub fn ensure_mic_backend() {
    #[cfg(target_os = "linux")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            azul_layout::widgets::capture_common::register_mic_backend(
                azul_layout::widgets::capture_common::AudioCaptureVTable {
                    open: alsa::mic_open,
                    read: alsa::mic_read,
                    close: alsa::mic_close,
                },
            );
        });
    }
    #[cfg(target_os = "windows")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            azul_layout::widgets::capture_common::register_mic_backend(
                azul_layout::widgets::capture_common::AudioCaptureVTable {
                    open: cpal_mic::mic_open,
                    read: cpal_mic::mic_read,
                    close: cpal_mic::mic_close,
                },
            );
        });
    }
    #[cfg(target_os = "android")]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            azul_layout::widgets::capture_common::register_mic_backend(
                azul_layout::widgets::capture_common::AudioCaptureVTable {
                    open: aaudio::mic_open,
                    read: aaudio::mic_read,
                    close: aaudio::mic_close,
                },
            );
        });
    }
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            azul_layout::widgets::capture_common::register_mic_backend(
                azul_layout::widgets::capture_common::AudioCaptureVTable {
                    open: avfoundation_mic::mic_open,
                    read: avfoundation_mic::mic_read,
                    close: avfoundation_mic::mic_close,
                },
            );
        });
    }
}

/// A microphone as a plain set of functions: open at `rate` Hz x `channels`, read what was
/// captured (interleaved `f32`), close. The speech recognizers call them
/// themselves, because they need the samples and not a widget.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
pub(crate) struct RawMicrophone {
    pub open: fn(sample_rate: u32, channels: u16, device: &str) -> Result<u64, azul_layout::widgets::capture_common::DeviceClosed>,
    pub read: fn(handle: u64, out: &mut Vec<f32>) -> azul_layout::widgets::capture_common::AudioRead,
    pub close: fn(handle: u64),
}

/// The microphone of this platform as plain functions (ALSA, which delivers the rate asked for).
#[cfg(target_os = "linux")]
pub(crate) fn raw_microphone() -> Option<RawMicrophone> {
    Some(RawMicrophone {
        open: alsa::mic_open,
        read: alsa::mic_read,
        close: alsa::mic_close,
    })
}

/// Enumerated output (sink) and input (source) audio devices by name (duplex devices appear in both lists).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct AudioDeviceList {
    /// Output device names (speakers / headphones / HDMI / monitors).
    pub outputs: StringVec,
    /// Input device names (microphones / line-in / loopback).
    pub inputs: StringVec,
}

/// Result of `AudioDeviceList::enumerate`.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct AudioDeviceListResult {
    /// Enumerated audio input and output devices returned by device enumeration.
    pub devices: AudioDeviceList,
}

azul_css::impl_option!(
    AudioDeviceListResult,
    OptionAudioDeviceListResult,
    copy = false,
    [Debug, Clone]
);

impl AudioDeviceListResult {
    /// Downcast the `result` RefAny delivered to a ResumeCallback.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionAudioDeviceListResult::Some(AudioDeviceListResult)` when available, or `OptionAudioDeviceListResult::None` if absent.
    pub fn downcast(mut result: azul_core::refany::RefAny) -> OptionAudioDeviceListResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

impl AudioDeviceList {
    /// Enumerates available audio input and output devices and invokes `on_result` with an `AudioDeviceListResult`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `AudioDeviceList::enumerate` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `AudioDeviceList::enumerate`.
    pub fn enumerate(
        data: azul_core::refany::RefAny,
        on_result: azul_layout::callbacks::ResumeCallback,
    ) -> azul_core::task::RequestId {
        if let Some(devices) = Self::mocked() {
            return azul_layout::request::complete(data, on_result, AudioDeviceListResult { devices });
        }
        // The sound server is asked on a thread of its own: one that hangs does not stop the window.
        let (sent, answer) = std::sync::mpsc::channel();
        let asked = std::thread::Builder::new().name("azul-audio-devices".into()).spawn(move || {
            drop(sent.send(Self::of_this_computer()));
            crate::desktop::loop_waker::wake();
        });
        if asked.is_err() {
            return azul_layout::request::complete(data, on_result, AudioDeviceListResult { devices: Self::none() });
        }
        let poll = move || {
            let devices = match answer.try_recv() {
                Ok(devices) => devices,
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Self::none(),
            };
            Some(azul_core::refany::RefAny::new(AudioDeviceListResult { devices }))
        };
        azul_layout::request::defer(data, on_result, Box::new(poll))
    }

    fn none() -> AudioDeviceList {
        AudioDeviceList { outputs: StringVec::from_vec(Vec::new()), inputs: StringVec::from_vec(Vec::new()) }
    }

    /// The lists of the mock store in a scripted run: never the machine's real devices. A run that armed none gets empty lists
    /// (recorded as unmocked).
    fn mocked() -> Option<AudioDeviceList> {
        match azul_layout::request::mock::take_audio_devices() {
            azul_layout::request::mock::Answer::NotArmed => None,
            azul_layout::request::mock::Answer::Mocked((outputs, inputs)) => {
                Some(AudioDeviceList { outputs: StringVec::from_vec(outputs), inputs: StringVec::from_vec(inputs) })
            }
            azul_layout::request::mock::Answer::Unmocked => Some(Self::none()),
        }
    }

    /// The devices, read now.
    fn of_this_computer() -> AudioDeviceList {
        #[cfg(target_os = "linux")]
        {
            AudioDeviceList {
                outputs: pactl_device_names("sinks"),
                inputs: pactl_device_names("sources"),
            }
        }
        #[cfg(target_os = "macos")]
        {
            let (outputs, inputs) = coreaudio_device_names();
            AudioDeviceList { outputs, inputs }
        }
        #[cfg(target_os = "windows")]
        {
            use cpal::traits::{DeviceTrait, HostTrait};
            let host = cpal::default_host();
            let outputs: Vec<AzString> = host
                .output_devices()
                .map(|list| list.filter_map(|d| d.name().ok()).map(AzString::from).collect())
                .unwrap_or_default();
            let inputs: Vec<AzString> = host
                .input_devices()
                .map(|list| list.filter_map(|d| d.name().ok()).map(AzString::from).collect())
                .unwrap_or_default();
            AudioDeviceList {
                outputs: StringVec::from_vec(outputs),
                inputs: StringVec::from_vec(inputs),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            AudioDeviceList {
                outputs: StringVec::from_vec(Vec::new()),
                inputs: StringVec::from_vec(Vec::new()),
            }
        }
    }
}

/// Names from `pactl list short <kind>` (kind = "sinks" | "sources"): the 2nd
/// tab-separated column of each line.
#[cfg(target_os = "linux")]
fn pactl_device_names(kind: &str) -> StringVec {
    use crate::desktop::desktop_tools::{answer, Patience};
    let text = answer("pactl", &["list", "short", kind], &Patience::of(std::time::Duration::from_secs(5))).unwrap_or_default();
    let names: Vec<AzString> = text
        .lines()
        .filter_map(|l| l.split('\t').nth(1))
        // the sound of a speaker is no microphone
        .filter(|n| !n.is_empty() && !n.ends_with(".monitor"))
        .map(AzString::from)
        .collect();
    StringVec::from_vec(names)
}

/// The id of the output called `name`; `None` for the system's own (an empty name, or a device that is gone).
#[cfg(all(target_os = "macos", feature = "objc2-avf-audio"))]
fn output_id(name: &str) -> Option<u32> {
    if name.is_empty() {
        return None;
    }
    let id = coreaudio_devices().into_iter().find(|d| d.output && d.name == name).map(|d| d.id);
    if id.is_none() {
        say_gone("speaker", name);
    }
    id
}

/// The names of the outputs and of the inputs.
#[cfg(target_os = "macos")]
fn coreaudio_device_names() -> (StringVec, StringVec) {
    let devices = coreaudio_devices();
    let names = |wanted: fn(&HalDevice) -> bool| StringVec::from_vec(devices.iter().filter(|d| wanted(d)).map(|d| AzString::from(d.name.as_str())).collect());
    (names(|d| d.output), names(|d| d.input))
}

/// An audio device as the HAL knows it.
#[cfg(target_os = "macos")]
struct HalDevice {
    id: u32,
    name: String,
    output: bool,
    input: bool,
}

/// The devices of the CoreAudio HAL via runtime `dlopen`.
///
/// Loads `CoreAudio.framework` lazily with `libloading` so cross-compiles stay clean,
/// queries `kAudioHardwarePropertyDevices`, and classifies each device by non-empty
/// input/output `AudioBufferList` stream configurations (duplex devices appear in both).
#[cfg(target_os = "macos")]
fn coreaudio_devices() -> Vec<HalDevice> {
    use core::ptr::NonNull;
    use std::sync::OnceLock;

    use objc2_core_foundation::{CFRetained, CFString};

    /// `AudioObjectPropertyAddress` (CoreAudio/AudioHardwareBase.h).
    #[repr(C)]
    struct PropAddr {
        selector: u32,
        scope: u32,
        element: u32,
    }

    type GetSizeFn =
        unsafe extern "C" fn(u32, *const PropAddr, u32, *const c_void, *mut u32) -> i32;
    type GetDataFn = unsafe extern "C" fn(
        u32,
        *const PropAddr,
        u32,
        *const c_void,
        *mut u32,
        *mut c_void,
    ) -> i32;

    struct HalFns {
        get_size: GetSizeFn,
        get_data: GetDataFn,
    }

    static HAL: OnceLock<Option<(libloading::Library, HalFns)>> = OnceLock::new();
    let fns = HAL
        .get_or_init(|| unsafe {
            let lib = crate::desktop::open_first_lib(&[
                "/System/Library/Frameworks/CoreAudio.framework/CoreAudio"
            ])?;
            let fns = HalFns {
                get_size: *lib.get(b"AudioObjectGetPropertyDataSize\0").ok()?,
                get_data: *lib.get(b"AudioObjectGetPropertyData\0").ok()?,
            };
            Some((lib, fns))
        })
        .as_ref()
        .map(|(_, f)| f);
    let fns = match fns {
        Some(f) => f,
        None => {
            crate::plog_warn!("[audio] CoreAudio.framework not loadable - no device names");
            return Vec::new();
        }
    };

    // FourCC property selectors / scopes (CoreAudio/AudioHardware.h).
    const SYSTEM_OBJECT: u32 = 1; // kAudioObjectSystemObject
    const SEL_DEVICES: u32 = 0x6465_7623; // 'dev#' kAudioHardwarePropertyDevices
    const SEL_NAME: u32 = 0x6C6E_616D; // 'lnam' kAudioDevicePropertyDeviceNameCFString
    const SEL_STREAM_CFG: u32 = 0x736C_6179; // 'slay' kAudioDevicePropertyStreamConfiguration
    const SCOPE_GLOBAL: u32 = 0x676C_6F62; // 'glob'
    const SCOPE_INPUT: u32 = 0x696E_7074; // 'inpt'
    const SCOPE_OUTPUT: u32 = 0x6F75_7470; // 'outp'

    /// Whether the device has any stream buffers in `scope` (input/output):
    /// fetch the scope's AudioBufferList and check `mNumberBuffers > 0`.
    unsafe fn has_buffers(fns: &HalFns, device: u32, scope: u32) -> bool {
        let addr = PropAddr {
            selector: SEL_STREAM_CFG,
            scope,
            element: 0,
        };
        let mut size = 0u32;
        if unsafe { (fns.get_size)(device, &addr, 0, core::ptr::null(), &mut size) } != 0
            || size < 4
        {
            return false;
        }
        let mut buf = vec![0u8; size as usize];
        if unsafe {
            (fns.get_data)(
                device,
                &addr,
                0,
                core::ptr::null(),
                &mut size,
                buf.as_mut_ptr() as *mut c_void,
            )
        } != 0
            || (size as usize) < 4
        {
            return false;
        }
        // AudioBufferList starts with `UInt32 mNumberBuffers`.
        u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) > 0
    }

    let mut devices: Vec<HalDevice> = Vec::new();
    unsafe {
        // All device IDs on the system object.
        let addr = PropAddr {
            selector: SEL_DEVICES,
            scope: SCOPE_GLOBAL,
            element: 0,
        };
        let mut size = 0u32;
        if (fns.get_size)(SYSTEM_OBJECT, &addr, 0, core::ptr::null(), &mut size) != 0 || size < 4 {
            return Vec::new();
        }
        let mut ids = vec![0u32; size as usize / 4];
        if (fns.get_data)(
            SYSTEM_OBJECT,
            &addr,
            0,
            core::ptr::null(),
            &mut size,
            ids.as_mut_ptr() as *mut c_void,
        ) != 0
        {
            return Vec::new();
        }
        ids.truncate(size as usize / 4);

        for id in ids {
            // Device name: a +1-retained CFStringRef the caller must release —
            // CFRetained::from_raw takes over exactly that reference.
            let addr = PropAddr {
                selector: SEL_NAME,
                scope: SCOPE_GLOBAL,
                element: 0,
            };
            let mut cf: *mut c_void = core::ptr::null_mut();
            let mut size = size_of::<*mut c_void>() as u32;
            let cf_out: *mut *mut c_void = &mut cf;
            if (fns.get_data)(
                id,
                &addr,
                0,
                core::ptr::null(),
                &mut size,
                cf_out as *mut c_void,
            ) != 0
            {
                continue;
            }
            let name = match NonNull::new(cf as *mut CFString) {
                Some(p) => CFRetained::from_raw(p).to_string(),
                None => continue,
            };
            if name.is_empty() {
                continue;
            }
            devices.push(HalDevice { id, output: has_buffers(fns, id, SCOPE_OUTPUT), input: has_buffers(fns, id, SCOPE_INPUT), name });
        }
    }
    devices
}

#[cfg(test)]
mod headless_sink_tests {
    use std::sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    };

    use azul_core::audio::{AudioConfig, AudioFrame};
    use azul_css::{F32Vec, OptionString};
    use azul_layout::request::mock::MockDevice;

    use super::{AudioSink, OutputDevice};

    const CONFIG: AudioConfig = AudioConfig {
        sample_rate: 48_000,
        channels: 1,
    };

    fn chunk() -> AudioFrame {
        AudioFrame {
            sample_rate: 48_000,
            channels: 1,
            samples: F32Vec::from_vec(vec![0.25; 960]),
        }
    }

    /// A headless run that did not ask for a synthetic audio output opens
    /// none: the handle says so (`is_open()` false), and playing into it is a
    /// no-op, never a sound.
    #[test]
    fn a_headless_audio_sink_opens_no_device_and_is_not_open() {
        let sink = AudioSink::open_as(CONFIG, "", MockDevice::Unavailable);
        assert!(!sink.is_open());
        sink.play(chunk());
        assert_eq!(sink.frames_played(), 0);
    }

    /// A synthetic headless sink accepts frames and counts them without audio output.
    #[test]
    fn a_synthetic_audio_sink_counts_the_frames_it_is_given() {
        let mut sink = AudioSink::open_as(CONFIG, "", MockDevice::Synthetic);
        assert!(sink.is_open());
        for _ in 0..3 {
            sink.play(chunk());
        }
        assert_eq!(sink.frames_played(), 3);
        sink.close();
        assert!(!sink.is_open());
    }

    /// The reason a sink gives for not being open, as plain text.
    fn reason(sink: &AudioSink) -> Option<String> {
        match sink.error_message() {
            OptionString::Some(why) => Some(why.as_str().to_string()),
            OptionString::None => None,
        }
    }

    /// A stand-in output device: takes every other frame (its queue is full
    /// for the rest) and counts every frame it is handed.
    struct TakesEveryOther {
        handed: Arc<AtomicU32>,
    }

    impl OutputDevice for TakesEveryOther {
        fn play(&self, samples: &[f32]) -> bool {
            assert_eq!(samples.len(), 960, "the frame's samples reach the device");
            let n = self.handed.fetch_add(1, Ordering::SeqCst) + 1;
            n % 2 == 1
        }
    }

    /// An output that fails to open returns a closed handle explaining why
    /// instead of silently dropping audio.
    #[test]
    fn a_device_that_does_not_open_gives_a_closed_handle_that_says_why() {
        let why = "the output device refused 48000 Hz x 1 f32";
        let sink = AudioSink::open_on(CONFIG, Err(String::from(why)));
        assert!(!sink.is_open());
        assert_eq!(reason(&sink).as_deref(), Some(why));
        sink.play(chunk());
        assert_eq!(sink.frames_played(), 0);
        // A copy of the handle carries the reason too.
        assert_eq!(reason(&sink.clone()).as_deref(), Some(why));
    }

    /// `frames_played` counts only frames accepted by the device, excluding dropped writes.
    #[test]
    fn frames_played_counts_only_the_frames_the_device_took() {
        let handed = Arc::new(AtomicU32::new(0));
        let device: Box<dyn OutputDevice> = Box::new(TakesEveryOther {
            handed: handed.clone(),
        });
        let mut sink = AudioSink::open_on(CONFIG, Ok(device));
        assert!(sink.is_open());
        assert_eq!(reason(&sink), None);
        for _ in 0..4 {
            sink.play(chunk());
        }
        assert_eq!(
            handed.load(Ordering::SeqCst),
            4,
            "every frame reached the device"
        );
        assert_eq!(sink.frames_played(), 2, "only the two it took count");
        sink.close();
        assert!(!sink.is_open());
        assert_eq!(reason(&sink), None, "closing on purpose is not an error");
    }

    /// `try_play` says whether the output took the frame: a full device queue
    /// is "not taken", so a player offers the same frame again.
    #[test]
    fn try_play_says_whether_the_output_took_the_frame() {
        let handed = Arc::new(AtomicU32::new(0));
        let device: Box<dyn OutputDevice> = Box::new(TakesEveryOther {
            handed: handed.clone(),
        });
        let sink = AudioSink::open_on(CONFIG, Ok(device));
        assert!(sink.try_play(chunk()));
        assert!(!sink.try_play(chunk()));
        assert!(sink.try_play(chunk()));
        assert!(!AudioSink::default().try_play(chunk()), "a closed sink takes nothing");
        assert_eq!(sink.config(), CONFIG);
    }

    /// The headless synthetic sink plays what it takes in real time: right
    /// after a frame it is queued, once the wall clock ran past it it is
    /// heard - so a headless player's position moves like a real one's.
    #[test]
    fn a_synthetic_sink_plays_what_it_takes_in_real_time() {
        let sink = AudioSink::open_as(CONFIG, "", MockDevice::Synthetic);
        // 4800 frames: 100 ms at 48 kHz.
        let frame = AudioFrame {
            sample_rate: 48_000,
            channels: 1,
            samples: F32Vec::from_vec(vec![0.25; 4800]),
        };
        assert!(sink.try_play(frame));
        assert!(
            sink.queued_frames() >= 2400,
            "most of it is still queued: {}",
            sink.queued_frames()
        );
        assert!(sink.samples_played() <= 2400);
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert_eq!(sink.queued_frames(), 0);
        assert_eq!(sink.samples_played(), 4800);
    }

    /// Paused, the synthetic sink's position holds; cleared, what was queued
    /// is gone and the position stays where the listener was.
    #[test]
    fn a_paused_synthetic_sink_holds_and_a_cleared_one_drops_its_queue() {
        let sink = AudioSink::open_as(CONFIG, "", MockDevice::Synthetic);
        let second = AudioFrame {
            sample_rate: 48_000,
            channels: 1,
            samples: F32Vec::from_vec(vec![0.25; 48_000]),
        };
        assert!(sink.try_play(second));
        assert!(sink.pause());
        let held = sink.samples_played();
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert_eq!(sink.samples_played(), held, "paused: the position holds");
        assert!(sink.clear());
        assert_eq!(sink.queued_frames(), 0, "cleared: nothing queued");
        assert_eq!(sink.samples_played(), held, "cleared: the listener is where they were");
        sink.resume();
    }

    /// A device that reports its queue: the sink reports the same queue, a
    /// pause and a clear reach the device, and a clear takes the dropped
    /// frames back off what was taken, so the played count never jumps.
    #[test]
    fn a_device_queue_pause_and_clear_reach_the_device_and_played_never_jumps() {
        let state = Arc::new(Mutex::new(QueueState::default()));
        let device: Box<dyn OutputDevice> = Box::new(Queueing {
            state: state.clone(),
        });
        let sink = AudioSink::open_on(CONFIG, Ok(device));
        assert!(sink.try_play(chunk()));
        assert!(sink.try_play(chunk()));
        // 1920 frames taken; the device has played 500 of them.
        state.lock().unwrap().queued = 1420;
        assert_eq!(sink.queued_frames(), 1420);
        assert_eq!(sink.samples_played(), 500);
        assert!(sink.pause());
        assert_eq!(state.lock().unwrap().paused, Some(true));
        sink.resume();
        assert_eq!(state.lock().unwrap().paused, Some(false));
        assert!(sink.clear());
        assert!(state.lock().unwrap().cleared);
        assert_eq!(sink.queued_frames(), 0);
        assert_eq!(sink.samples_played(), 500, "the dropped frames were never heard");
        assert!(sink.try_play(chunk()));
        state.lock().unwrap().queued = 960;
        assert_eq!(sink.samples_played(), 500);
    }

    #[derive(Default)]
    struct QueueState {
        queued: u64,
        paused: Option<bool>,
        cleared: bool,
    }

    /// A stand-in device that reports a queue the test sets, and records a
    /// pause and a clear.
    struct Queueing {
        state: Arc<Mutex<QueueState>>,
    }

    impl OutputDevice for Queueing {
        fn play(&self, samples: &[f32]) -> bool {
            self.state.lock().unwrap().queued += samples.len() as u64;
            true
        }
        fn queued_frames(&self) -> Option<u64> {
            Some(self.state.lock().unwrap().queued)
        }
        fn set_paused(&self, paused: bool) -> bool {
            self.state.lock().unwrap().paused = Some(paused);
            true
        }
        fn clear(&self) -> bool {
            let mut s = self.state.lock().unwrap();
            s.queued = 0;
            s.cleared = true;
            true
        }
    }

    /// An unavailable headless sink explains why and how to enable the synthetic stand-in;
    /// the synthetic sink reports no error.
    #[test]
    fn a_headless_sink_that_opens_nothing_says_why() {
        let sink = AudioSink::open_as(CONFIG, "", MockDevice::Unavailable);
        let why = reason(&sink).expect("an unavailable sink says why");
        assert!(why.contains("not available in a headless run"), "{why}");
        assert!(why.contains("AZ_SYNTHETIC_DEVICES=audio_sink"), "{why}");

        let synthetic = AudioSink::open_as(CONFIG, "", MockDevice::Synthetic);
        assert!(synthetic.is_open());
        assert_eq!(reason(&synthetic), None);
        assert_eq!(reason(&AudioSink::default()), None);
    }
}

#[cfg(test)]
mod audio_device_tests {
    use super::AudioDeviceList;

    #[test]
    fn audio_device_enumerate() {
        let list = AudioDeviceList::of_this_computer();
        let outs: Vec<&str> = list.outputs.as_ref().iter().map(|s| s.as_str()).collect();
        let ins: Vec<&str> = list.inputs.as_ref().iter().map(|s| s.as_str()).collect();
        eprintln!("audio outputs ({}): {:?}", outs.len(), outs);
        eprintln!("audio inputs  ({}): {:?}", ins.len(), ins);
        // Must not panic; on a box with PipeWire/Pulse it lists the sinks/sources.
    }
}
