//! `azul_dll::desktop::extra` -- platform integrations outside the layout core.
//!
//! Isolates OS-heavy dependencies (`objc`, `WinRT`, `pipewire`, `libsql`, etc.) from
//! `azul-core`, `azul-css`, and `azul-layout`, re-exporting a flat namespace per subsystem.

/// Audio playback (`AudioSink`) backed by ALSA, WASAPI, AAudio, or AVAudioEngine; closed when no device opens. See `audio/mod.rs`.
pub mod audio;
/// `AVAudioSession` on iOS: the category a sink or a microphone needs, set before its engine is built.
pub mod audio_session;
/// Native OAuth 2.0 sessions (`ASWebAuthenticationSession`, system browser + loopback, Android Custom Tab, or headless mock). See `auth_session/mod.rs`.
pub mod auth_session;
pub mod biometric;
/// Random-access media byte source over local files, HTTP(S) range requests, or memory buffers. See `byte_source.rs`.
pub(crate) mod byte_source;
/// Camera capture backend registration (v4l2 on Linux via rscam); plugs into
/// the capture_common seam. See camera/mod.rs.
pub mod camera;
/// The latest-frame mailbox the macOS capture backends hand frames through
/// (buffer reuse + condvar). Plain std, unit-tested on every host.
pub mod capture_slot;
/// What the platform services read from the environment (typed; the one place that names the
/// variables).
pub mod extra_settings;
/// The files and folders the user owns, wherever the platform keeps them (`CallbackInfo::documents`): Android's storage framework
/// over JNI, the desktop's backend over paths elsewhere. See `documents/mod.rs`.
pub mod documents;
pub mod file_picker;
/// Which program the person is at (`CallbackInfo::get_away_ms`). See `front.rs`.
pub mod front;
/// Gamepad input polled each frame via [`gamepad::poll`] (gilrs on desktop; pending on mobile) into `GamepadManager`.
pub mod gamepad;
pub mod geolocation;
pub mod haptics;
pub mod hid;
/// What the app's own `Info.plist` says (the purpose strings the protected APIs need), so a request
/// that would stop the process is refused with a diagnostic instead.
pub mod info_plist;
/// Peer-to-peer QUIC connections (`IrohEndpoint`) and forwarder selection; requires the `iroh` feature.
pub mod iroh;
pub mod keyring;
/// MVT tile decoding and projection for `MapWidget`; requires the `map-tiles` feature.
pub mod map;
pub mod media_keys;
pub mod natural_scroll;
/// Which window waits for which answer of a Java helper.
#[cfg(any(target_os = "android", test))]
mod open_requests;
/// What the system asks the app to open (a file shared to it, "Open with", a link of a declared scheme): the pump of the app's
/// handler and the platform entry points. See `open_files/mod.rs`.
pub mod open_files;
/// Passkeys (WebAuthn L3): the desktop side of `Passkey::create` / `get` / `cancel` /
/// `capabilities` (the E2E mock, then the platform). See `passkey/mod.rs`.
pub mod passkey;
/// PDF export (`Pdf`); the handle is always compiled, while the `printpdf` backend requires the `pdf` feature.
pub mod pdf;
pub mod permission;
/// Platform-accelerated whole-frame scaler (Accelerate/vImage on macOS)
/// behind the `capture_common::register_frame_resampler` seam.
pub mod resample;
pub mod screencap;
/// The share sheet of the platform (`CallbackInfo::share`): Android's chooser, iOS's activity view, "unsupported" on a
/// desktop. See `share/mod.rs`.
pub mod share;
/// Device sensors and state probes (`sensors::ensure_started` for motion events, plus cached `power`, `battery`, and `network` queries).
pub mod sensors;
/// One engine behind all copies of a handle.
pub(crate) mod shared_handle;
/// Polled desktop state (`DesktopState::query`): foreground app, cursor position, lock state, and display sleep.
pub mod desktop_state;
/// The user's session: the screen locked or unlocked, the machine about to
/// sleep or awake (`SessionChange` events), from the platform's observers.
pub mod session;
/// Platform speech synthesis (AVSpeechSynthesizer, SAPI, speech-dispatcher) and recognition (SFSpeechRecognizer, WinRT); logged only in headless runs. See `speech/mod.rs`.
pub mod speech;
/// Opening a URL where the platform has no opener process (Android starts an activity). See `url_opener.rs`.
pub mod url_opener;
/// SQLite `Db` handle; always exposed for FFI, with `rusqlite` enabled by the `db-sqlite` feature (otherwise `open` returns an invalid handle).
pub mod sqlite;
/// The desktop players of the system-sound routes that need no state: the macOS alert sound and
/// beep, Windows' `MessageBeep` (`azul_core::sound`).
pub mod system_sounds;
/// Hardware/stub video encode and decode selection (`VideoEncoder`, `VideoDecoder`). See `video_codec/mod.rs`.
pub mod video_codec;
/// WebTransport room transport (`WebTransport`) using a loopback stub by default or real QUIC under `webtransport-native`. See `webtransport/mod.rs`.
pub mod webtransport;
/// Per-platform window-to-front activation.
pub mod window_activation;
/// ZIP archives. The `Zip` handle is always present (so it codegen-exposes
/// with no feature-gating); the compressor behind it is opt-in via the `zip`
/// feature. Without it, entries still accumulate but `to_bytes` is empty.
pub mod zip;

/// Non-destructive cross-subsystem capability probes ([`capability::Capability`]).
pub mod capability;

/// Installs every platform backend that `azul-layout` looks for at run time (the microphone, the camera, the screen capture, the frame
/// scaler, the phones' file picker, the map tile fetcher, the video decoder), once per process: each installer is idempotent.
///
/// `App::run` calls it with the App's services, before the first window exists, so a callback of the very first tick (a timer, the
/// window's create callback) finds every backend. The layout pass installs none: it comes after those callbacks, and a request they
/// made before it met no backend. A new installer is named here, or the contract test of `dll/tests/` fails.
pub fn ensure_platform_backends() {
    audio::ensure_mic_backend();
    camera::ensure_camera_backend();
    screencap::ensure_screen_backend();
    resample::ensure_frame_resampler();
    file_picker::ensure_file_picker_backend();
    map::ensure_map_tile_fetcher();
    video_codec::ensure_video_decoder();
}

/// Scoped JNI local-reference frame popped on drop.
///
/// Native threads attached via `AttachCurrentThread` (such as `android_main`) never return
/// to Java, so JNI local references (`JObject`, `JString`, `JClass`) accumulate until explicitly
/// popped. Dropped before the attach guard; copy out owned Rust values instead of returning `JObject`.
#[cfg(all(target_os = "android", feature = "jni"))]
pub struct LocalFrame {
    env: *mut jni::sys::JNIEnv,
    pushed: bool,
}

#[cfg(all(target_os = "android", feature = "jni"))]
impl LocalFrame {
    /// How many references a helper may hold at once (a class loader, a name, a class, a few results).
    pub const DEFAULT_CAPACITY: i32 = 32;

    /// Push a frame of `capacity` references on `env`'s thread. When the VM cannot (out of memory) the
    /// guard is inert and the helper carries on as it did without one.
    #[must_use]
    pub fn push(env: &jni::JNIEnv<'_>, capacity: i32) -> Self {
        // Clear any pending JNI exception on entry because most JNI calls fail or abort while one is active.
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        Self {
            env: env.get_raw(),
            pushed: env.push_local_frame(capacity).is_ok(),
        }
    }
}

#[cfg(all(target_os = "android", feature = "jni"))]
impl Drop for LocalFrame {
    fn drop(&mut self) {
        if !self.pushed {
            return;
        }
        // SAFETY: the pointer is the environment of the thread this guard lives on (a guard is never
        // sent), and the frame it pushed is the innermost one: guards drop in reverse order.
        if let Ok(env) = unsafe { jni::JNIEnv::from_raw(self.env) } {
            // A failed call inside the scope may have left an exception pending: clear it, so it cannot
            // poison the next helper that runs on this thread.
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            let _ = unsafe { env.pop_local_frame(&jni::objects::JObject::null()) };
        }
    }
}

/// Resolves an application Java class from a native-attached thread lacking a Java stack frame.
///
/// `JNIEnv::find_class` falls back to the system class loader when no Java frame is on the stack,
/// missing APK classes (`com/azul/...`). Falls back to `activity.getClassLoader().loadClass(...)`
/// using the dotted binary class name.
#[cfg(all(target_os = "android", feature = "jni"))]
pub fn find_app_class<'local>(
    env: &mut jni::JNIEnv<'local>,
    activity: &jni::objects::JObject,
    slashed_name: &str,
) -> Option<jni::objects::JClass<'local>> {
    // Fast path: on the rare thread that does have an app frame, this works
    // and costs one lookup.
    if let Ok(c) = env.find_class(slashed_name) {
        return Some(c);
    }
    let _ = env.exception_clear();

    let loader = env
        .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .ok()
        .and_then(|v| v.l().ok())?;
    let dotted = slashed_name.replace('/', ".");
    let jname = env.new_string(dotted).ok()?;
    let class = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[jni::objects::JValue::Object(&jname)],
        )
        .ok()
        .and_then(|v| v.l().ok());
    if class.is_none() {
        // loadClass throws ClassNotFoundException for a genuinely absent
        // optional helper; leaving it pending would abort the process on the
        // next JNI call.
        let _ = env.exception_clear();
    }
    class.map(Into::into)
}
