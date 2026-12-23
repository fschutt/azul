//! cpal audio playback (CoreAudio on macOS, WASAPI on Windows) for `AudioSink`.
//!
//! Pushes interleaved `f32` frames via `play` while cpal's output callback pulls from a shared
//! queue. macOS/Windows only; Linux uses the dlopen ALSA backend to avoid linking `libasound`.

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// An open cpal output stream + the queue the app feeds via `play`.
pub struct CpalSink {
    _stream: cpal::Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    /// When paused via `OutputDevice::set_paused`, the callback outputs silence without draining the queue.
    paused: Arc<AtomicBool>,
    channels: usize,
}

// `cpal::Stream` is `!Send`, while `AudioSink` may live in app state.
// `play` accesses only the `Send + Sync` queue and the stream is kept alive until drop;
// single-threaded stream ownership is assumed (matching the ALSA backend).
unsafe impl Send for CpalSink {}
unsafe impl Sync for CpalSink {}

impl CpalSink {
    /// Open the output device called `name` (empty, or gone: the default one) for `rate` x `channels` (f32 interleaved),
    /// or a readable reason why not: no output device, or the device refused
    /// the format.
    pub fn open(rate: u32, channels: u16, name: &str) -> Result<CpalSink, String> {
        let host = cpal::default_host();
        let chosen = if name.is_empty() {
            None
        } else {
            host.output_devices().ok().and_then(|mut list| list.find(|d| d.name().is_ok_and(|n| n == name)))
        };
        let none = String::from("no audio output device (WASAPI has no default output)");
        let own = || host.default_output_device();
        super::chosen_or_own("speaker", name, chosen, own, none, |device| Self::open_device(&device, rate, channels))
    }

    /// `device` playing `rate` x `channels`.
    fn open_device(device: &cpal::Device, rate: u32, channels: u16) -> Result<CpalSink, String> {
        let config = cpal::StreamConfig {
            channels: channels.max(1),
            sample_rate: cpal::SampleRate(if rate == 0 { 48_000 } else { rate }),
            buffer_size: cpal::BufferSize::Default,
        };
        let queue = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let q = queue.clone();
        let paused = Arc::new(AtomicBool::new(false));
        let held = paused.clone();
        let stream = device
            .build_output_stream(
                &config,
                move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    if held.load(Ordering::Acquire) {
                        out.iter_mut().for_each(|s| *s = 0.0);
                        return;
                    }
                    match q.lock() {
                        Ok(mut qq) => {
                            for s in out.iter_mut() {
                                *s = qq.pop_front().unwrap_or(0.0);
                            }
                        }
                        Err(_) => out.iter_mut().for_each(|s| *s = 0.0),
                    }
                },
                |e: cpal::StreamError| {
                    // Was a no-op: a device unplug mid-playback silently
                    // stopped audio with no line anywhere.
                    crate::plog_warn!(
                        "[audio] cpal output stream error: {} — playback may have stopped",
                        e
                    );
                },
                None,
            )
            .map_err(|e| {
                format!(
                    "the audio output device refused {} Hz x {} f32: {}",
                    config.sample_rate.0, config.channels, e
                )
            })?;
        stream
            .play()
            .map_err(|e| format!("the audio output stream did not start: {}", e))?;
        Ok(CpalSink {
            _stream: stream,
            queue,
            paused,
            channels: usize::from(config.channels.max(1)),
        })
    }
}

impl super::OutputDevice for CpalSink {
    /// Queue interleaved-f32 `samples` for the output callback. Bounded (~4 s
    /// at 48 kHz) so a stalled stream can't grow the queue without limit: a
    /// frame that does not fit is not taken.
    fn play(&self, samples: &[f32]) -> bool {
        if let Ok(mut q) = self.queue.lock() {
            if q.len() < 48_000 * 4 {
                q.extend(samples.iter().copied());
                return true;
            }
        }
        false
    }

    fn queued_frames(&self) -> Option<u64> {
        self.queue
            .lock()
            .ok()
            .map(|q| (q.len() / self.channels) as u64)
    }

    fn set_paused(&self, paused: bool) -> bool {
        self.paused.store(paused, Ordering::Release);
        true
    }

    fn clear(&self) -> bool {
        match self.queue.lock() {
            Ok(mut q) => {
                q.clear();
                true
            }
            Err(_) => false,
        }
    }
}
