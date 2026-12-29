//! macOS screen-capture backend using ScreenCaptureKit (macOS 12.3+), loaded at runtime via
//! `dlopen` and `AnyClass::get` so the binary still loads on older macOS (returning `0` on `open()`).
//!
//! Pipeline (matching `camera/avfoundation.rs`):
//! 1. Checks/requests Screen Recording TCC access via CoreGraphics (`10.15+`).
//! 2. Enumerates displays via `SCShareableContent`.
//! 3. Configures `SCContentFilter` + `SCStreamConfiguration` (NV12 `'420v'` or BGRA, defaulting to
//!    15 fps) and attaches a dynamic `SCStreamOutput` delegate.
//! 4. Parks complete frames in a shared slot without conversion for `read`; idle screens emit no
//!    new frames (`CaptureRead::Idle`).

use std::{
    ffi::c_void,
    sync::{mpsc, Arc, OnceLock},
    time::Duration,
};

use block2::RcBlock;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, AnyProtocol},
    AllocAnyThread, ClassType, DefinedClass,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_core_video::{
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString};

/// SCStreamOutputType.screen
const SC_STREAM_OUTPUT_TYPE_SCREEN: isize = 0;
/// `SCFrameStatus.complete`: a new frame.
const SC_FRAME_STATUS_COMPLETE: isize = 0;
/// `SCFrameStatus.started`: the first frame after the stream started.
const SC_FRAME_STATUS_STARTED: isize = 4;
/// The frame rate when the request leaves it to the backend.
const DEFAULT_SCREEN_FPS: u32 = 15;

use azul_core::{resources::RawImageFormat, screencap::ScreenCaptureSource};

use crate::desktop::extra::camera::avfoundation::{cv_pixel_format_for, publish_pixel_buffer};

extern "C" {
    /// CoreMedia (linked through objc2-core-media): the per-sample
    /// attachment dictionaries (a CFArray, toll-free bridged to NSArray).
    fn CMSampleBufferGetSampleAttachmentsArray(
        sbuf: *const c_void,
        create_if_necessary: u8,
    ) -> *const c_void;
}

/// `SCStreamFrameInfoStatus` (an NSString constant of ScreenCaptureKit),
/// read once from the loaded framework. `None` when it cannot be found: then
/// every frame with pixels counts as complete.
fn frame_status_key() -> Option<*mut AnyObject> {
    static KEY: OnceLock<usize> = OnceLock::new();
    let key = *KEY.get_or_init(|| {
        let Some(Some(lib)) = SCK_LIB.get() else {
            return 0;
        };
        // SAFETY: a data symbol of type `NSString *const`; read once.
        unsafe {
            match lib.get::<*const *mut AnyObject>(b"SCStreamFrameInfoStatus\0") {
                Ok(sym) => (**sym) as usize,
                Err(_) => 0,
            }
        }
    });
    (key != 0).then_some(key as *mut AnyObject)
}

/// Returns `true` if `sample_buffer`'s `SCStreamFrameInfoStatus` is complete or started (or
/// unreadable), skipping idle/blank/suspended/stopped buffers.
///
/// # Safety
/// `sample_buffer` must be a live sample buffer.
unsafe fn is_complete_frame(sample_buffer: &CMSampleBuffer) -> bool {
    let Some(key) = frame_status_key() else {
        return true;
    };
    // SAFETY: CoreMedia on a live sample buffer; the array (if any) is
    // borrowed from it (Get rule) and read through NSArray / NSDictionary,
    // their toll-free bridged counterparts.
    unsafe {
        let array = CMSampleBufferGetSampleAttachmentsArray(
            sample_buffer as *const CMSampleBuffer as *const c_void,
            0,
        ) as *mut AnyObject;
        if array.is_null() {
            return true;
        }
        let count: usize = msg_send![array, count];
        if count == 0 {
            return true;
        }
        let dict: *mut AnyObject = msg_send![array, objectAtIndex: 0usize];
        if dict.is_null() {
            return true;
        }
        let status: *mut AnyObject = msg_send![dict, objectForKey: key];
        if status.is_null() {
            return true;
        }
        let status: isize = msg_send![status, integerValue];
        status == SC_FRAME_STATUS_COMPLETE || status == SC_FRAME_STATUS_STARTED
    }
}

use azul_layout::widgets::capture_common::{CaptureRead, CaptureRequest, DeviceClosed};

use crate::desktop::extra::capture_slot::CaptureSlot;

// Runtime framework loading

/// Keeps ScreenCaptureKit resident once loaded (classes stay registered).
static SCK_LIB: OnceLock<Option<libloading::Library>> = OnceLock::new();

/// dlopen ScreenCaptureKit; `None` on macOS < 12.3 (framework absent).
fn ensure_sck_loaded() -> bool {
    SCK_LIB
        .get_or_init(|| {
            let path = "/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit";
            match unsafe { libloading::Library::new(path) } {
                Ok(l) => {
                    crate::plog_info!("[screencap] ScreenCaptureKit loaded (macOS 12.3+)");
                    Some(l)
                }
                Err(e) => {
                    crate::plog_warn!(
                        "[screencap] ScreenCaptureKit unavailable (needs macOS 12.3+): {}",
                        e
                    );
                    None
                }
            }
        })
        .is_some()
}

fn sck_class(name: &str) -> Option<&'static AnyClass> {
    let cname = std::ffi::CString::new(name).ok()?;
    AnyClass::get(&cname)
}

/// Queues the screen-capture permission outcome into `process_app` services (needed because `open` is a context-free function pointer).
fn report_screen_permission(state: azul_layout::managers::permission::PermissionState) {
    if let Some(services) = crate::desktop::process_app::services() {
        services.permission.push((
            azul_layout::managers::permission::Capability::ScreenCapture,
            state,
        ));
    }
}

/// Preflights/requests Screen Recording TCC access via CoreGraphics (10.15+); returns `true` when symbols are absent on older macOS.
fn ensure_screen_access() -> bool {
    unsafe {
        let cg = match libloading::Library::new(
            "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics",
        ) {
            Ok(l) => l,
            Err(_) => return true,
        };
        let preflight: libloading::Symbol<'_, unsafe extern "C" fn() -> bool> =
            match cg.get(b"CGPreflightScreenCaptureAccess\0") {
                Ok(s) => s,
                Err(_) => return true,
            };
        if preflight() {
            // Report grant to PermissionManager so ScreenCapture does not stay NotDetermined.
            report_screen_permission(azul_layout::managers::permission::PermissionState::Granted(
                azul_layout::managers::permission::PermissionQuality::Full,
            ));
            return true;
        }
        // Not granted yet — trigger the prompt (first time) / System-Settings
        // deep link. The user may grant asynchronously; report current state.
        if let Ok(request) =
            cg.get::<unsafe extern "C" fn() -> bool>(b"CGRequestScreenCaptureAccess\0")
        {
            let granted = request();
            crate::plog_warn!(
                "[screencap] Screen-Recording permission {} — grant it under System Settings → \
                 Privacy & Security → Screen Recording (a terminal-launched binary is listed as \
                 the terminal app), then retry",
                if granted {
                    "granted"
                } else {
                    "not yet granted"
                }
            );
            // Report Denied when still ungranted after requesting; macOS prevents re-prompting until reset.
            report_screen_permission(if granted {
                azul_layout::managers::permission::PermissionState::Granted(
                    azul_layout::managers::permission::PermissionQuality::Full,
                )
            } else {
                azul_layout::managers::permission::PermissionState::Denied
            });
            return granted;
        }
        false
    }
}

// SCStreamOutput delegate

struct OutputIvars {
    slot: Arc<CaptureSlot>,
    /// Swizzle BGRA to RGBA8 for callers expecting RGBA8.
    want_rgba: bool,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "AzulScreenCapOutput"]
    #[ivars = OutputIvars]
    struct ScreenCapOutput;

    unsafe impl NSObjectProtocol for ScreenCapOutput {}

    impl ScreenCapOutput {
        /// `-[SCStreamOutput stream:didOutputSampleBuffer:ofType:]`. The
        /// protocol is attached dynamically in `attach_protocol` (it only
        /// exists at runtime, after the framework loads).
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        unsafe fn stream_did_output(
            &self,
            _stream: *mut AnyObject,
            sample_buffer: *mut CMSampleBuffer,
            of_type: isize,
        ) {
            if of_type != SC_STREAM_OUTPUT_TYPE_SCREEN || sample_buffer.is_null() {
                return;
            }
            unsafe {
                let sample_buffer = &*sample_buffer;
                // Skip idle, blank, and suspended status buffers.
                if !is_complete_frame(sample_buffer) {
                    return;
                }
                let image = match sample_buffer.image_buffer() {
                    Some(i) => i,
                    // Idle/status-only sample buffers carry no pixels — skip.
                    None => return,
                };
                let pb = &*image;
                // Lock read-only so CoreVideo does not invalidate GPU/IOSurface caches.
                CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags(1));
                // Copy planes into the slot's reused buffer and wake the reader.
                let ivars = self.ivars();
                if publish_pixel_buffer(&ivars.slot, pb, ivars.want_rgba) {
                    crate::plog_info!(
                        "[screencap] ScreenCaptureKit: first frame {}x{} pixel format {:#010x}",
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

impl ScreenCapOutput {
    fn new(slot: Arc<CaptureSlot>, want_rgba: bool) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars { slot, want_rgba });
        unsafe { msg_send![super(this), init] }
    }

    /// Attach the (runtime-only) `SCStreamOutput` protocol to our class so
    /// `-conformsToProtocol:` checks inside SCStream pass. Once.
    fn attach_protocol() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| unsafe {
            if let Some(proto) = AnyProtocol::get(c"SCStreamOutput") {
                let cls = Self::class();
                objc2::ffi::class_addProtocol(cls as *const AnyClass as *mut AnyClass, proto);
            }
        });
    }
}

/// `-[NSError localizedDescription]` for logs ("" when null).
unsafe fn error_desc(err: *mut AnyObject) -> String {
    if err.is_null() {
        return String::new();
    }
    unsafe {
        let desc: *mut AnyObject = msg_send![&*err, localizedDescription];
        if desc.is_null() {
            return String::new();
        }
        (*(desc as *const NSString)).to_string()
    }
}

/// `Send` wrapper for an ObjC pointer retained across the completion-handler -> `open()` channel.
struct SendPtr(*mut AnyObject);
unsafe impl Send for SendPtr {}

// Live capture handle

/// Live capture state behind the seam's `u64` handle (worker-thread-local).
struct SckScreen {
    stream: Retained<AnyObject>,
    _output: Retained<ScreenCapOutput>,
    /// The sample-handler dispatch queue must outlive the stream.
    _queue: dispatch2::DispatchRetained<dispatch2::DispatchQueue>,
    slot: Arc<CaptureSlot>,
    last_seq: u64,
    /// Captured source dimensions in points (fallback output size for zero-sized requests and `reconfigure`).
    source_size: (usize, usize),
}

/// A fresh `SCStreamConfiguration`: the widget's pixel format (NV12 '420v'
/// for the encoder, or BGRA), cursor on, `width` x `height` output (SCK
/// scales on the GPU), `fps` (0 -> 15). Shared by `open` and `reconfigure`.
unsafe fn make_config(
    sc_config: &AnyClass,
    width: usize,
    height: usize,
    fps: u32,
    format: RawImageFormat,
    show_cursor: bool,
) -> Option<Retained<AnyObject>> {
    let config: *mut AnyObject = msg_send![sc_config, new];
    let config = unsafe { Retained::from_raw(config)? };
    let _: () = msg_send![&*config, setWidth: width];
    let _: () = msg_send![&*config, setHeight: height];
    let _: () = msg_send![&*config, setPixelFormat: cv_pixel_format_for(format)];
    let _: () = msg_send![&*config, setShowsCursor: show_cursor];
    let _: () = msg_send![&*config, setQueueDepth: 5isize];
    let fps = if fps > 0 { fps } else { DEFAULT_SCREEN_FPS };
    let interval = CMTime {
        value: 1,
        timescale: fps as i32,
        flags: CMTimeFlags::Valid,
        epoch: 0,
    };
    let _: () = msg_send![&*config, setMinimumFrameInterval: interval];
    Some(config)
}

/// Opens the display or the window of `request.source` and starts an `SCStream`, returning a boxed handle. One that is not there is
/// [`DeviceClosed::NoDevice`]: never another display in its place, because the person did not choose to show that one.
pub(super) fn open(request: &CaptureRequest) -> Result<u64, DeviceClosed> {
    let (width, height) = (request.width, request.height);
    if !ensure_sck_loaded() {
        return Err(DeviceClosed::refused("ScreenCaptureKit cannot be loaded"));
    }
    if !ensure_screen_access() {
        return Err(DeviceClosed::NotAllowed);
    }
    let (sc_content, sc_filter, sc_config, sc_stream) = match (
        sck_class("SCShareableContent"),
        sck_class("SCContentFilter"),
        sck_class("SCStreamConfiguration"),
        sck_class("SCStream"),
    ) {
        (Some(a), Some(b), Some(c), Some(d)) => (a, b, c, d),
        _ => {
            return Err(DeviceClosed::refused("ScreenCaptureKit has not what is needed"));
        }
    };

    unsafe {
        // 1. Shareable content (async completion handler -> channel)
        let (tx, rx) = mpsc::channel::<Result<SendPtr, String>>();
        let tx2 = tx.clone();
        let block = RcBlock::new(move |content: *mut AnyObject, error: *mut AnyObject| {
            if !content.is_null() {
                // Retain across the channel hop; balanced by from_raw below.
                let _: *mut AnyObject = msg_send![&*content, retain];
                let _ = tx2.send(Ok(SendPtr(content)));
            } else {
                let _ = tx2.send(Err(error_desc(error)));
            }
        });
        let _: () = msg_send![
            sc_content,
            getShareableContentExcludingDesktopWindows: true,
            onScreenWindowsOnly: true,
            completionHandler: &*block
        ];
        let content: Retained<AnyObject> = match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(ptr)) => match Retained::from_raw(ptr.0) {
                Some(c) => c,
                None => return Err(DeviceClosed::refused("no list of the screens")),
            },
            Ok(Err(e)) => {
                return Err(DeviceClosed::refused(format_args!("no list of the screens (is recording the screen allowed?): {e}")));
            }
            Err(_) => {
                return Err(DeviceClosed::refused("the system did not list the screens in time"));
            }
        };

        // 2. Pick display
        let displays: *mut AnyObject = msg_send![&*content, displays];
        if displays.is_null() {
            return Err(DeviceClosed::NoDevice);
        }
        let displays = &*(displays as *const NSArray<AnyObject>);
        let count = displays.count();
        if count == 0 {
            return Err(DeviceClosed::NoDevice);
        }
        let idx = match request.source {
            // a window has a filter of its own (step 3): of the display only the size is read, for a window without one
            ScreenCaptureSource::Window(_) => 0,
            ScreenCaptureSource::PrimaryDisplay | ScreenCaptureSource::Display(_) | ScreenCaptureSource::DisplayId(_) => {
                let numbers: Vec<u32> = (0..count)
                    .map(|i| {
                        let d: *mut AnyObject = msg_send![displays, objectAtIndex: i];
                        msg_send![&*d, displayID]
                    })
                    .collect();
                let main = crate::desktop::shell2::macos::coregraphics::main_display();
                match crate::desktop::display::place_of_source(request.source, main, &numbers) {
                    Some(place) => place,
                    None => {
                        crate::plog_warn!("[screencap] {:?} is not among the {count} displays: nothing is captured", request.source);
                        return Err(DeviceClosed::NoDevice);
                    }
                }
            }
        };
        let display: *mut AnyObject = msg_send![displays, objectAtIndex: idx];

        // Display size in points; SCK scales output to the config size.
        let disp_w: isize = msg_send![&*display, width];
        let disp_h: isize = msg_send![&*display, height];
        let out_w = if width > 0 {
            width as usize
        } else {
            disp_w.max(1) as usize
        };
        let out_h = if height > 0 {
            height as usize
        } else {
            disp_h.max(1) as usize
        };

        // 3. Filter + configuration
        // Exclude this process's windows on display capture (`exclude_self`) to avoid repaint feedback loops.
        let empty: Retained<NSArray<AnyObject>> = NSArray::new();
        let mut filter: *mut AnyObject = core::ptr::null_mut();
        let (mut out_w, mut out_h) = (out_w, out_h);
        if let ScreenCaptureSource::Window(window) = request.source {
            let windows: *mut AnyObject = msg_send![&*content, windows];
            if !windows.is_null() {
                let windows = &*(windows as *const NSArray<AnyObject>);
                for i in 0..windows.count() {
                    let w: *mut AnyObject = msg_send![windows, objectAtIndex: i];
                    let id: u32 = msg_send![&*w, windowID];
                    if u64::from(id) == window {
                        let f: *mut AnyObject = msg_send![sc_filter, alloc];
                        filter = msg_send![f, initWithDesktopIndependentWindow: w];
                        // The window's frame in points sizes a zero request.
                        if width == 0 || height == 0 {
                            let frame: objc2_foundation::NSRect = msg_send![&*w, frame];
                            out_w = (frame.size.width.max(1.0)) as usize;
                            out_h = (frame.size.height.max(1.0)) as usize;
                        }
                        break;
                    }
                }
            }
            if filter.is_null() {
                crate::plog_warn!("[screencap] window {window} cannot be captured (closed or off the screen?): nothing is captured");
                return Err(DeviceClosed::NoDevice);
            }
        }
        // The apps left out of the picture - this process's own when `exclude_self`, and the apps whose
        // bundle ids the request names (their windows that open later too): one filter for all of them.
        if filter.is_null() && (request.exclude_self || !request.exclude.is_empty()) {
            let apps: *mut AnyObject = msg_send![&*content, applications];
            if !apps.is_null() {
                let apps = &*(apps as *const NSArray<AnyObject>);
                let me = std::process::id() as i32;
                let mut left_out: Vec<Retained<AnyObject>> = Vec::new();
                for i in 0..apps.count() {
                    let app: *mut AnyObject = msg_send![apps, objectAtIndex: i];
                    let pid: i32 = msg_send![&*app, processID];
                    let bundle: *mut AnyObject = msg_send![&*app, bundleIdentifier];
                    let bundle_id = if bundle.is_null() { String::new() } else { (*(bundle as *const NSString)).to_string() };
                    let named = !bundle_id.is_empty() && request.exclude.apps().any(|id| id == bundle_id);
                    if (request.exclude_self && pid == me) || named {
                        if let Some(app) = Retained::retain(app) {
                            left_out.push(app);
                        }
                    }
                }
                if !left_out.is_empty() {
                    let list: Retained<NSArray<AnyObject>> = NSArray::from_retained_slice(&left_out);
                    let f: *mut AnyObject = msg_send![sc_filter, alloc];
                    filter = msg_send![
                        f,
                        initWithDisplay: display,
                        excludingApplications: &*list,
                        exceptingWindows: &*empty
                    ];
                }
            }
        }
        if filter.is_null() {
            let f: *mut AnyObject = msg_send![sc_filter, alloc];
            filter = msg_send![f, initWithDisplay: display, excludingWindows: &*empty];
        }
        let filter = match Retained::from_raw(filter) {
            Some(f) => f,
            None => return Err(DeviceClosed::refused("no filter for the screen")),
        };

        let config = match make_config(sc_config, out_w, out_h, request.fps, request.format, request.show_cursor) {
            Some(c) => c,
            None => return Err(DeviceClosed::refused("no settings for the stream")),
        };

        // 4. Stream + output delegate
        let stream: *mut AnyObject = msg_send![sc_stream, alloc];
        let nil_delegate: *mut AnyObject = core::ptr::null_mut();
        let stream: *mut AnyObject = msg_send![
            stream,
            initWithFilter: &*filter,
            configuration: &*config,
            delegate: nil_delegate
        ];
        let stream = match Retained::from_raw(stream) {
            Some(s) => s,
            None => return Err(DeviceClosed::refused("no stream")),
        };

        ScreenCapOutput::attach_protocol();
        let slot = CaptureSlot::new();
        let output = ScreenCapOutput::new(slot.clone(), request.format == RawImageFormat::RGBA8);
        let queue = dispatch2::DispatchQueue::new("azul.screencap", None);
        let queue_ptr: *mut AnyObject = &*queue as *const _ as *mut AnyObject;

        // `type` is a Rust keyword and objc2's msg_send! registers `r#type:`
        // literally (no raw-prefix strip), so this one selector is sent by
        // hand through objc_msgSend.
        let mut err: *mut AnyObject = core::ptr::null_mut();
        let sel = objc2::runtime::Sel::register(c"addStreamOutput:type:sampleHandlerQueue:error:");
        let send: unsafe extern "C" fn(
            *mut AnyObject,
            objc2::runtime::Sel,
            *mut AnyObject,
            isize,
            *mut AnyObject,
            *mut *mut AnyObject,
        ) -> objc2::runtime::Bool = core::mem::transmute(objc2::ffi::objc_msgSend as *const c_void);
        let ok = send(
            Retained::as_ptr(&stream) as *mut AnyObject,
            sel,
            Retained::as_ptr(&output) as *const ScreenCapOutput as *mut AnyObject,
            SC_STREAM_OUTPUT_TYPE_SCREEN,
            queue_ptr,
            &mut err,
        )
        .as_bool();
        if !ok {
            return Err(DeviceClosed::refused(error_desc(err)));
        }

        // 5. Start stream (async completion handler -> channel)
        let (stx, srx) = mpsc::channel::<String>();
        let sblock = RcBlock::new(move |error: *mut AnyObject| {
            let _ = stx.send(if error.is_null() {
                String::new()
            } else {
                error_desc(error)
            });
        });
        let _: () = msg_send![&*stream, startCaptureWithCompletionHandler: &*sblock];
        match srx.recv_timeout(Duration::from_secs(10)) {
            Ok(e) if e.is_empty() => {}
            Ok(e) => {
                return Err(DeviceClosed::refused(e));
            }
            Err(_) => {
                return Err(DeviceClosed::refused("the stream did not start in time"));
            }
        }

        crate::plog_info!(
            "[screencap] ScreenCaptureKit: display {} of {} → {}x{} {:?} @{}fps{}{}",
            idx,
            count,
            out_w,
            out_h,
            request.format,
            request.fps_or(DEFAULT_SCREEN_FPS),
            if matches!(request.source, ScreenCaptureSource::Window(_)) { " (window)" } else { "" },
            if request.exclude_self {
                ", own windows excluded"
            } else {
                ""
            }
        );
        Ok(Box::into_raw(Box::new(SckScreen {
            stream,
            _output: output,
            _queue: queue,
            slot,
            last_seq: 0,
            source_size: (disp_w.max(1) as usize, disp_h.max(1) as usize),
        })) as u64)
    }
}

/// Swaps the newest frame into `out` without copying; returns `CaptureRead::Idle` after timeout when the screen has not changed.
pub(super) fn read(handle: u64, out: &mut Vec<u8>) -> CaptureRead {
    let scr = match unsafe { (handle as *mut SckScreen).as_mut() } {
        Some(s) => s,
        None => return CaptureRead::Ended,
    };
    match scr
        .slot
        .take_newer(&mut scr.last_seq, out, Duration::from_millis(1000))
    {
        Some((width, height, format)) => CaptureRead::FrameIn {
            width,
            height,
            format,
        },
        None => CaptureRead::Idle,
    }
}

/// Updates the output size and fps of the active stream via `updateConfiguration:completionHandler:`, returning `false` on failure.
pub(super) fn reconfigure(handle: u64, request: &CaptureRequest) -> bool {
    let scr = match unsafe { (handle as *mut SckScreen).as_mut() } {
        Some(s) => s,
        None => return false,
    };
    let Some(sc_config) = sck_class("SCStreamConfiguration") else {
        return false;
    };
    let out_w = if request.width > 0 {
        request.width as usize
    } else {
        scr.source_size.0
    };
    let out_h = if request.height > 0 {
        request.height as usize
    } else {
        scr.source_size.1
    };
    unsafe {
        let Some(config) = make_config(sc_config, out_w, out_h, request.fps, request.format, request.show_cursor) else {
            return false;
        };
        let (tx, rx) = mpsc::channel::<String>();
        let block = RcBlock::new(move |error: *mut AnyObject| {
            let _ = tx.send(if error.is_null() {
                String::new()
            } else {
                error_desc(error)
            });
        });
        let _: () =
            msg_send![&*scr.stream, updateConfiguration: &*config, completionHandler: &*block];
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(e) if e.is_empty() => {
                crate::plog_info!(
                    "[screencap] ScreenCaptureKit: reconfigured to {}x{} @{}fps (live)",
                    out_w,
                    out_h,
                    request.fps_or(DEFAULT_SCREEN_FPS)
                );
                true
            }
            Ok(e) => {
                crate::plog_warn!("[screencap] updateConfiguration failed: {}", e);
                false
            }
            Err(_) => {
                crate::plog_warn!("[screencap] updateConfiguration timed out");
                false
            }
        }
    }
}

/// Stop the stream + free the capture (drops the boxed `SckScreen`).
pub(super) fn close(handle: u64) {
    if handle != 0 {
        unsafe {
            let scr = Box::from_raw(handle as *mut SckScreen);
            let noop = RcBlock::new(move |_error: *mut AnyObject| {});
            let _: () = msg_send![&*scr.stream, stopCaptureWithCompletionHandler: &*noop];
            // Give the stop a moment so the sample queue drains before drop.
            std::thread::sleep(Duration::from_millis(50));
            drop(scr);
        }
    }
}
