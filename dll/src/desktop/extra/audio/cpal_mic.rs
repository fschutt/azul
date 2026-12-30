//! Cross-platform microphone capture via `cpal` (CoreAudio on macOS, WASAPI on Windows).
//!
//! Bridges cpal's push callback to the pull API via a shared buffer drained by `mic_read`.
//! Linux uses the `dlopen` ALSA backend instead to avoid build-time linking `libasound`;
//! Android uses AAudio.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::Duration,
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    SampleFormat,
};

use super::as_asked::AsAsked;
use azul_layout::widgets::capture_common::{AudioRead, DeviceClosed};

/// Live capture state behind the seam's `u64` handle. The cpal `Stream` is
/// `!Send`, but the mic worker calls `open`/`read`/`close` all on one thread,
/// so it never crosses a thread boundary.
struct CpalMic {
    _stream: cpal::Stream,
    shared: Arc<Mutex<Vec<f32>>>,
    /// The device said that its stream is over (it was pulled out).
    gone: Arc<AtomicBool>,
    channels: u16,
}

/// At most this many seconds wait for a reader that does not come.
const MOST_SECONDS: usize = 4;

/// Open the input device called `name` (empty, or gone: the default one). The device chooses its own format; what is read is in `rate` and
/// `channels`.
pub fn mic_open(rate: u32, channels: u16, name: &str) -> Result<u64, DeviceClosed> {
    let host = cpal::default_host();
    let chosen = if name.is_empty() {
        None
    } else {
        host.input_devices().ok().and_then(|mut list| list.find(|d| d.name().is_ok_and(|n| n == name)))
    };
    let own = || host.default_input_device();
    super::chosen_or_own("microphone", name, chosen, own, DeviceClosed::NoDevice, |device| open_device(&device, rate, channels.max(1)))
}

/// `device` running, as the handle of [`mic_open`].
fn open_device(device: &cpal::Device, rate: u32, channels: u16) -> Result<u64, DeviceClosed> {
    let refused = |why: String| DeviceClosed::Refused(why);
    let config = device.default_input_config().map_err(|e| refused(e.to_string()))?;
    let fmt = config.sample_format();
    let cfg: cpal::StreamConfig = config.into();
    if channels == 0 || cfg.channels == 0 {
        return Err(refused(String::from("it has no channel")));
    }
    let feed = Feed {
        shape: AsAsked::new(cfg.sample_rate.0, usize::from(cfg.channels), rate, usize::from(channels)),
        most: rate as usize * usize::from(channels) * MOST_SECONDS,
        plain: Vec::new(),
        shared: Arc::default(),
        gone: Arc::default(),
    };
    let (shared, gone) = (feed.shared.clone(), feed.gone.clone());
    let stream = match fmt {
        SampleFormat::F32 => feed.stream(device, &cfg, |v: f32| v),
        SampleFormat::I16 => feed.stream(device, &cfg, |v: i16| f32::from(v) / 32_768.0),
        SampleFormat::I32 => feed.stream(device, &cfg, |v: i32| v as f32 / 2_147_483_648.0),
        SampleFormat::U16 => feed.stream(device, &cfg, |v: u16| (f32::from(v) - 32_768.0) / 32_768.0),
        other => return Err(refused(format!("it gives {other:?} samples"))),
    };
    let stream = stream.map_err(|e| refused(e.to_string()))?;
    stream.play().map_err(|e| refused(e.to_string()))?;
    Ok(Box::into_raw(Box::new(CpalMic { _stream: stream, shared, gone, channels })) as u64)
}

/// The way of the sound from the device's callback to the reader.
struct Feed {
    shape: AsAsked,
    most: usize,
    plain: Vec<f32>,
    shared: Arc<Mutex<Vec<f32>>>,
    gone: Arc<AtomicBool>,
}

impl Feed {
    fn stream<T: cpal::SizedSample>(
        mut self,
        device: &cpal::Device,
        cfg: &cpal::StreamConfig,
        as_f32: impl Fn(T) -> f32 + Send + 'static,
    ) -> Result<cpal::Stream, cpal::BuildStreamError> {
        let gone = self.gone.clone();
        device.build_input_stream(
            cfg,
            move |samples: &[T], _: &cpal::InputCallbackInfo| {
                self.plain.clear();
                self.plain.extend(samples.iter().map(|v| as_f32(*v)));
                let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
                if shared.len() < self.most {
                    self.shape.push(&self.plain, &mut shared);
                }
            },
            move |e| {
                crate::plog_warn!("[audio] the microphone's stream ended: {e}");
                gone.store(true, Ordering::SeqCst);
            },
            None,
        )
    }
}

/// Drain captured interleaved-f32 samples into `out`, waiting up to a second for the first.
pub fn mic_read(handle: u64, out: &mut Vec<f32>) -> AudioRead {
    let mic = match unsafe { (handle as *const CpalMic).as_ref() } {
        Some(m) => m,
        None => return AudioRead::Gone,
    };
    for _ in 0..120 {
        {
            let mut shared = mic.shared.lock().unwrap_or_else(PoisonError::into_inner);
            if !shared.is_empty() {
                out.clear();
                out.append(&mut shared);
                return AudioRead::Frames((out.len() / usize::from(mic.channels)) as u32);
            }
        }
        if mic.gone.load(Ordering::SeqCst) {
            return AudioRead::Gone;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    AudioRead::NothingYet
}

/// Stop + free the stream (drops the boxed `CpalMic`).
pub fn mic_close(handle: u64) {
    if handle != 0 {
        unsafe {
            drop(Box::from_raw(handle as *mut CpalMic));
        }
    }
}
