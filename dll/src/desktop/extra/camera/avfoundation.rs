//! macOS and iOS camera capture backend via objc2 / AVFoundation.
//!
//! On an iPhone it opens the camera of the side that was asked for, and AVFoundation turns the pictures upright for the way
//! the screen stands ([`Upright`]).
//!
//! Runs an `AVCaptureSession` sample-buffer delegate that pushes frames into a shared
//! [`CaptureSlot`] drained by `read`, plugging into `capture_common::register_camera_backend`.
//! Requests native NV12 (`420v`/`420f`) or 32-BGRA frames and copies planes without CPU
//! conversion unless the caller requests `RGBA8`.

use std::{ffi::c_void, sync::Arc};

use azul_layout::widgets::capture_common::{CaptureRead, CaptureRequest, DeviceClosed};
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject},
    AllocAnyThread, DefinedClass,
};
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDeviceInput,
    AVCaptureDevicePosition, AVCaptureDeviceType, AVCaptureOutput, AVCaptureSession,
    AVCaptureSessionPreset1280x720, AVCaptureSessionPreset640x480, AVCaptureSessionPresetHigh,
    AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate, AVMediaType,
    AVMediaTypeVideo,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use azul_core::resources::RawImageFormat;
use objc2_core_video::{
    kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVPixelBufferPixelFormatTypeKey, CVBufferGetAttachment, CVPixelBuffer,
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};

// The CoreVideo pixel formats and the RawImageFormat -> pixel format rule
// live with the slot, shared with the VideoToolbox codec.
pub(crate) use crate::desktop::extra::capture_slot::{
    cv_pixel_format_for, CV_PIXEL_FORMAT_420F as PIXEL_FORMAT_420F,
    CV_PIXEL_FORMAT_420V as PIXEL_FORMAT_420V,
};
use crate::desktop::extra::capture_slot::CaptureSlot;

struct DelegateIvars {
    slot: Arc<CaptureSlot>,
    /// Swizzle BGRA frames to RGBA8 when requested.
    want_rgba: bool,
}

/// Publishes one locked pixel buffer into `slot` (`420v`/`420f` as NV12 using the buffer's
/// YCbCr-matrix attachment or Rec.709 >= 720p / Rec.601 < 720p; BGRA as BGRA8 or swizzled RGBA8).
/// Returns `true` on the slot's first frame; shared by camera and screen backends.
///
/// # Safety
/// `pb` must be locked (`CVPixelBufferLockBaseAddress`) for the duration of
/// the call.
pub(crate) unsafe fn publish_pixel_buffer(
    slot: &CaptureSlot,
    pb: &CVPixelBuffer,
    want_rgba: bool,
) -> bool {
    let w = CVPixelBufferGetWidth(pb);
    let h = CVPixelBufferGetHeight(pb);
    let pixel_format = CVPixelBufferGetPixelFormatType(pb);
    if pixel_format == PIXEL_FORMAT_420V || pixel_format == PIXEL_FORMAT_420F {
        // SAFETY: an attachment lookup on a live buffer. The value is compared
        // by VALUE (`==` on CF types is `CFEqual`): the attachment comes from
        // the format description (CoreMedia's "same string"), which is not
        // CoreVideo's constant by address.
        #[allow(deprecated)] // CVBufferGetAttachment: present on every macOS
        let rec601 = unsafe {
            match CVBufferGetAttachment(pb, kCVImageBufferYCbCrMatrixKey, core::ptr::null_mut()) {
                Some(value) => *value == **kCVImageBufferYCbCrMatrix_ITU_R_601_4,
                None => h < 720,
            }
        };
        let format = RawImageFormat::nv12(!rec601, pixel_format == PIXEL_FORMAT_420F);
        let y = CVPixelBufferGetBaseAddressOfPlane(pb, 0) as *const u8;
        let y_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0);
        let uv = CVPixelBufferGetBaseAddressOfPlane(pb, 1) as *const u8;
        let uv_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);
        // SAFETY: the caller locked the buffer; the plane addresses and row
        // strides come from CoreVideo for this very buffer (the slot rejects
        // null planes and short strides).
        return unsafe { slot.publish_nv12(y, y_stride, uv, uv_stride, w, h, format) };
    }
    let stride = CVPixelBufferGetBytesPerRow(pb);
    let base = CVPixelBufferGetBaseAddress(pb) as *const u8;
    // SAFETY: as above, for the single-plane BGRA buffer.
    unsafe {
        if want_rgba {
            slot.publish_bgra(base, w, h, stride)
        } else {
            slot.publish_packed(base, w, h, stride, RawImageFormat::BGRA8)
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "AzulCameraDelegate"]
    #[ivars = DelegateIvars]
    struct FrameDelegate;

    unsafe impl NSObjectProtocol for FrameDelegate {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        unsafe fn capture_output(
            &self,
            _output: &AVCaptureOutput,
            sample_buffer: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            unsafe {
                let image = match sample_buffer.image_buffer() {
                    Some(i) => i,
                    None => return,
                };
                let pb = &*image;
                // Read-only lock (`kCVPixelBufferLock_ReadOnly`) so CoreVideo does not invalidate GPU/IOSurface caches.
                CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags(1));
                // Copy planes or rows into the slot's reusable buffer and wake the reader.
                let ivars = self.ivars();
                if publish_pixel_buffer(&ivars.slot, pb, ivars.want_rgba) {
                    // Log the very first frame only (the callback is hot).
                    crate::plog_info!(
                        "[camera] avfoundation: first frame {}x{} pixel format {:#010x}",
                        CVPixelBufferGetWidth(pb),
                        CVPixelBufferGetHeight(pb),
                        CVPixelBufferGetPixelFormatType(pb)
                    );
                }
                CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags(1));
            }
        }
    }
);

impl FrameDelegate {
    fn new(slot: Arc<CaptureSlot>, want_rgba: bool) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars { slot, want_rgba });
        unsafe { msg_send![super(this), init] }
    }
}

/// Live capture state behind the seam's `u64` handle (worker-thread-local).
struct AvfCam {
    session: Retained<AVCaptureSession>,
    #[cfg(target_os = "ios")]
    upright: Upright,
    /// Kept for `reconfigure` (frame rate lives on the device).
    device: Retained<AVCaptureDevice>,
    _delegate: Retained<FrameDelegate>,
    slot: Arc<CaptureSlot>,
    last_seq: u64,
}

/// Keeps the pictures of a phone's camera upright. The sensor lies on its side in the phone, and the phone is held this way
/// and that; the connection between the camera and our output turns the pictures (`videoOrientation`), so no copy is made.
#[cfg(target_os = "ios")]
struct Upright {
    connection: Option<Retained<AVCaptureConnection>>,
    /// The way the screen stands (`UIInterfaceOrientation`), as the main thread last said. 0: not known.
    screen: Arc<core::sync::atomic::AtomicI64>,
    asked: std::time::Instant,
    /// What the connection was last told.
    told: i64,
}

#[cfg(target_os = "ios")]
impl Upright {
    /// How often the way the screen stands is asked for while the camera runs.
    const ASK_EVERY: std::time::Duration = std::time::Duration::from_millis(300);

    /// How long the camera waits for the first answer: the pictures of an upright phone are the guess after that.
    const FIRST_ANSWER: std::time::Duration = std::time::Duration::from_millis(500);

    /// Asks the main thread (UIKit answers nobody else) and waits for the first answer. For the camera's worker thread.
    fn asked() -> Self {
        use core::sync::atomic::Ordering;
        let screen = Arc::new(core::sync::atomic::AtomicI64::new(0));
        let (answer, answered) = std::sync::mpsc::channel();
        dispatch2::DispatchQueue::main().exec_async(move || {
            // SAFETY: the main queue runs on the main thread.
            let _ = answer.send(unsafe { crate::desktop::shell2::ios::interface_orientation() });
        });
        screen.store(answered.recv_timeout(Self::FIRST_ANSWER).unwrap_or(0), Ordering::Relaxed);
        Self {
            connection: None,
            screen,
            asked: std::time::Instant::now(),
            told: 0,
        }
    }

    /// Asks again without waiting, when it is time; the answer is there for one of the next pictures.
    fn ask_now_and_then(&mut self) {
        if self.asked.elapsed() < Self::ASK_EVERY {
            return;
        }
        self.asked = std::time::Instant::now();
        let screen = self.screen.clone();
        dispatch2::DispatchQueue::main().exec_async(move || {
            // SAFETY: the main queue runs on the main thread.
            let stands = unsafe { crate::desktop::shell2::ios::interface_orientation() };
            screen.store(stands, core::sync::atomic::Ordering::Relaxed);
        });
    }

    /// 1 upright, 2 upside down, 3 and 4 on a side; upright while nobody has said.
    fn stands(&self) -> i64 {
        match self.screen.load(core::sync::atomic::Ordering::Relaxed) {
            known @ 1..=4 => known,
            _ => 1,
        }
    }

    /// Tells the connection when the screen stands another way than before.
    fn turn(&mut self) {
        let stands = self.stands();
        if stands == self.told {
            return;
        }
        let Some(connection) = self.connection.as_ref() else {
            return;
        };
        self.told = stands;
        // SAFETY: a live connection; the setter throws only when the turn is not supported, which is asked first. The four
        // values of UIInterfaceOrientation and AVCaptureVideoOrientation are the same (AVCam, Apple's sample).
        // Deprecated since iOS 17 for an angle that means another thing on some iPads; the names mean the same on all.
        #[allow(deprecated)]
        unsafe {
            if connection.isVideoOrientationSupported() {
                connection.setVideoOrientation(objc2_av_foundation::AVCaptureVideoOrientation(stands as isize));
            }
        }
    }

    /// The size to ask the sensor for, for an upright picture of `width` x `height`: the presets lie on their side.
    fn sensor_size(&self, width: u32, height: u32) -> (u32, u32) {
        if matches!(self.stands(), 1 | 2) {
            (height, width)
        } else {
            (width, height)
        }
    }
}

/// Returns `AVCaptureSessionPreset960x540` on macOS only (referencing the symbol on iOS fails
/// arm64 linking because iOS lacks the export).
#[cfg(target_os = "macos")]
fn preset_960x540() -> Option<&'static NSString> {
    // SAFETY: an extern NSString static AVFoundation defines since 10.7,
    // read exactly as the other presets in `preset_for` are.
    Some(unsafe { objc2_av_foundation::AVCaptureSessionPreset960x540 })
}

#[cfg(not(target_os = "macos"))]
fn preset_960x540() -> Option<&'static NSString> {
    None
}

/// Smallest session preset covering `width` x `height` (`None` keeps the session default;
/// sizes above 720p use `High`).
fn preset_for(width: u32, height: u32) -> Option<&'static NSString> {
    // SAFETY: the preset names are extern NSString statics AVFoundation
    // defines since 10.7; reading them is how every caller uses them.
    unsafe {
        if width == 0 || height == 0 {
            None
        } else if width <= 640 && height <= 480 {
            Some(AVCaptureSessionPreset640x480)
        } else if width <= 960 && height <= 540 && preset_960x540().is_some() {
            // macOS only — see `preset_960x540`. On iOS the arm is never
            // taken and a 960x540 request falls through to the 720p preset.
            preset_960x540()
        } else if width <= 1280 && height <= 720 {
            Some(AVCaptureSessionPreset1280x720)
        } else {
            Some(AVCaptureSessionPresetHigh)
        }
    }
}

/// Applies `fps` to the device (`0` keeps the default) after verifying active format ranges
/// (unsupported values throw `NSInvalidArgumentException`). Call while running so any preset
/// change has already selected the active format.
unsafe fn apply_fps(device: &AVCaptureDevice, fps: u32) {
    if fps == 0 {
        return;
    }
    let wanted = f64::from(fps);
    // SAFETY: `device` is a live AVCaptureDevice owned by the running
    // session; the frame-rate setters are only called after
    // `lockForConfiguration` succeeded and with a rate the active format's
    // ranges include (an unsupported rate would throw).
    unsafe {
        let format = device.activeFormat();
        let ranges = format.videoSupportedFrameRateRanges();
        let supported = ranges
            .iter()
            .any(|r| r.minFrameRate() - 0.01 <= wanted && wanted <= r.maxFrameRate() + 0.01);
        if !supported {
            crate::plog_info!(
                "[camera] avfoundation: {} fps is outside the active format's ranges — keeping \
                 the default rate",
                fps
            );
            return;
        }
        if device.lockForConfiguration().is_err() {
            return;
        }
        let duration = CMTime {
            value: 1,
            timescale: fps as i32,
            flags: CMTimeFlags::Valid,
            epoch: 0,
        };
        device.setActiveVideoMinFrameDuration(duration);
        device.setActiveVideoMaxFrameDuration(duration);
        device.unlockForConfiguration();
    }
}

/// Resolves an `AVCaptureDeviceType` constant by name via `dlsym(RTLD_DEFAULT, ..)` so newer
/// SDK constants (`External`, `ContinuityCamera`) do not create strong imports that fail `dyld`
/// at launch on older OS releases.
unsafe fn devtype_named(name: &core::ffi::CStr) -> Option<&'static AVCaptureDeviceType> {
    extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const core::ffi::c_char) -> *mut c_void;
    }
    /// `RTLD_DEFAULT` on Darwin: every image loaded into the process.
    const RTLD_DEFAULT: *mut c_void = -2_isize as *mut c_void;

    let address = unsafe { dlsym(RTLD_DEFAULT, name.as_ptr()) };
    if address.is_null() {
        return None;
    }
    let value = unsafe { *(address as *const *const AVCaptureDeviceType) };
    if value.is_null() {
        None
    } else {
        Some(unsafe { &*value })
    }
}

/// The device types this system knows, by their exported names, in the order they are asked for.
const DEVICE_TYPE_NAMES: [&core::ffi::CStr; 4] = [
    c"AVCaptureDeviceTypeBuiltInWideAngleCamera",
    c"AVCaptureDeviceTypeExternal",
    // The pre-macOS-14 synonym of `External`.
    c"AVCaptureDeviceTypeExternalUnknown",
    c"AVCaptureDeviceTypeContinuityCamera",
];

/// Selects the capture device at `index` via `AVCaptureDeviceDiscoverySession`, falling back
/// to device `0` or `defaultDeviceWithMediaType` and logging discovered devices once.
///
/// On an iPhone `index` counts among the cameras of the side `facing` (`geometry::choose_camera`): the first one the system
/// names is the back camera, whatever was asked for.
#[cfg_attr(not(target_os = "ios"), allow(unused_variables))]
unsafe fn select_device(
    media: &AVMediaType,
    index: u32,
    facing: azul_core::camera::CameraFacing,
) -> Option<Retained<AVCaptureDevice>> { unsafe {
    let mut types: Vec<&'static AVCaptureDeviceType> = Vec::new();
    for name in DEVICE_TYPE_NAMES {
        if let Some(t) = devtype_named(name) {
            // Dedup External vs ExternalUnknown (same string on macOS 14+
            // would double-count; the discovery session rejects dupes).
            if !types.iter().any(|e| *e == t) {
                types.push(t);
            }
        }
    }

    let devices = if types.is_empty() {
        None
    } else {
        let type_array = NSArray::from_slice(&types);
        let session =
            AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
                &type_array,
                Some(media),
                AVCaptureDevicePosition::Unspecified,
            );
        Some(session.devices())
    };

    if let Some(devices) = devices {
        let count = devices.count();
        // Log the device list once (open() re-runs on every capture start).
        static LOGGED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            let names: Vec<String> = (0..count)
                .map(|i| devices.objectAtIndex(i).localizedName().to_string())
                .collect();
            crate::plog_info!(
                "[camera] avfoundation: {} device(s) discovered: [{}]",
                count,
                names.join(", ")
            );
        });
        #[cfg(target_os = "ios")]
        {
            use azul_core::camera::CameraFacing;
            let sides: Vec<Option<CameraFacing>> = (0..count)
                .map(|i| match devices.objectAtIndex(i).position() {
                    AVCaptureDevicePosition::Front => Some(CameraFacing::Front),
                    AVCaptureDevicePosition::Back => Some(CameraFacing::Back),
                    _ => Some(CameraFacing::External),
                })
                .collect();
            if let Some(chosen) = super::geometry::choose_camera(&sides, facing, index as usize) {
                crate::plog_info!("[camera] avfoundation: {facing:?} asked, camera {chosen} of {sides:?}");
                return Some(devices.objectAtIndex(chosen));
            }
        }
        #[cfg(not(target_os = "ios"))]
        if count > 0 {
            let picked = if (index as usize) < count {
                index as usize
            } else {
                crate::plog_warn!(
                    "[camera] avfoundation: device index {} out of range ({} device(s)) → falling \
                     back to device 0",
                    index,
                    count
                );
                0
            };
            return Some(devices.objectAtIndex(picked));
        }
    }
    // No discovery session types resolved / no devices found — last resort.
    AVCaptureDevice::defaultDeviceWithMediaType(media)
}}

/// Opens capture device `request.index` with the smallest matching preset and fps, returning a
/// boxed handle.
pub(super) fn open(request: &CaptureRequest) -> Result<u64, DeviceClosed> {
    let (index, width, height) = (request.index, request.width, request.height);
    // TCC gate first: without authorization the session runs but vends only
    // black frames. Blocking (≤60 s prompt wait) is fine on this worker thread.
    if !super::avf_auth::ensure_camera_access() {
        return Err(DeviceClosed::NotAllowed);
    }
    unsafe {
        let media = match AVMediaTypeVideo {
            Some(m) => m,
            None => return Err(DeviceClosed::refused("AVFoundation knows no video")),
        };
        #[cfg(target_os = "ios")]
        let mut upright = Upright::asked();
        #[cfg(target_os = "ios")]
        let (width, height) = upright.sensor_size(width, height);
        let device = match select_device(media, index, request.facing) {
            Some(d) => d,
            None => return Err(DeviceClosed::NoDevice),
        };
        let input = match AVCaptureDeviceInput::deviceInputWithDevice_error(&device) {
            Ok(i) => i,
            Err(e) => return Err(DeviceClosed::refused(e.localizedDescription())),
        };
        let session = AVCaptureSession::new();
        // Select the smallest preset covering the requested size (defaulting to PresetHigh sends
        // 1080p frames to small tiles); presets are static NSStrings since 10.7.
        let preset: Option<&NSString> = preset_for(width, height);
        if !session.canAddInput(&input) {
            return Err(DeviceClosed::refused("the session does not take the camera"));
        }
        session.addInput(&input);
        if let Some(preset) = preset {
            if session.canSetSessionPreset(preset) {
                session.setSessionPreset(preset);
            }
        }

        let output = AVCaptureVideoDataOutput::new();
        // The format the widget wants, in the form the camera produces it:
        // NV12 ('420v' / '420f') or 32-BGRA - never a CPU conversion.
        let pixel_format = cv_pixel_format_for(request.format);
        let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
        let val = NSNumber::new_u32(pixel_format);
        let settings: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[key], &[val.as_ref() as &AnyObject]);
        output.setVideoSettings(Some(&settings));
        output.setAlwaysDiscardsLateVideoFrames(true);

        let slot = CaptureSlot::new();
        let delegate = FrameDelegate::new(slot.clone(), request.format == RawImageFormat::RGBA8);
        let queue = dispatch2::DispatchQueue::new("azul.camera", None);
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
        if !session.canAddOutput(&output) {
            return Err(DeviceClosed::refused("the session gives no pictures"));
        }
        session.addOutput(&output);
        // Before the session runs: a turn while it runs costs a few pictures.
        #[cfg(target_os = "ios")]
        {
            upright.connection = output.connectionWithMediaType(media);
            upright.turn();
        }
        session.startRunning();
        // After startRunning: the preset has settled the active format.
        apply_fps(&device, request.fps);

        let cam = AvfCam {
            session,
            #[cfg(target_os = "ios")]
            upright,
            device,
            _delegate: delegate,
            slot,
            last_seq: 0,
        };
        crate::plog_info!(
            "[camera] avfoundation: opened device (index {}), requested {}x{} as {:?} \
             (CoreVideo {:#010x}, no conversion)",
            index,
            width,
            height,
            request.format,
            pixel_format
        );
        Ok(Box::into_raw(Box::new(cam)) as u64)
    }
}

/// Takes the newest frame into `out` (zero-copy buffer swap), waiting up to ~1 s; timeouts return
/// `CaptureRead::Idle` so stalled or reconnecting cameras do not end the worker.
pub(super) fn read(handle: u64, out: &mut Vec<u8>) -> CaptureRead {
    let cam = match unsafe { (handle as *mut AvfCam).as_mut() } {
        Some(c) => c,
        None => return CaptureRead::Ended,
    };
    // The phone may have been turned since the last picture.
    #[cfg(target_os = "ios")]
    {
        cam.upright.ask_now_and_then();
        cam.upright.turn();
    }
    match cam.slot.take_newer(
        &mut cam.last_seq,
        out,
        std::time::Duration::from_millis(1000),
    ) {
        Some((width, height, format)) => CaptureRead::FrameIn {
            width,
            height,
            format,
        },
        None => CaptureRead::Idle,
    }
}

/// Live-switches a running session to the preset and fps for `request` via
/// `beginConfiguration`/`commitConfiguration`; returns `false` if `handle` is null.
pub(super) fn reconfigure(handle: u64, request: &CaptureRequest) -> bool {
    let cam = match unsafe { (handle as *mut AvfCam).as_mut() } {
        Some(c) => c,
        None => return false,
    };
    let (width, height) = (request.width, request.height);
    #[cfg(target_os = "ios")]
    let (width, height) = cam.upright.sensor_size(width, height);
    unsafe {
        if let Some(preset) = preset_for(width, height) {
            cam.session.beginConfiguration();
            if cam.session.canSetSessionPreset(preset) {
                cam.session.setSessionPreset(preset);
            }
            cam.session.commitConfiguration();
        }
        apply_fps(&cam.device, request.fps);
    }
    crate::plog_info!(
        "[camera] avfoundation: reconfigured to {}x{} @ {} fps (live preset switch)",
        request.width,
        request.height,
        request.fps
    );
    true
}

/// Stop the session + free the capture (drops the boxed `AvfCam`).
pub(super) fn close(handle: u64) {
    if handle != 0 {
        unsafe {
            let cam = Box::from_raw(handle as *mut AvfCam);
            cam.session.stopRunning();
            drop(cam);
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod matrix_tests {
    use core::ptr::NonNull;

    use azul_core::resources::RawImageFormat;
    use objc2_core_foundation::{CFRetained, CFString};
    use objc2_core_video::{
        kCVImageBufferYCbCrMatrixKey, CVAttachmentMode, CVPixelBuffer, CVPixelBufferCreate,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    };

    use super::{publish_pixel_buffer, PIXEL_FORMAT_420V};
    use crate::desktop::extra::capture_slot::CaptureSlot;

    /// Verifies that CoreMedia's YCbCr matrix attachment is compared by `CFEqual` value rather
    /// than pointer identity so 720p Rec.601 streams are not misread as Rec.709.
    #[test]
    fn a_rec601_matrix_named_by_an_equal_string_reads_as_rec601() {
        let mut raw: *mut CVPixelBuffer = core::ptr::null_mut();
        let status = unsafe {
            CVPixelBufferCreate(
                None,
                1280,
                720,
                PIXEL_FORMAT_420V,
                None,
                NonNull::from(&mut raw),
            )
        };
        assert_eq!(status, 0, "CVPixelBufferCreate");
        let pb: CFRetained<CVPixelBuffer> =
            unsafe { CFRetained::from_raw(NonNull::new(raw).expect("a pixel buffer")) };
        // The same characters as CoreVideo's constant, in a string of its own.
        let matrix = CFString::from_str("ITU_R_601_4");
        unsafe {
            pb.set_attachment(
                kCVImageBufferYCbCrMatrixKey,
                &matrix,
                CVAttachmentMode::ShouldPropagate,
            );
        }
        let slot = CaptureSlot::new();
        unsafe {
            CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags(1));
            publish_pixel_buffer(&slot, &pb, false);
            CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags(1));
        }
        let mut seq = 0;
        let mut out = Vec::new();
        let (w, h, format) = slot
            .take_newer(&mut seq, &mut out, std::time::Duration::from_millis(10))
            .expect("the buffer was published");
        assert_eq!((w, h), (1280, 720));
        assert_eq!(format, RawImageFormat::NV12Rec601Video);
    }
}
