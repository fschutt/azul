//! Java UI-thread JNI entry points for the Android shell.
//!
//! UI callbacks (`InputConnection`, insets, gestures, selection toolbar, TalkBack)
//! arrive on the Android UI thread and never mutate `AndroidWindow` directly; they
//! enqueue events onto [`UiQueues`], read published mirrors, and wake the event loop.
//! The [`UiBridge`] pointer cookie passed to Java is intentionally leaked for the
//! process lifetime so late callbacks after `android_main` exits see a closed bridge.

use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc, Mutex,
};

use super::accessibility::AndroidAccessibilityAdapter;
use crate::desktop::shell2::android_core::{
    ime::pack_rect,
    ime_edit::ImeEdit,
    keys::{typed_text, Key},
    ui_bridge::{RawGesture, UiEvent, UiQueues},
};

/// UI-thread-safe state (`Send + Sync` via locks and atomics; contains no window handle).
pub struct UiBridge {
    /// The events and the IME mirror.
    pub queues: UiQueues,
    /// TalkBack's view of the layout: a snapshot behind a lock, and the actions it queued.
    pub accessibility: AndroidAccessibilityAdapter,
    /// Wakes the loop, which blocks without a timeout while the activity has no surface.
    waker: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Default for UiBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for UiBridge {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UiBridge")
            .field("queues", &self.queues)
            .finish_non_exhaustive()
    }
}

impl UiBridge {
    /// Creates an open bridge with empty queues and no waker.
    #[must_use]
    pub fn new() -> Self {
        Self {
            queues: UiQueues::new(),
            accessibility: AndroidAccessibilityAdapter::new(),
            waker: Mutex::new(None),
        }
    }

    /// The loop's waker, made by `android_main`.
    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut slot) = self.waker.lock() {
            *slot = Some(Box::new(waker));
        }
    }

    /// Wake the loop from any thread: a callback queued work for it.
    pub fn wake(&self) {
        if let Ok(slot) = self.waker.lock() {
            if let Some(waker) = slot.as_ref() {
                waker();
            }
        }
    }

    /// Queue an event and wake the loop.
    pub fn push(&self, event: UiEvent) {
        self.queues.push(event);
        self.wake();
    }
}

/// The address of the published [`UiBridge`], 0 before `android_main` published it.
static ANDROID_UI_BRIDGE: AtomicI64 = AtomicI64::new(0);

/// Publish `bridge` for the Java side (`AzulActivity.nativeGetWindowPointer`) and every thread that
/// wakes the loop. The `Arc` is leaked: the cookie never dangles.
pub(super) fn publish(bridge: &Arc<UiBridge>) {
    let cookie = Arc::into_raw(Arc::clone(bridge)) as i64;
    ANDROID_UI_BRIDGE.store(cookie, Ordering::SeqCst);
}

/// The bridge behind a cookie Java passed back, or `None` for 0.
///
/// SAFETY: a non-zero cookie is an address [`publish`] leaked, valid for the life of the process.
pub(super) unsafe fn from_cookie<'a>(cookie: i64) -> Option<&'a UiBridge> {
    if cookie == 0 {
        return None;
    }
    Some(&*(cookie as *const UiBridge))
}

/// The published bridge, if any.
pub(super) fn published() -> Option<&'static UiBridge> {
    // SAFETY: see `from_cookie`.
    unsafe { from_cookie(ANDROID_UI_BRIDGE.load(Ordering::SeqCst)) }
}

/// Wake the event loop from any thread (a JNI callback that queued work for it). A no-op before
/// `android_main` ran and after it ended.
pub fn wake_event_loop() {
    if let Some(bridge) = published() {
        bridge.wake();
    }
}

/// The cookie as Java sees it (what `AzulActivity.nativeGetWindowPointer` returns, and what the loop
/// hands to the Java side when it starts something that calls back, the selection toolbar).
pub(super) fn cookie() -> i64 {
    ANDROID_UI_BRIDGE.load(Ordering::SeqCst)
}

// AzulActivity

/// `AzulActivity.nativeGetWindowPointer()`: the cookie of the bridge, 0 until `android_main` has
/// published it (the Java side asks again).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_app_AzulActivity_nativeGetWindowPointer(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
) -> i64 {
    cookie()
}

/// `AzulActivity.nativeOnUiModeChanged(cookie, night)`: the device's night mode, azul's own encoding
/// (0 undefined, 1 light, 2 dark). Queued: the loop thread applies it (`drain_pending_theme`).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_app_AzulActivity_nativeOnUiModeChanged(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    night_mode: i32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.queues.set_theme(night_mode);
        bridge.wake();
    }
}

/// `AzulActivity.nativeOnTrimMemory(cookie, level)`: forwards `Activity.onTrimMemory` levels (which `NativeActivity` omits except `onLowMemory`).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_app_AzulActivity_nativeOnTrimMemory(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    level: i32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::TrimMemory(level));
    }
}

/// `AzulActivity.nativeOnScreenOff()`: the screen went off while the activity is stopped. A file picker that covers the app keeps
/// the person signed in only as long as the screen is on. The log has its own lock, so nothing is queued for the loop, which
/// stands still off the screen: the length counts from this moment.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_app_AzulActivity_nativeOnScreenOff(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
) {
    if let Some(services) = crate::desktop::process_app::services() {
        services.session.screen_went_off();
    }
    wake_event_loop();
}

/// `AzulActivity.nativeOnBack(cookie)`: the system's Back key or gesture. NativeActivity forwards no Back
/// press to native code, and the system's own answer (leave) must not be given before the app has had its
/// say, so the activity forwards it here and the LOOP decides ([`UiEvent::Back`]): the app's callbacks, a
/// popup, a pushed view, and last the shell leaves (`leave_for_back`).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_app_AzulActivity_nativeOnBack(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::Back);
    }
}

// NativeGestureBridge: positions arrive in physical pixels (View coordinates); the loop converts.

fn gesture(native_ptr: i64, gesture: RawGesture) {
    // SAFETY: see `from_cookie`.
    if let Some(bridge) = unsafe { from_cookie(native_ptr) } {
        bridge.push(UiEvent::Gesture(gesture));
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gesture_NativeGestureBridge_nativeOnDoubleTap(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
) {
    gesture(native_ptr, RawGesture::DoubleTap);
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gesture_NativeGestureBridge_nativeOnLongPress(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    x: f32,
    y: f32,
    duration_ms: i64,
) {
    gesture(native_ptr, RawGesture::LongPress { x, y, duration_ms });
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gesture_NativeGestureBridge_nativeOnSwipe(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    direction: i32,
) {
    gesture(native_ptr, RawGesture::Swipe { direction });
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gesture_NativeGestureBridge_nativeOnPinch(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    scale: f32,
    center_x: f32,
    center_y: f32,
    initial_distance: f32,
    current_distance: f32,
    duration_ms: i64,
    began: u8,
    ended: u8,
) {
    gesture(
        native_ptr,
        RawGesture::Pinch {
            scale,
            center_x,
            center_y,
            initial_distance,
            current_distance,
            duration_ms,
            began: began != 0,
            ended: ended != 0,
        },
    );
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_gesture_NativeGestureBridge_nativeOnRotation(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    angle_radians: f32,
    center_x: f32,
    center_y: f32,
    duration_ms: i64,
) {
    gesture(
        native_ptr,
        RawGesture::Rotation {
            angle: angle_radians,
            center_x,
            center_y,
            duration_ms,
        },
    );
}

// NativeTextBridge: forwards edits from Java's `BaseInputConnection`
// (NativeActivity does not deliver IME composition as KeyEvents).

/// Read a Java `String` argument.
unsafe fn jstring_to_string(env: *mut jni::sys::JNIEnv, s: jni::sys::jstring) -> String {
    if s.is_null() {
        return String::new();
    }
    let Ok(mut env) = jni::JNIEnv::from_raw(env) else {
        return String::new();
    };
    match env.get_string(&jni::objects::JString::from_raw(s)) {
        Ok(js) => js.into(),
        Err(_) => String::new(),
    }
}

/// Build a Java string, or null.
unsafe fn new_jstring(env: *mut jni::sys::JNIEnv, s: &str) -> jni::sys::jstring {
    let null = core::ptr::null_mut();
    let Ok(mut env) = jni::JNIEnv::from_raw(env) else {
        return null;
    };
    match env.new_string(s) {
        Ok(v) => v.into_raw(),
        Err(_) => null,
    }
}

/// The focused field as the IME starts on it: `[field, hints, selection start, end, composition start, end]`, the hints
/// `purpose | (multiline << 8)`, the offsets in UTF-16 units, -1 for no composition. Null when the array cannot be made.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeGetState(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
) -> jni::sys::jintArray {
    let mirror = from_cookie(native_ptr).map(|b| b.queues.read_mirror()).unwrap_or_default();
    let at = mirror.units();
    let state = [mirror.field, mirror.hints, at.start, at.end, at.composing_start, at.composing_end];
    let Ok(env) = jni::JNIEnv::from_raw(env) else {
        return core::ptr::null_mut();
    };
    env.new_int_array(6)
        .and_then(|array| env.set_int_array_region(&array, 0, &state).map(|()| array.into_raw()))
        .unwrap_or(core::ptr::null_mut())
}

/// `InputConnection.getTextBeforeCursor`: returns up to `n` UTF-16 units before the caret from the published mirror.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeGetTextBeforeCursor(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
    n: i32,
) -> jni::sys::jstring {
    let text = from_cookie(native_ptr).map_or_else(String::new, |b| b.queues.read_mirror().text_before_cursor(n));
    new_jstring(env, &text)
}

/// `InputConnection.getTextAfterCursor`: up to `n` UTF-16 units after the caret.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeGetTextAfterCursor(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
    n: i32,
) -> jni::sys::jstring {
    let text = from_cookie(native_ptr).map_or_else(String::new, |b| b.queues.read_mirror().text_after_cursor(n));
    new_jstring(env, &text)
}

/// `InputConnection.getSelectedText`: returns `null` when unselected (an empty string signals an empty selection to the IME).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeGetSelectedText(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
) -> jni::sys::jstring {
    match from_cookie(native_ptr).and_then(|b| b.queues.read_mirror().selected_text()) {
        Some(s) => new_jstring(env, &s),
        None => core::ptr::null_mut(),
    }
}

/// Returns selection bounds in physical pixels packed into a `jlong` (`android_core::ime::pack_rect`), or `0` if unselected.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeGetSelectionRect(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
) -> i64 {
    from_cookie(native_ptr).map_or(0, |b| pack_rect(b.queues.read_mirror().selection_rect))
}

/// A selection action chosen from the floating toolbar: 0 cut, 1 copy, 2 paste, 3 select all.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeSelectionAction(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
    action: i32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::SelectionAction(action));
    }
}

/// The soft keyboard's text (`commitText`), and Enter as the action of a field.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeCommitText(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
    field: i32,
    text: jni::sys::jstring,
) {
    push_edit(native_ptr, field, ImeEdit::Commit(jstring_to_string(env, text)));
}

/// `InputConnection.setComposingText`. `cursor` is Android's own convention: `> 0` counts from the end of the composing text,
/// `<= 0` from its start.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeSetComposingText(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
    field: i32,
    text: jni::sys::jstring,
    cursor: i32,
) {
    push_edit(native_ptr, field, ImeEdit::Compose { text: jstring_to_string(env, text), cursor });
}

/// An edit without a text, two numbers with it: 0 `finishComposingText`, 1 `setComposingRegion`, 2 `setSelection`,
/// 3 `deleteSurroundingText`, 4 `deleteSurroundingTextInCodePoints`, 5 Enter, 6 Backspace.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeEdit(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    field: i32,
    what: i32,
    a: i32,
    b: i32,
) {
    let edit = match what {
        0 => ImeEdit::Finish,
        1 => ImeEdit::Region { start: a, end: b },
        2 => ImeEdit::Select { start: a, end: b },
        3 | 4 => ImeEdit::Delete { before: a, after: b, code_points: what == 4 },
        5 => ImeEdit::Enter,
        6 => ImeEdit::Backspace,
        _ => return,
    };
    push_edit(native_ptr, field, edit);
}

unsafe fn push_edit(native_ptr: i64, field: i32, edit: ImeEdit) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::Ime { field, edit });
    }
}

/// `View.onApplyWindowInsets`: queues system bar, display cutout, and IME insets in physical pixels (latest wins for IME animations).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeOnWindowInsets(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    top_px: i32,
    bottom_px: i32,
    left_px: i32,
    right_px: i32,
    ime_px: i32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::Insets {
            top: top_px,
            bottom: bottom_px,
            left: left_px,
            right: right_px,
            ime: ime_px,
        });
    }
}

/// Queues window display features (cutouts, rounded corners, system bars, fingerprint sensor) in physical pixels (`NativeTextBridge.featuresArray`).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeOnDisplayFeatures(
    env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    native_ptr: i64,
    flat: jni::sys::jintArray,
) {
    let Some(bridge) = from_cookie(native_ptr) else {
        return;
    };
    if env.is_null() || flat.is_null() {
        return;
    }
    let Ok(env) = jni::JNIEnv::from_raw(env) else {
        return;
    };
    let array = jni::objects::JIntArray::from_raw(flat);
    let Ok(len) = env.get_array_length(&array) else {
        return;
    };
    let mut values = vec![0_i32; usize::try_from(len).unwrap_or(0)];
    if env.get_int_array_region(&array, 0, &mut values).is_err() {
        return;
    }
    bridge.push(UiEvent::DisplayFeatures(values));
}

/// `AzulInputView.onPointerCaptureChange`: the framework's answer to a capture request, and the notice
/// that one was taken away.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeOnPointerCaptureChanged(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    has_capture: i32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::PointerCapture(has_capture != 0));
    }
}

/// `AzulInputView.onCapturedPointerEvent` deltas: the loop sums them.
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeOnRawMotion(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    device_id: i32,
    dx: f32,
    dy: f32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        bridge.push(UiEvent::RawMotion {
            dx,
            dy,
            device: device_id,
        });
    }
}

/// `AzulActivity.dispatchKeyEvent`: what a key of a hardware keyboard types, as committed text (`android_core::keys`).
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_text_NativeTextBridge_nativeOnKeyText(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    native_ptr: i64,
    character: i32,
    without_alt: i32,
    modifiers: i32,
    accent: i32,
    composed: i32,
    down: i32,
) {
    if let Some(bridge) = from_cookie(native_ptr) {
        let key = Key {
            down: down != 0,
            character,
            without_alt,
            modifiers,
            accent,
            composed,
        };
        if let Some(text) = typed_text(key) {
            bridge.push(UiEvent::Commit(text));
        }
    }
}
