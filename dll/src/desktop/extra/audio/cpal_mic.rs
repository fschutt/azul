//! Cross-platform microphone capture via `cpal` (CoreAudio on macOS, WASAPI on Windows).
//!
//! Bridges cpal's push callback to the pull API via a shared buffer drained by `mic_read`.
//! Linux uses the `dlopen` ALSA backend instead to avoid build-time linking `libasound`;
//! Android uses AAudio.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    SampleFormat,
};

/// Live capture state behind the seam's `u64` handle. The cpal `Stream` is
/// `!Send`, but the mic worker calls `open`/`read`/`close` all on one thread,
/// so it never crosses a thread boundary.
struct CpalMic {
    _stream: cpal::Stream,
    shared: Arc<Mutex<Vec<f32>>>,
    channels: u16,
}

fn err_cb(e: cpal::StreamError) {
    // Log stream errors (e.g., mid-capture device unplug) instead of dropping them silently.
    crate::plog_warn!(
        "[audio] cpal input stream error: {} — capture may have stopped",
        e
    );
}

/// Open the input device called `name` (empty, or gone: the default one; cpal uses its default config, `rate`/`channels`
/// are advisory). Returns a boxed handle, or `0` on failure (test-tone fallback).
pub fn mic_open(_rate: u32, _channels: u16, name: &str) -> u64 {
    let host = cpal::default_host();
    let chosen = if name.is_empty() {
        None
    } else {
        host.input_devices().ok().and_then(|mut list| list.find(|d| d.name().is_ok_and(|n| n == name)))
    };
    let own = || host.default_input_device();
    super::chosen_or_own("microphone", name, chosen, own, String::from("no microphone"), open_device).unwrap_or_else(|why| {
        crate::plog_warn!("[audio] no microphone opens: {why}");
        0
    })
}

/// `device` running, as the handle of [`mic_open`].
fn open_device(device: cpal::Device) -> Result<u64, String> {
    let config = device.default_input_config().map_err(|e| e.to_string())?;
    let channels = config.channels();
    let fmt = config.sample_format();
    let cfg: cpal::StreamConfig = config.into();
    let shared = Arc::new(Mutex::new(Vec::<f32>::new()));
    let s = shared.clone();
    let stream = match fmt {
        SampleFormat::F32 => device.build_input_stream(
            &cfg,
            move |d: &[f32], _: &cpal::InputCallbackInfo| {
                if let Ok(mut b) = s.lock() {
                    b.extend_from_slice(d);
                }
            },
            err_cb,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            &cfg,
            move |d: &[i16], _: &cpal::InputCallbackInfo| {
                if let Ok(mut b) = s.lock() {
                    b.extend(d.iter().map(|&x| x as f32 / 32768.0));
                }
            },
            err_cb,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            &cfg,
            move |d: &[u16], _: &cpal::InputCallbackInfo| {
                if let Ok(mut b) = s.lock() {
                    b.extend(d.iter().map(|&x| (x as f32 - 32768.0) / 32768.0));
                }
            },
            err_cb,
            None,
        ),
        other => return Err(format!("it gives {other:?} samples")),
    };
    let stream = stream.map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Box::into_raw(Box::new(CpalMic {
        _stream: stream,
        shared,
        channels,
    })) as u64)
}

/// Drain captured interleaved-f32 samples into `out`. Returns the frame count
/// (samples / channels), or `0` if none captured yet (the worker retries).
pub fn mic_read(handle: u64, out: &mut Vec<f32>) -> u32 {
    let mic = match unsafe { (handle as *const CpalMic).as_ref() } {
        Some(m) => m,
        None => return 0,
    };
    for _ in 0..120 {
        if let Ok(mut b) = mic.shared.lock() {
            if !b.is_empty() {
                out.clear();
                out.append(&mut b);
                return (out.len() / mic.channels.max(1) as usize) as u32;
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    0
}

/// Stop + free the stream (drops the boxed `CpalMic`).
pub fn mic_close(handle: u64) {
    if handle != 0 {
        unsafe {
            drop(Box::from_raw(handle as *mut CpalMic));
        }
    }
}
