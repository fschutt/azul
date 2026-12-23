//! Minimal ALSA PCM playback and capture backend (Linux), loaded via `libloading`.
//!
//! `libasound.so.2` is resolved lazily via `dlopen` so cross-compilation requires no
//! link-time dependency and systems without ALSA degrade gracefully. Only opaque-handle
//! PCM functions needed by `AudioSink` and `AlsaCapture` are bound.

use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::OnceLock;

// ALSA enum constants (stable ABI).
const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_STREAM_CAPTURE: c_int = 1;
const SND_PCM_FORMAT_FLOAT_LE: c_int = 14;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;

struct AlsaFns {
    open: unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int,
    set_params:
        unsafe extern "C" fn(*mut c_void, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
    writei: unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> c_long,
    readi: unsafe extern "C" fn(*mut c_void, *mut c_void, c_ulong) -> c_long,
    recover: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
    drain: unsafe extern "C" fn(*mut c_void) -> c_int,
    close: unsafe extern "C" fn(*mut c_void) -> c_int,
    /// The player's seam (`OutputDevice::queued_frames` / `set_paused` /
    /// `clear`); optional, so a libasound without one still plays.
    delay: Option<unsafe extern "C" fn(*mut c_void, *mut c_long) -> c_int>,
    pause: Option<unsafe extern "C" fn(*mut c_void, c_int) -> c_int>,
    drop_queue: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    prepare: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    /// What opens a device by name (`open_named`); without them every stream is on the `default` device.
    named: Option<NamedFns>,
}

/// A configuration made in memory and a device opened from it.
#[derive(Clone, Copy)]
struct NamedFns {
    config_top: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
    config_load: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    config_delete: unsafe extern "C" fn(*mut c_void) -> c_int,
    input_buffer_open: unsafe extern "C" fn(*mut *mut c_void, *const c_char, isize) -> c_int,
    input_close: unsafe extern "C" fn(*mut c_void) -> c_int,
    open_lconf: unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int, *mut c_void) -> c_int,
}

impl NamedFns {
    unsafe fn load(lib: &libloading::Library) -> Option<Self> {
        unsafe {
            Some(NamedFns {
                config_top: *lib.get(b"snd_config_top\0").ok()?,
                config_load: *lib.get(b"snd_config_load\0").ok()?,
                config_delete: *lib.get(b"snd_config_delete\0").ok()?,
                input_buffer_open: *lib.get(b"snd_input_buffer_open\0").ok()?,
                input_close: *lib.get(b"snd_input_close\0").ok()?,
                open_lconf: *lib.get(b"snd_pcm_open_lconf\0").ok()?,
            })
        }
    }
}

static ALSA: OnceLock<Option<(libloading::Library, AlsaFns)>> = OnceLock::new();

fn alsa() -> Option<&'static AlsaFns> {
    ALSA.get_or_init(|| unsafe {
        let lib = crate::desktop::open_first_lib(&["libasound.so.2", "libasound.so"])?;
        let fns = AlsaFns {
            open: *lib.get(b"snd_pcm_open\0").ok()?,
            set_params: *lib.get(b"snd_pcm_set_params\0").ok()?,
            writei: *lib.get(b"snd_pcm_writei\0").ok()?,
            readi: *lib.get(b"snd_pcm_readi\0").ok()?,
            recover: *lib.get(b"snd_pcm_recover\0").ok()?,
            drain: *lib.get(b"snd_pcm_drain\0").ok()?,
            close: *lib.get(b"snd_pcm_close\0").ok()?,
            delay: lib.get(b"snd_pcm_delay\0").ok().map(|s| *s),
            pause: lib.get(b"snd_pcm_pause\0").ok().map(|s| *s),
            drop_queue: lib.get(b"snd_pcm_drop\0").ok().map(|s| *s),
            prepare: lib.get(b"snd_pcm_prepare\0").ok().map(|s| *s),
            named: NamedFns::load(&lib),
        };
        Some((lib, fns))
    })
    .as_ref()
    .map(|(_, f)| f)
}

/// An open ALSA PCM playback stream (`*mut c_void` = `snd_pcm_t*`).
pub struct AlsaPcm {
    pcm: *mut c_void,
    channels: u32,
}

// The handle is used single-threaded from the AudioSink, but lives in a Boxed
// inner that the FFI handle may move between threads; the pointer is opaque.
unsafe impl Send for AlsaPcm {}
unsafe impl Sync for AlsaPcm {}

/// The configurations that reach the device `name` of the sound server: `AudioDeviceList` has the server's names, and ALSA gets there
/// through the plugin of PulseAudio or of PipeWire, whichever is installed. `None` for a name that is no plain word of a configuration.
fn named_configs(name: &str) -> Option<[String; 2]> {
    if name.is_empty() || name.len() > 512 || name.chars().any(|c| c.is_control() || matches!(c, '"' | '\\')) {
        return None;
    }
    Some([
        format!("pcm.azul {{ type pulse device \"{name}\" }}\n"),
        format!("pcm.azul {{ type pipewire playback_node \"{name}\" capture_node \"{name}\" }}\n"),
    ])
}

/// Opens the device `name` of the sound server; `None` where no plugin is installed or the device is gone.
fn open_named(f: &AlsaFns, name: &str, stream: c_int) -> Option<*mut c_void> {
    let named = f.named?;
    for text in named_configs(name)? {
        // SAFETY: the calls of `snd_pcm_open_lconf` with a configuration of our own; the text outlives the input, and what was made is freed.
        unsafe {
            let mut config: *mut c_void = core::ptr::null_mut();
            if (named.config_top)(&mut config) < 0 || config.is_null() {
                return None;
            }
            let mut input: *mut c_void = core::ptr::null_mut();
            let read = (named.input_buffer_open)(&mut input, text.as_ptr().cast(), text.len() as isize) >= 0 && !input.is_null();
            let loaded = read && (named.config_load)(config, input) >= 0;
            if read {
                (named.input_close)(input);
            }
            let mut pcm: *mut c_void = core::ptr::null_mut();
            let opened = loaded && (named.open_lconf)(&mut pcm, b"azul\0".as_ptr().cast(), stream, 0, config) >= 0 && !pcm.is_null();
            (named.config_delete)(config);
            if opened {
                return Some(pcm);
            }
        }
    }
    None
}

/// Open the ALSA PCM device `name` (empty, or gone: `default`) in `stream` direction for `rate` Hz x `channels`
/// (interleaved `f32`), returning a descriptive error if ALSA or the format is unavailable.
fn open_pcm(rate: u32, channels: u32, stream: c_int, name: &str) -> Result<*mut c_void, String> {
    let what = if stream == SND_PCM_STREAM_PLAYBACK {
        "output"
    } else {
        "input"
    };
    if channels == 0 || rate == 0 {
        return Err(format!(
            "{} Hz x {} channels is not a format an audio {} device can open",
            rate, channels, what
        ));
    }
    let f = alsa().ok_or_else(|| {
        String::from("ALSA (libasound.so.2) is not installed, so there is no audio device")
    })?;
    // FLOAT_LE interleaved, allow resample, ~100 ms latency.
    let shape = |pcm: *mut c_void| unsafe {
        // SAFETY: `pcm` was opened just now and is closed below when this fails.
        (f.set_params)(pcm, SND_PCM_FORMAT_FLOAT_LE, SND_PCM_ACCESS_RW_INTERLEAVED, channels, rate, 1, 100_000)
    };
    if let Some(pcm) = (!name.is_empty()).then(|| open_named(f, name, stream)).flatten() {
        // PulseAudio's plugin opens any name and says only here that there is no such device.
        if shape(pcm) >= 0 {
            return Ok(pcm);
        }
        unsafe {
            (f.close)(pcm);
        }
    }
    if !name.is_empty() {
        super::say_gone(if stream == SND_PCM_STREAM_PLAYBACK { "speaker" } else { "microphone" }, name);
    }
    unsafe {
        let mut pcm: *mut c_void = core::ptr::null_mut();
        let rc = (f.open)(&mut pcm, b"default\0".as_ptr() as *const c_char, stream, 0);
        if rc < 0 || pcm.is_null() {
            return Err(format!(
                "no ALSA audio {} device (snd_pcm_open(\"default\") failed, rc={})",
                what, rc
            ));
        }
        let rc = shape(pcm);
        if rc < 0 {
            (f.close)(pcm);
            return Err(format!(
                "the ALSA audio {} device refused {} Hz x {} f32 (snd_pcm_set_params rc={})",
                what, rate, channels, rc
            ));
        }
        Ok(pcm)
    }
}

impl AlsaPcm {
    /// Open the playback device `name` (empty: the default one) for `rate` Hz x `channels`,
    /// interleaved f32, or a readable reason why not (see `open_pcm`).
    pub fn open(rate: u32, channels: u32, name: &str) -> Result<AlsaPcm, String> {
        open_pcm(rate, channels, SND_PCM_STREAM_PLAYBACK, name).map(|pcm| AlsaPcm { pcm, channels })
    }
}

impl super::OutputDevice for AlsaPcm {
    /// Write interleaved `f32` `samples` (blocking), recovering once from an underrun.
    /// Returns `true` if any frames were accepted; short writes are valid for realtime audio.
    fn play(&self, samples: &[f32]) -> bool {
        let f = match alsa() {
            Some(f) => f,
            None => return false,
        };
        let frames = (samples.len() / self.channels as usize) as c_ulong;
        if frames == 0 || self.pcm.is_null() {
            return false;
        }
        unsafe {
            let mut n = (f.writei)(self.pcm, samples.as_ptr() as *const c_void, frames);
            if n < 0 {
                // -EPIPE (underrun) / -ESTRPIPE (suspend): recover + retry once.
                (f.recover)(self.pcm, n as c_int, 1);
                n = (f.writei)(self.pcm, samples.as_ptr() as *const c_void, frames);
            }
            n > 0
        }
    }

    /// `snd_pcm_delay`: the frames written and not yet out of the speaker.
    fn queued_frames(&self) -> Option<u64> {
        let delay = alsa()?.delay?;
        if self.pcm.is_null() {
            return None;
        }
        let mut frames: c_long = 0;
        let rc = unsafe { delay(self.pcm, &mut frames) };
        (rc == 0).then(|| u64::try_from(frames.max(0)).unwrap_or(0))
    }

    /// `snd_pcm_pause` - only where the device supports it (dmix and the
    /// PulseAudio / PipeWire plugins do); false otherwise.
    fn set_paused(&self, paused: bool) -> bool {
        let Some(pause) = alsa().and_then(|f| f.pause) else {
            return false;
        };
        !self.pcm.is_null() && unsafe { pause(self.pcm, c_int::from(paused)) } == 0
    }

    /// `snd_pcm_drop` drops what is queued, `snd_pcm_prepare` makes the PCM
    /// take writes again.
    fn clear(&self) -> bool {
        let Some((drop_queue, prepare)) = alsa().and_then(|f| f.drop_queue.zip(f.prepare)) else {
            return false;
        };
        !self.pcm.is_null()
            && unsafe { drop_queue(self.pcm) } == 0
            && unsafe { prepare(self.pcm) } == 0
    }
}

impl Drop for AlsaPcm {
    fn drop(&mut self) {
        if let Some(f) = alsa() {
            if !self.pcm.is_null() {
                unsafe {
                    (f.drain)(self.pcm);
                    (f.close)(self.pcm);
                }
            }
        }
    }
}

/// An open ALSA PCM **capture** stream (microphone), `*mut c_void` = `snd_pcm_t*`.
pub struct AlsaCapture {
    pcm: *mut c_void,
    channels: u32,
}

unsafe impl Send for AlsaCapture {}
unsafe impl Sync for AlsaCapture {}

impl AlsaCapture {
    /// Open the capture device `name` (empty: the default one) for `rate` Hz x `channels` (interleaved `f32`),
    /// logging a warning and returning `None` if unavailable (see `open_pcm`).
    fn open(rate: u32, channels: u32, name: &str) -> Option<AlsaCapture> {
        match open_pcm(rate, channels, SND_PCM_STREAM_CAPTURE, name) {
            Ok(pcm) => Some(AlsaCapture { pcm, channels }),
            Err(why) => {
                crate::plog_warn!("[audio] microphone capture unavailable: {}", why);
                None
            }
        }
    }

    /// Read one ~1024-frame chunk into `out` (interleaved f32). Returns the
    /// frame count, recovering once from an overrun; `0` on fatal error.
    fn read(&self, out: &mut Vec<f32>) -> u32 {
        const CHUNK_FRAMES: usize = 1024;
        let f = match alsa() {
            Some(f) => f,
            None => return 0,
        };
        if self.pcm.is_null() || self.channels == 0 {
            return 0;
        }
        out.clear();
        out.resize(CHUNK_FRAMES * self.channels as usize, 0.0);
        unsafe {
            let mut n = (f.readi)(
                self.pcm,
                out.as_mut_ptr() as *mut c_void,
                CHUNK_FRAMES as c_ulong,
            );
            if n < 0 {
                // -EPIPE (overrun) / -ESTRPIPE (suspend): recover + retry once.
                (f.recover)(self.pcm, n as c_int, 1);
                n = (f.readi)(
                    self.pcm,
                    out.as_mut_ptr() as *mut c_void,
                    CHUNK_FRAMES as c_ulong,
                );
            }
            if n <= 0 {
                out.clear();
                return 0;
            }
            out.truncate(n as usize * self.channels as usize);
            n as u32
        }
    }
}

impl Drop for AlsaCapture {
    fn drop(&mut self) {
        if let Some(f) = alsa() {
            if !self.pcm.is_null() {
                unsafe {
                    (f.close)(self.pcm);
                }
            }
        }
    }
}

// Plain-fn vtable for the MicrophoneWidget capture seam (handle = boxed
// `AlsaCapture`). Registered with `capture_common::register_mic_backend`.
pub fn mic_open(sample_rate: u32, channels: u16, device: &str) -> u64 {
    match AlsaCapture::open(sample_rate, channels as u32, device) {
        Some(c) => Box::into_raw(Box::new(c)) as u64,
        None => 0,
    }
}

pub fn mic_read(handle: u64, out: &mut Vec<f32>) -> u32 {
    match unsafe { (handle as *const AlsaCapture).as_ref() } {
        Some(c) => c.read(out),
        None => 0,
    }
}

pub fn mic_close(handle: u64) {
    if handle != 0 {
        unsafe {
            drop(Box::from_raw(handle as *mut AlsaCapture));
        }
    }
}

#[cfg(test)]
#[path = "alsa_test.rs"]
mod alsa_test;
