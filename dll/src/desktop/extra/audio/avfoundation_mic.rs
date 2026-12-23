//! Apple (iOS + macOS) microphone capture via objc2 / AVFoundation.
//!
//! Uses `AVCaptureSession` with a sample-buffer delegate pushing PCM frames into a shared slot
//! drained by `mic_read` (because `cpal`'s `coreaudio-sys` bindgen does not cross-compile to iOS).
//! Reads the buffer's `AudioStreamBasicDescription` to convert `Float32`/`SInt16`/`SInt32` to `f32`
//! (taking channel 0 for non-interleaved buffers), then to the rate and channels asked for (`as_asked.rs`);
//! resolved via `libloading` on macOS and linked CoreMedia on iOS.

use std::{
    os::raw::c_char,
    ptr,
    sync::{Arc, Mutex, Once, PoisonError},
    time::Duration,
};

use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, AllocAnyThread, DefinedClass,
};
use objc2_av_foundation::{
    AVCaptureAudioDataOutput, AVCaptureAudioDataOutputSampleBufferDelegate, AVCaptureConnection,
    AVCaptureDevice, AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession, AVMediaTypeAudio,
};
use objc2_core_media::{CMBlockBufferGetDataPointer, CMSampleBuffer};
use objc2_foundation::{NSObject, NSObjectProtocol};

use super::as_asked::AsAsked;
use azul_layout::widgets::capture_common::{AudioRead, DeviceClosed};

/// Cap the backlog at ~4 s of 48 kHz mono so a slow reader can't grow it forever.
const MAX_SAMPLES: usize = 48_000 * 4;

// `AudioStreamBasicDescription.mFormatFlags` bits (CoreAudioTypes.h).
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 0x1;
const K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER: u32 = 0x4;
const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 0x20;

/// `AudioStreamBasicDescription` (CoreAudioTypes.h), hand-transcribed because
/// objc2-core-media's binding is behind its `objc2-core-audio-types` feature
/// (not enabled for this crate).
#[repr(C)]
#[derive(Clone, Copy)]
struct Asbd {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

/// Runtime-resolved `CMAudioFormatDescriptionGetStreamBasicDescription`
/// (macOS only -- dlsym from CoreMedia.framework, no link-time dep).
#[cfg(target_os = "macos")]
fn cm_get_asbd() -> Option<unsafe extern "C" fn(*const core::ffi::c_void) -> *const Asbd> {
    use std::sync::OnceLock;
    type GetAsbd = unsafe extern "C" fn(*const core::ffi::c_void) -> *const Asbd;
    static CM: OnceLock<Option<(libloading::Library, GetAsbd)>> = OnceLock::new();
    CM.get_or_init(|| unsafe {
        let lib = crate::desktop::open_first_lib(&[
            "/System/Library/Frameworks/CoreMedia.framework/CoreMedia"
        ])?;
        let f: GetAsbd = *lib
            .get(b"CMAudioFormatDescriptionGetStreamBasicDescription\0")
            .ok()?;
        Some((lib, f))
    })
    .as_ref()
    .map(|(_, f)| *f)
}

/// Read the actual PCM format of `sample_buffer` (macOS). `None` if CoreMedia
/// couldn't be resolved / the buffer has no audio format description.
#[cfg(target_os = "macos")]
unsafe fn read_asbd(sample_buffer: &CMSampleBuffer) -> Option<Asbd> {
    let getter = cm_get_asbd()?;
    let fd = unsafe { sample_buffer.format_description() }?;
    let fd_ptr: *const objc2_core_media::CMFormatDescription = &*fd;
    let p = unsafe { getter(fd_ptr.cast()) };
    if p.is_null() {
        None
    } else {
        Some(unsafe { *p })
    }
}

/// Reads the PCM format via linked CoreMedia on iOS (required because iOS
/// `AVCaptureAudioDataOutput` defaults to 16-bit signed integer PCM rather than `Float32`).
#[cfg(not(target_os = "macos"))]
unsafe fn read_asbd(sample_buffer: &CMSampleBuffer) -> Option<Asbd> {
    #[link(name = "CoreMedia", kind = "framework")]
    extern "C" {
        fn CMAudioFormatDescriptionGetStreamBasicDescription(
            description: *const core::ffi::c_void,
        ) -> *const Asbd;
    }
    let fd = unsafe { sample_buffer.format_description() }?;
    let fd_ptr: *const objc2_core_media::CMFormatDescription = &*fd;
    // SAFETY: the description is alive (`fd` holds it) for the call; the answer points into it and is copied out.
    let p = unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(fd_ptr.cast()) };
    if p.is_null() {
        None
    } else {
        Some(unsafe { *p })
    }
}

/// Converts block-buffer `bytes` (`asbd`, defaulting to interleaved `Float32`) to interleaved `f32` samples and their channels; channel 0
/// alone of a non-interleaved buffer. `None`: a format this cannot read.
fn convert_samples(bytes: &[u8], asbd: Option<&Asbd>) -> Option<(Vec<f32>, usize)> {
    let (is_float, is_int, bits, channels, non_interleaved) = match asbd {
        Some(a) => (
            a.format_flags & K_AUDIO_FORMAT_FLAG_IS_FLOAT != 0,
            a.format_flags & K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER != 0,
            a.bits_per_channel,
            a.channels_per_frame.max(1) as usize,
            a.format_flags & K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED != 0,
        ),
        // No format info: historical Float32-interleaved assumption.
        None => (true, false, 32, 1, false),
    };

    // Non-interleaved: the CMBlockBuffer concatenates the channel planes, so
    // plane 0 (= mono view of channel 0) is the first total/channels bytes.
    let (usable, channels) = if non_interleaved { (&bytes[..bytes.len() / channels], 1) } else { (bytes, channels) };

    let samples = match (is_float, is_int, bits) {
        (true, _, 32) => usable
            .chunks_exact(4)
            .map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        (false, true, 16) => usable
            .chunks_exact(2)
            .map(|c| i16::from_ne_bytes([c[0], c[1]]) as f32 / 32_768.0)
            .collect(),
        (false, true, 32) => usable
            .chunks_exact(4)
            .map(|c| i32::from_ne_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0)
            .collect(),
        // unsigned, 24-bit packed, float64: not produced by the HAL in practice
        _ => return None,
    };
    Some((samples, channels))
}

struct DelegateIvars {
    slot: Arc<Mutex<Vec<f32>>>,
    /// The rate and the channels from `mic_open`; the HAL picks the real format.
    want_rate: u32,
    want_channels: u16,
    /// Makes the one of the other; another one when the device changes its format.
    shape: Mutex<Option<AsAsked>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "AzulMicDelegate"]
    #[ivars = DelegateIvars]
    struct AudioDelegate;

    unsafe impl NSObjectProtocol for AudioDelegate {}

    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for AudioDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        unsafe fn capture_output(
            &self,
            _output: &AVCaptureOutput,
            sample_buffer: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            let block = match unsafe { sample_buffer.data_buffer() } {
                Some(b) => b,
                None => return,
            };
            let mut total_len: usize = 0;
            let mut data_ptr: *mut c_char = ptr::null_mut();
            let status = unsafe {
                CMBlockBufferGetDataPointer(
                    &block,
                    0,
                    ptr::null_mut(),
                    &mut total_len,
                    &mut data_ptr,
                )
            };
            if status != 0 || data_ptr.is_null() || total_len < 2 {
                return;
            }
            let asbd = unsafe { read_asbd(sample_buffer) };

            // Log the format the HAL actually delivers, once.
            static FMT_LOGGED: Once = Once::new();
            FMT_LOGGED.call_once(|| match &asbd {
                Some(a) => crate::plog_info!(
                    "[audio] mic format: {}Hz x{}ch {}bit float={} interleaved={} (asked for: \
                     {}Hz x{}ch)",
                    a.sample_rate,
                    a.channels_per_frame,
                    a.bits_per_channel,
                    a.format_flags & K_AUDIO_FORMAT_FLAG_IS_FLOAT != 0,
                    a.format_flags & K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED == 0,
                    self.ivars().want_rate,
                    self.ivars().want_channels,
                ),
                None => crate::plog_info!(
                    "[audio] mic format: unknown (no ASBD) - assuming Float32 interleaved"
                ),
            });

            let bytes = unsafe { std::slice::from_raw_parts(data_ptr as *const u8, total_len) };
            let Some((samples, channels)) = convert_samples(bytes, asbd.as_ref()) else {
                return;
            };
            let (want_rate, want_channels) = (self.ivars().want_rate, usize::from(self.ivars().want_channels));
            let rate = asbd.as_ref().map_or(want_rate, |a| a.sample_rate as u32);
            let mut shape = self.ivars().shape.lock().unwrap_or_else(PoisonError::into_inner);
            let shape = match shape.take().filter(|shape| shape.is_from(rate, channels)) {
                Some(known) => shape.insert(known),
                None => shape.insert(AsAsked::new(rate, channels, want_rate, want_channels)),
            };
            let mut slot = self.ivars().slot.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.len() < MAX_SAMPLES {
                shape.push(&samples, &mut slot);
            }
        }
    }
);

impl AudioDelegate {
    fn new(slot: Arc<Mutex<Vec<f32>>>, want_rate: u32, want_channels: u16) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars {
            slot,
            want_rate,
            want_channels,
            shape: Mutex::new(None),
        });
        unsafe { msg_send![super(this), init] }
    }
}

/// Live capture state behind the seam's `u64` handle (mic-worker-thread-local).
struct AvfMic {
    session: Retained<AVCaptureSession>,
    device: Retained<AVCaptureDevice>,
    _delegate: Retained<AudioDelegate>,
    slot: Arc<Mutex<Vec<f32>>>,
    channels: u16,
}

/// Opens the audio input called `name` (empty, or gone: the default one) and starts an `AVCaptureSession` feeding the sample delegate. The
/// device chooses its own format; what is read is in `rate` and `channels`.
pub(super) fn mic_open(rate: u32, channels: u16, name: &str) -> Result<u64, DeviceClosed> {
    let channels = channels.max(1);
    // TCC gate first: without authorization the session runs but vends only
    // silence. Blocking (≤60 s prompt wait) is fine on this worker thread.
    // The helper lives with the camera backend (same AVCaptureDevice API).
    #[cfg(feature = "objc2-av-foundation")]
    if !crate::desktop::extra::camera::avf_auth::ensure_mic_access() {
        return Err(DeviceClosed::NotAllowed);
    }
    unsafe {
        let media = match AVMediaTypeAudio {
            Some(m) => m,
            None => return Err(DeviceClosed::NoDevice),
        };
        // The names of the list are the HAL's, and AVFoundation gives the same device the same name. A phone has its system's choice.
        #[cfg(target_os = "macos")]
        let chosen = if name.is_empty() {
            None
        } else {
            #[allow(deprecated)] // the discovery session that replaces it wants device types that older systems do not know
            let list = AVCaptureDevice::devicesWithMediaType(media);
            list.iter().find(|d| d.localizedName().to_string() == name)
        };
        let own = || AVCaptureDevice::defaultDeviceWithMediaType(media);
        #[cfg(target_os = "macos")]
        let opened = super::chosen_or_own("microphone", name, chosen, own, DeviceClosed::NoDevice, |device| open_device(device, rate, channels));
        #[cfg(not(target_os = "macos"))]
        let opened = {
            let _ = name;
            own().ok_or(DeviceClosed::NoDevice).and_then(|device| open_device(device, rate, channels))
        };
        opened
    }
}

/// `device` running, as the handle of [`mic_open`].
///
/// # Safety
/// The capture classes of AVFoundation are there, and the person allowed the microphone.
unsafe fn open_device(device: Retained<AVCaptureDevice>, rate: u32, channels: u16) -> Result<u64, DeviceClosed> {
    let refused = |why: String| DeviceClosed::Refused(why);
    unsafe {
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device).map_err(|e| refused(e.localizedDescription().to_string()))?;
        let session = AVCaptureSession::new();
        if !session.canAddInput(&input) {
            return Err(refused(String::from("the session does not take it")));
        }
        session.addInput(&input);

        let output = AVCaptureAudioDataOutput::new();
        let slot = Arc::new(Mutex::new(Vec::<f32>::new()));
        let delegate = AudioDelegate::new(slot.clone(), rate, channels);
        let queue = dispatch2::DispatchQueue::new("azul.mic", None);
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
        if !session.canAddOutput(&output) {
            return Err(refused(String::from("the session gives no sound out")));
        }
        session.addOutput(&output);
        session.startRunning();

        Ok(Box::into_raw(Box::new(AvfMic {
            session,
            device,
            _delegate: delegate,
            slot,
            channels,
        })) as u64)
    }
}

/// Drain captured f32 samples into `out`, waiting up to a second for the first buffer.
pub(super) fn mic_read(handle: u64, out: &mut Vec<f32>) -> AudioRead {
    let mic = match unsafe { (handle as *const AvfMic).as_ref() } {
        Some(m) => m,
        None => return AudioRead::Gone,
    };
    for _ in 0..120 {
        {
            let mut slot = mic.slot.lock().unwrap_or_else(PoisonError::into_inner);
            if !slot.is_empty() {
                out.clear();
                out.append(&mut slot);
                return AudioRead::Frames((out.len() / usize::from(mic.channels)) as u32);
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    // SAFETY: both objects are the ones `open_device` made, alive until `mic_close`.
    if unsafe { mic.device.isConnected() && mic.session.isRunning() } {
        AudioRead::NothingYet
    } else {
        AudioRead::Gone
    }
}

/// Stop the session + free the capture (drops the boxed `AvfMic`).
pub(super) fn mic_close(handle: u64) {
    if handle != 0 {
        unsafe {
            let mic = Box::from_raw(handle as *mut AvfMic);
            mic.session.stopRunning();
            drop(mic);
        }
    }
}
