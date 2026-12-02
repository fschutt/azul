//! Platform readiness checks before starting iroh network I/O.
//!
//! On Android, iroh's DNS and interface discovery call `ndk-context`, which aborts in release
//! builds if invoked before `android_main` registers the activity via `shell2::android::activity_ptr`.

/// What the engine asks of the platform.
pub(super) trait Platform {
    /// Whether the Android context (the JavaVM and the activity) exists. Always true off Android.
    fn android_context_ready(&self) -> bool;
}

/// The platform this process runs on.
pub(super) struct OsPlatform;

impl Platform for OsPlatform {
    #[cfg(all(target_os = "android", feature = "android-activity"))]
    fn android_context_ready(&self) -> bool {
        !crate::desktop::shell2::android::activity_ptr().is_null()
    }

    // Non-Android targets (and Android without NativeActivity glue) require no pre-bind context check.
    #[cfg(not(all(target_os = "android", feature = "android-activity")))]
    fn android_context_ready(&self) -> bool {
        true
    }
}

/// The error of a bind that came before the Android context existed.
pub(super) const CONTEXT_NOT_READY: &str = "the Android context is not ready: IrohEndpoint::bind was \
    called before the app has a window (from the library's constructor, or from main); call it after \
    the window exists, from a callback such as the first layout callback or a button press";

/// `Ok` when the engine may start I/O, the diagnostic when it may not.
pub(super) fn require_context(platform: &dyn Platform) -> Result<(), String> {
    if platform.android_context_ready() {
        Ok(())
    } else {
        Err(CONTEXT_NOT_READY.to_string())
    }
}

#[cfg(test)]
#[path = "platform_test.rs"]
mod tests;
