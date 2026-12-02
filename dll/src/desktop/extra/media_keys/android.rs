//! Android media session backend (`android.media.session.MediaSession` via JNI).
//!
//! Calls into `scripts/android/AzulMediaSession.java`, which owns `MediaSession`, `MediaMetadata`,
//! and `PlaybackState` builders (Java-only APIs with no NDK equivalent). A single `MediaSession`
//! handles both transport button callbacks and metadata publishing.
//!
//! Incoming transport keys use Android's `KEYCODE_MEDIA_*` constants (mapped in `mod.rs`);
//! outgoing playback states pass `MediaPlaybackState` discriminants checked by unit tests.

use azul_core::media_session::{MediaControlKind, MediaControlRequest, NowPlayingInfo};
use azul_css::AzString;
#[cfg(feature = "jni")]
use azul_layout::managers::media_keys::MediaKeyQueues;

use super::media_keycode_to_key;

/// The App's media queues, for the JNI entry points below: they carry no context, so they read
/// them where `App::run` put them (`process_app`).
#[cfg(feature = "jni")]
fn queues() -> Option<MediaKeyQueues> {
    crate::desktop::process_app::services().map(|services| services.media_keys)
}

/// A transport button arrived from the session's callback.
#[cfg(feature = "jni")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_media_AzulMediaSession_nativeOnMediaButton(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    keycode: i32,
) {
    if let Some(key) = media_keycode_to_key(keycode) {
        // Parked, not handled here: this runs on Android's media-button
        // thread and the engine's key pass belongs to the main one. Same
        // channel MPRIS, `MPRemoteCommandCenter` and SMTC use.
        if let Some(queues) = queues() {
            queues.push_media_key(key);
            // A loop parked with no surface (the app is in the background, a headset button is the point of a media session)
            // would not see it until something else woke it.
            crate::desktop::shell2::android::wake_event_loop();
        }
    }
}

/// System UI seek-bar scrub (`onSeekTo` in milliseconds); queued for the main event loop.
#[cfg(feature = "jni")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_media_AzulMediaSession_nativeOnMediaSeek(
    _env: *mut core::ffi::c_void,
    _class: *mut core::ffi::c_void,
    position_ms: i64,
) {
    if let Some(queues) = queues() {
        queues.push_media_control(MediaControlRequest {
            kind: MediaControlKind::SeekAbsolute,
            position_us: position_ms.saturating_mul(1000),
            uri: AzString::from_const_str(""),
            track_id: AzString::from_const_str(""),
            volume: 0.0,
        });
        crate::desktop::shell2::android::wake_event_loop();
    }
}

/// Claim the media session. Idempotent and quiet.
#[cfg(feature = "jni")]
pub fn start() {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    with_helper(|env, activity, class| {
        env.call_static_method(
            class,
            "start",
            "(Landroid/app/Activity;)V",
            &[jni::objects::JValue::Object(activity)],
        )
        .map(|_| ())
    });
}

/// Publish what the app is playing.
#[cfg(feature = "jni")]
pub fn publish(info: &NowPlayingInfo) {
    use jni::objects::JValue;

    with_helper(|env, activity, class| {
        let _ = activity;
        let title = env.new_string(info.title.as_str())?;
        let artist = env.new_string(info.artist.as_str())?;
        let album = env.new_string(info.album.as_str())?;
        let art = env.new_string(info.artwork_url.as_str())?;
        env.call_static_method(
            class,
            "publish",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;JJI)V",
            &[
                JValue::Object(&title),
                JValue::Object(&artist),
                JValue::Object(&album),
                JValue::Object(&art),
                // Android uses milliseconds natively, matching `NowPlayingInfo`.
                JValue::Long(i64::try_from(info.duration_ms).unwrap_or(i64::MAX)),
                JValue::Long(i64::try_from(info.position_ms).unwrap_or(i64::MAX)),
                // The azul-side discriminant, pinned by
                // `the_playback_state_discriminants_are_the_jni_wire_codes`.
                JValue::Int(info.state as i32),
            ],
        )
        .map(|_| ())
    });
}

/// Attaches to the JVM, resolves `AzulMediaSession` via the activity's class loader (system
/// loader cannot see APK classes on native threads), and runs `f`.
#[cfg(feature = "jni")]
fn with_helper<F>(f: F)
where
    F: for<'a> FnOnce(
        &mut jni::JNIEnv<'a>,
        &jni::objects::JObject<'a>,
        &jni::objects::JClass<'a>,
    ) -> Result<(), jni::errors::Error>,
{
    let vm_ptr = crate::desktop::shell2::android::java_vm_ptr();
    let activity_ptr = crate::desktop::shell2::android::activity_ptr();
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return;
    }
    let result = (|| -> Result<(), String> {
        let vm = unsafe { jni::JavaVM::from_raw(vm_ptr as *mut jni::sys::JavaVM) }
            .map_err(|e| format!("JavaVM::from_raw: {e:?}"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|e| format!("attach_current_thread: {e:?}"))?;
        // Released when this helper returns: this thread never returns to Java (see `LocalFrame`).
        let _frame = crate::desktop::extra::LocalFrame::push(&env, crate::desktop::extra::LocalFrame::DEFAULT_CAPACITY);
        let activity =
            unsafe { jni::objects::JObject::from_raw(activity_ptr as jni::sys::jobject) };
        let class = crate::desktop::extra::find_app_class(
            &mut env,
            &activity,
            "com/azul/media/AzulMediaSession",
        )
        .ok_or_else(|| "AzulMediaSession not in this APK".to_string())?;
        f(&mut env, &activity, &class).map_err(|e| {
            // A pending exception left unhandled aborts the process at the
            // next JNI boundary, which would surface far from here.
            let _ = env.exception_clear();
            format!("AzulMediaSession: {e:?}")
        })
    })();
    if let Err(e) = result {
        crate::plog_info!("[media-session] {}", e);
    }
}

/// Without `jni` there is no Java side to call.
#[cfg(not(feature = "jni"))]
pub fn start() {}

/// Without `jni` there is no Java side to call.
#[cfg(not(feature = "jni"))]
pub fn publish(_info: &NowPlayingInfo) {}

/// Requests or abandons Android media audio focus; delayed grants and subsequent changes arrive
/// via `nativeOnAudioFocusChange`.
#[cfg(feature = "jni")]
pub fn set_system_audio_takeover(active: bool) -> Option<bool> {
    let mut answer: Option<bool> = Some(false);
    with_helper(|env, activity, class| {
        if active {
            let granted = env
                .call_static_method(
                    class,
                    "requestAudioFocus",
                    "(Landroid/app/Activity;)I",
                    &[jni::objects::JValue::Object(activity)],
                )?
                .i()?;
            // 1 = granted now, 2 = delayed (the listener will say), else refused.
            answer = match granted {
                1 => Some(true),
                2 => None,
                _ => Some(false),
            };
        } else {
            env.call_static_method(class, "abandonAudioFocus", "()V", &[])?;
            answer = Some(true);
        }
        Ok(())
    });
    answer
}

#[cfg(not(feature = "jni"))]
pub fn set_system_audio_takeover(_active: bool) -> Option<bool> {
    Some(false)
}

/// Tracks whether focus loss occurred since the last grant so `AUDIOFOCUS_GAIN` maps to resume.
static FOCUS_LOST_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Handles `OnAudioFocusChangeListener.onAudioFocusChange` (`GAIN` = 1, `LOSS` = -1,
/// `LOSS_TRANSIENT` = -2, `LOSS_TRANSIENT_CAN_DUCK` = -3).
#[cfg(feature = "jni")]
#[no_mangle]
pub unsafe extern "system" fn Java_com_azul_media_AzulMediaSession_nativeOnAudioFocusChange(
    _env: *mut jni::sys::JNIEnv,
    _class: jni::sys::jclass,
    focus_change: jni::sys::jint,
) {
    use std::sync::atomic::Ordering;

    use azul_core::media_session::SystemAudioChange;

    let change = match focus_change {
        1 => {
            if FOCUS_LOST_SEEN.swap(false, Ordering::Relaxed) {
                SystemAudioChange::Resumed
            } else {
                SystemAudioChange::Granted
            }
        }
        -1 => {
            FOCUS_LOST_SEEN.store(false, Ordering::Relaxed);
            SystemAudioChange::Lost
        }
        -2 => {
            FOCUS_LOST_SEEN.store(true, Ordering::Relaxed);
            SystemAudioChange::Interrupted
        }
        -3 => {
            FOCUS_LOST_SEEN.store(true, Ordering::Relaxed);
            SystemAudioChange::Ducked
        }
        _ => return,
    };
    if let Some(queues) = queues() {
        queues.push_system_audio_change(change);
    }
}
