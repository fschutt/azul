//! Android camera capture backend via the NDK Camera2 C API (`ndk-sys`).
//!
//! Opens the camera of the asked side, attaches a `YUV_420_888` `AImageReader`, runs a repeating
//! preview session (with `None` state callbacks), and converts frames to RGBA in `read`, turned
//! upright for the way the phone is held (`geometry::upright_quarters`).
//!
//! Prompts for runtime `Capability::Camera` permission on `open` via
//! `permission::android::ensure`. If denied, absent, or in use, `open` returns [`NOT_OPENED`]
//! (yielding an empty tile rather than a synthetic test pattern).

use std::{os::raw::c_char, ptr};

use azul_core::camera::CameraFacing;
use azul_layout::managers::permission::Capability;
use jni::objects::JObject;

use ndk_sys::{
    ACameraCaptureSession, ACameraCaptureSession_close, ACameraCaptureSession_setRepeatingRequest,
    ACameraCaptureSession_stateCallbacks, ACameraDevice, ACameraDevice_StateCallbacks,
    ACameraDevice_close, ACameraDevice_createCaptureRequest, ACameraDevice_createCaptureSession,
    ACameraDevice_request_template, ACameraIdList, ACameraManager, ACameraManager_create,
    ACameraManager_delete, ACameraManager_deleteCameraIdList, ACameraManager_getCameraIdList,
    ACameraManager_getCameraCharacteristics, ACameraManager_openCamera, ACameraMetadata,
    ACameraMetadata_const_entry, ACameraMetadata_free, ACameraMetadata_getConstEntry,
    acamera_metadata_enum_acamera_lens_facing, acamera_metadata_tag, ACameraOutputTarget, ACameraOutputTarget_create, ACaptureRequest,
    ACaptureRequest_addTarget, ACaptureRequest_free, ACaptureSessionOutput,
    ACaptureSessionOutputContainer, ACaptureSessionOutputContainer_add,
    ACaptureSessionOutputContainer_create, ACaptureSessionOutputContainer_free,
    ACaptureSessionOutput_create, ACaptureSessionOutput_free, ACameraOutputTarget_free, AImage,
    AImageReader, AImageReader_acquireLatestImage,
    AImageReader_delete, AImageReader_getWindow, AImageReader_new, AImage_delete,
    AImage_getHeight, AImage_getPlaneData, AImage_getPlanePixelStride, AImage_getPlaneRowStride,
    AImage_getWidth,
};

use super::geometry::{self, YuvPlane};

const AIMAGE_FORMAT_YUV_420_888: i32 = 0x23;

/// Live capture state behind the seam's `u64` handle (worker-thread-local).
struct AndroidCam {
    manager: *mut ACameraManager,
    device: *mut ACameraDevice,
    session: *mut ACameraCaptureSession,
    reader: *mut AImageReader,
    request: *mut ACaptureRequest,
    target: *mut ACameraOutputTarget,
    container: *mut ACaptureSessionOutputContainer,
    output: *mut ACaptureSessionOutput,
    /// The camera's own turn (`ACAMERA_SENSOR_ORIENTATION`) and whether it looks at the user.
    sensor: i32,
    front: bool,
    /// How far the screen's content is turned, and when that was asked last.
    display: i32,
    display_asked: std::time::Instant,
    /// The frame as the sensor delivers it, before it is turned.
    lying: Vec<u8>,
}

/// How often the screen's rotation is asked for while the camera runs.
const DISPLAY_ASK_EVERY: std::time::Duration = std::time::Duration::from_millis(300);

/// `Display.getRotation()` in degrees; `None` while there is no activity to ask.
fn display_rotation() -> Option<i32> {
    let vm_ptr = crate::desktop::shell2::android::java_vm_ptr();
    let activity_ptr = crate::desktop::shell2::android::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return None;
    }
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
    let activity = unsafe { JObject::from_raw(activity_ptr as jni::sys::jobject) };
    let asked = (|| {
        let windows = env
            .call_method(&activity, "getWindowManager", "()Landroid/view/WindowManager;", &[])?
            .l()?;
        let display = env
            .call_method(&windows, "getDefaultDisplay", "()Landroid/view/Display;", &[])?
            .l()?;
        env.call_method(&display, "getRotation", "()I", &[])?.i()
    })();
    match asked {
        // `Surface.ROTATION_0` .. `ROTATION_270` are 0 .. 3.
        Ok(quarters) => Some(quarters.rem_euclid(4) * 90),
        Err(_) => {
            let _ = env.exception_clear();
            None
        }
    }
}

/// What the system says of one camera.
struct Characteristics {
    side: Option<CameraFacing>,
    sensor: i32,
    /// The sizes it delivers `YUV_420_888` in.
    sizes: Vec<(u32, u32)>,
}

/// The `i32` values of `tag` (empty for a camera without it).
unsafe fn metadata_i32(metadata: *const ACameraMetadata, tag: acamera_metadata_tag) -> Vec<i32> {
    let mut entry: ACameraMetadata_const_entry = unsafe { std::mem::zeroed() };
    unsafe { ACameraMetadata_getConstEntry(metadata, tag.0, &mut entry) };
    let values = unsafe { entry.data.i32_ };
    if entry.count == 0 || values.is_null() {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(values, entry.count as usize) }.to_vec()
}

/// [`Characteristics`] of the camera `id`; of a camera that answers nothing, none.
unsafe fn characteristics(manager: *mut ACameraManager, id: *const c_char) -> Characteristics {
    let mut found = Characteristics {
        side: None,
        sensor: 0,
        sizes: Vec::new(),
    };
    let mut metadata: *mut ACameraMetadata = ptr::null_mut();
    unsafe { ACameraManager_getCameraCharacteristics(manager, id, &mut metadata) };
    if metadata.is_null() {
        return found;
    }
    // The lens' side is one byte.
    let mut entry: ACameraMetadata_const_entry = unsafe { std::mem::zeroed() };
    unsafe { ACameraMetadata_getConstEntry(metadata, acamera_metadata_tag::ACAMERA_LENS_FACING.0, &mut entry) };
    let lens = unsafe { entry.data.u8_ };
    if entry.count > 0 && !lens.is_null() {
        type Lens = acamera_metadata_enum_acamera_lens_facing;
        let side = acamera_metadata_enum_acamera_lens_facing(u32::from(unsafe { *lens }));
        found.side = Some(if side == Lens::ACAMERA_LENS_FACING_FRONT {
            CameraFacing::Front
        } else if side == Lens::ACAMERA_LENS_FACING_BACK {
            CameraFacing::Back
        } else {
            CameraFacing::External
        });
    }
    let sensor = unsafe { metadata_i32(metadata, acamera_metadata_tag::ACAMERA_SENSOR_ORIENTATION) };
    found.sensor = sensor.first().copied().unwrap_or(0);
    // (format, width, height, input?) one after the other.
    let streams = unsafe { metadata_i32(metadata, acamera_metadata_tag::ACAMERA_SCALER_AVAILABLE_STREAM_CONFIGURATIONS) };
    found.sizes = streams
        .chunks_exact(4)
        .filter(|s| s[0] == AIMAGE_FORMAT_YUV_420_888 && s[3] == 0)
        .filter_map(|s| Some((u32::try_from(s[1]).ok()?, u32::try_from(s[2]).ok()?)))
        .collect();
    unsafe { ACameraMetadata_free(metadata) };
    found
}

/// Sentinel handle for an unopened camera; distinct from `0` (which triggers the color-cycle test pattern)
/// so reads end immediately and the tile keeps its placeholder.
const NOT_OPENED: u64 = 1;

/// Open camera `index` at the request's size: ask for the permission first (once, waiting for the answer), then
/// [`open_device`]. A camera that is not opened is [`NOT_OPENED`], never `0`.
pub fn open(request: &azul_layout::widgets::capture_common::CaptureRequest) -> u64 {
    let state = crate::desktop::extra::permission::android::ensure(
        Capability::Camera,
        crate::desktop::extra::permission::android::DIALOG_PATIENCE,
    );
    if !state.is_granted() {
        crate::plog_warn!(
            "[camera] not opened: the camera permission is {:?} (the tile stays empty; the app reads the state with get_permission_status(Camera) and offers the settings)",
            state
        );
        return NOT_OPENED;
    }
    match open_device(request) {
        0 => {
            crate::plog_warn!(
                "[camera] the camera could not be opened (absent, in use by another app, or the Camera2 session failed): the tile stays empty, no test pattern stands in for it"
            );
            NOT_OPENED
        }
        handle => handle,
    }
}

/// Open the camera `geometry::choose_camera` finds, at the size of its own that covers the
/// request (a request for the upright picture), YUV_420_888. Returns a boxed handle, or `0` on
/// failure.
fn open_device(request: &azul_layout::widgets::capture_common::CaptureRequest) -> u64 {
    let (index, facing) = (request.index as usize, request.facing);
    let width = if request.width == 0 {
        640
    } else {
        request.width
    };
    let height = if request.height == 0 {
        480
    } else {
        request.height
    };
    unsafe {
        let manager = ACameraManager_create();
        if manager.is_null() {
            return 0;
        }
        let mut id_list: *mut ACameraIdList = ptr::null_mut();
        ACameraManager_getCameraIdList(manager, &mut id_list);
        if id_list.is_null() {
            ACameraManager_delete(manager);
            return 0;
        }
        let n = usize::try_from((*id_list).numCameras).unwrap_or(0);
        let cameras: Vec<Characteristics> = (0..n)
            .map(|i| characteristics(manager, *(*id_list).cameraIds.add(i)))
            .collect();
        let sides: Vec<Option<CameraFacing>> = cameras.iter().map(|c| c.side).collect();
        let Some(chosen) = geometry::choose_camera(&sides, facing, index) else {
            ACameraManager_deleteCameraIdList(id_list);
            ACameraManager_delete(manager);
            return 0;
        };
        let camera = &cameras[chosen];
        let camera_id: *const c_char = *(*id_list).cameraIds.add(chosen);
        let front = camera.side == Some(CameraFacing::Front);
        let display = display_rotation().unwrap_or(0);
        // The request is for the upright picture, the sizes are the sensor's.
        let quarters = geometry::upright_quarters(camera.sensor, display, front);
        let (width, height) = geometry::capture_size(
            &camera.sizes,
            azul_core::image_turn::turned_size(width, height, quarters),
        );
        crate::plog_info!(
            "[camera] camera {chosen} of {n} ({:?} asked, {:?} found), {width}x{height}, sensor at {} degrees, screen at {display}",
            facing,
            camera.side,
            camera.sensor
        );

        let mut dev_cb = ACameraDevice_StateCallbacks {
            context: ptr::null_mut(),
            onDisconnected: None,
            onError: None,
        };
        let mut device: *mut ACameraDevice = ptr::null_mut();
        ACameraManager_openCamera(manager, camera_id, &mut dev_cb, &mut device);
        ACameraManager_deleteCameraIdList(id_list);
        if device.is_null() {
            ACameraManager_delete(manager);
            return 0;
        }

        let mut reader: *mut AImageReader = ptr::null_mut();
        AImageReader_new(
            width as i32,
            height as i32,
            AIMAGE_FORMAT_YUV_420_888,
            2,
            &mut reader,
        );
        if reader.is_null() {
            ACameraDevice_close(device);
            ACameraManager_delete(manager);
            return 0;
        }
        let mut window = ptr::null_mut();
        AImageReader_getWindow(reader, &mut window);

        let mut request: *mut ACaptureRequest = ptr::null_mut();
        ACameraDevice_createCaptureRequest(
            device,
            ACameraDevice_request_template::TEMPLATE_PREVIEW,
            &mut request,
        );
        let mut target: *mut ACameraOutputTarget = ptr::null_mut();
        ACameraOutputTarget_create(window, &mut target);
        ACaptureRequest_addTarget(request, target);

        let mut container: *mut ACaptureSessionOutputContainer = ptr::null_mut();
        ACaptureSessionOutputContainer_create(&mut container);
        let mut output: *mut ACaptureSessionOutput = ptr::null_mut();
        ACaptureSessionOutput_create(window, &mut output);
        ACaptureSessionOutputContainer_add(container, output);

        let sess_cb = ACameraCaptureSession_stateCallbacks {
            context: ptr::null_mut(),
            onClosed: None,
            onReady: None,
            onActive: None,
        };
        let mut session: *mut ACameraCaptureSession = ptr::null_mut();
        ACameraDevice_createCaptureSession(device, container, &sess_cb, &mut session);
        if session.is_null() {
            ACameraDevice_close(device);
            AImageReader_delete(reader);
            ACameraManager_delete(manager);
            return 0;
        }
        ACameraCaptureSession_setRepeatingRequest(
            session,
            ptr::null_mut(),
            1,
            &mut request,
            ptr::null_mut(),
        );

        Box::into_raw(Box::new(AndroidCam {
            manager,
            device,
            session,
            reader,
            request,
            target,
            container,
            output,
            sensor: camera.sensor,
            front,
            display,
            display_asked: std::time::Instant::now(),
            lying: Vec::new(),
        })) as u64
    }
}

/// Acquires the latest image and converts `YUV_420_888` to RGBA into `out`.
/// Returns `Frame` on success, `Idle` when no frame is ready yet, or `Ended` on a broken image.
pub fn read(handle: u64, out: &mut Vec<u8>) -> azul_layout::widgets::capture_common::CaptureRead {
    use azul_layout::widgets::capture_common::CaptureRead;
    if handle <= NOT_OPENED {
        return CaptureRead::Ended;
    }
    let cam = match unsafe { (handle as *mut AndroidCam).as_mut() } {
        Some(c) => c,
        None => return CaptureRead::Ended,
    };
    unsafe {
        let mut image: *mut AImage = ptr::null_mut();
        AImageReader_acquireLatestImage(cam.reader, &mut image);
        if image.is_null() {
            // Not ready: yield briefly so the worker does not spin.
            std::thread::sleep(std::time::Duration::from_millis(5));
            return CaptureRead::Idle;
        }
        // The system may have rounded the size that was asked for: the image names its own.
        let (mut w, mut h) = (0i32, 0i32);
        AImage_getWidth(image, &mut w);
        AImage_getHeight(image, &mut h);
        let plane = |index: i32| -> Option<YuvPlane<'_>> {
            let mut data: *mut u8 = ptr::null_mut();
            let (mut len, mut row, mut sample) = (0i32, 0i32, 1i32);
            AImage_getPlaneData(image, index, &mut data, &mut len);
            AImage_getPlaneRowStride(image, index, &mut row);
            AImage_getPlanePixelStride(image, index, &mut sample);
            if data.is_null() {
                return None;
            }
            Some(YuvPlane {
                bytes: std::slice::from_raw_parts(data, usize::try_from(len).ok()?),
                row: usize::try_from(row).ok()?,
                sample: usize::try_from(sample).ok()?,
            })
        };
        let (w, h) = (u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0));
        let read = match (plane(0), plane(1), plane(2)) {
            (Some(y), Some(u), Some(v)) if w > 0 && h > 0 => {
                geometry::yuv_to_rgba([y, u, v], w as usize, h as usize, &mut cam.lying)
            }
            _ => false,
        };
        AImage_delete(image);
        if !read {
            return CaptureRead::Ended;
        }
        // The phone may have been turned since the last frame.
        if cam.display_asked.elapsed() >= DISPLAY_ASK_EVERY {
            cam.display_asked = std::time::Instant::now();
            cam.display = display_rotation().unwrap_or(cam.display);
        }
        let quarters = geometry::upright_quarters(cam.sensor, cam.display, cam.front);
        if quarters == 0 {
            std::mem::swap(out, &mut cam.lying);
        } else {
            *out = azul_core::image_turn::turned(
                &azul_core::image_scale::SrcImage {
                    bytes: &cam.lying,
                    format: azul_core::resources::RawImageFormat::RGBA8,
                    width: w,
                    height: h,
                },
                quarters,
                false,
            );
        }
        let (width, height) = azul_core::image_turn::turned_size(w, h, quarters);
        CaptureRead::Frame { width, height }
    }
}

/// Stop + free everything (drops the boxed `AndroidCam`).
pub fn close(handle: u64) {
    if handle <= NOT_OPENED {
        return;
    }
    let cam = unsafe { Box::from_raw(handle as *mut AndroidCam) };
    unsafe {
        if !cam.session.is_null() {
            ACameraCaptureSession_close(cam.session);
        }
        if !cam.device.is_null() {
            ACameraDevice_close(cam.device);
        }
        if !cam.reader.is_null() {
            AImageReader_delete(cam.reader);
        }
        if !cam.manager.is_null() {
            ACameraManager_delete(cam.manager);
        }
        // After the session (it holds them): the request, its target and the session's output container were never freed.
        if !cam.request.is_null() {
            ACaptureRequest_free(cam.request);
        }
        if !cam.target.is_null() {
            ACameraOutputTarget_free(cam.target);
        }
        if !cam.container.is_null() {
            ACaptureSessionOutputContainer_free(cam.container);
        }
        if !cam.output.is_null() {
            ACaptureSessionOutput_free(cam.output);
        }
    }
}
