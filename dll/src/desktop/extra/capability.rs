//! PlatformCapability probes — "can I use this platform feature here, and which backend
//! serves it?" (Phase 2, item c).
//!
//! Every device subsystem (camera / microphone / audio / udp / sensors /
//! gamepad / geolocation / keyring / biometric / video) can be *probed*
//! up-front for a typed [`PlatformCapability`] instead of attempting an operation and
//! getting an ambiguous `0` / null / `None`. The probes are **non-destructive
//! and never panic** — a desktop with no motion sensor returns
//! `available = false` with a reason, it does not crash (the contract the bug
//! reports asked for). Exposed to C as `AzCapability_camera()` etc.
//!
//! `available` answers "is this feature usable on this target?" Where device
//! presence is cheaply + safely checkable (e.g. `/dev/video*` on Linux) it is
//! reflected; where it is only knowable by initialising hardware (which could be
//! slow or, for gamepads, hit the gilrs/libudev issue C5) the probe reports the
//! backend as present and notes in `reason` that the device is confirmed at
//! open/poll. Pair with the actual open() for ground truth — the self-test does.

use azul_css::AzString;

/// Result of a capability probe: whether the feature is usable on this
/// target/device, the backend that serves it, and a human-readable reason when
/// it is not (or a note about when device presence is confirmed).
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct PlatformCapability {
    /// Whether the feature is usable on this target (see the module note on how
    /// device-presence is determined per subsystem).
    pub available: bool,
    /// The backend that serves this feature here (e.g. `"v4l2 (libv4l2)"`,
    /// `"AVFoundation"`, `"std::net::UdpSocket"`), or `"none"` if unsupported.
    pub backend: AzString,
    /// Empty when available; otherwise why not (or a note like "device confirmed
    /// at open()").
    pub reason: AzString,
}

/// [`PlatformCapability::scheduled_notifications`] on `os`
/// (`std::env::consts::OS`), given what
/// [`PlatformCapability::notifications`] answered there.
///
/// The backends that keep a delivery time themselves are the ones
/// `desktop::notifications`' `Backend::schedules_itself` names:
/// UNUserNotificationCenter (macOS, iOS) and a WinRT toast (Windows - not the
/// `Shell_NotifyIconW` balloon it falls back to). Everywhere else (the
/// freedesktop server, the Flatpak portal, Android until its alarm receiver
/// exists) the notification service holds the notification and posts it when
/// due, which works only while the process runs. Without notifications there
/// is no scheduling either, for the same reason.
fn scheduling_of(os: &str, notifications: PlatformCapability) -> PlatformCapability {
    if !notifications.available {
        return notifications;
    }
    let schedules = match os {
        "macos" | "ios" => true,
        "windows" => notifications.backend.as_str().starts_with("WinRT toast"),
        _ => false,
    };
    if schedules {
        return notifications;
    }
    PlatformCapability {
        available: false,
        reason: AzString::from(format!(
            "{} cannot schedule a notification: one with a delivery time is held by the app and \
             shown when it is due, only while the app runs",
            notifications.backend.as_str()
        )),
        backend: notifications.backend,
    }
}

#[inline]
fn cap(available: bool, backend: &'static str, reason: &'static str) -> PlatformCapability {
    PlatformCapability {
        available,
        backend: AzString::from_const_str(backend),
        reason: AzString::from_const_str(reason),
    }
}

impl PlatformCapability {
    /// Checks whether WebTransport networking is available (in-process QUIC natively, browser WebTransport API on web).
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `webtransport` (for example `PlatformCapability::webtransport(...)`).
    pub fn webtransport() -> PlatformCapability {
        cap(true, "native (in-process QUIC)", "")
    }

    /// Checks whether peer-to-peer QUIC networking (`IrohEndpoint`) is available in this build.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `iroh` (for example `PlatformCapability::iroh(...)`).
    pub fn iroh() -> PlatformCapability {
        if cfg!(az_iroh_engine) {
            cap(true, "iroh (QUIC, ring)", "")
        } else {
            cap(
                false,
                "none",
                "no iroh engine in this build: IrohEndpoint::bind reports an Error event",
            )
        }
    }

    /// Checks whether background threads (`Thread::create`) are supported on the current platform.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `thread` (for example `PlatformCapability::thread(...)`).
    pub fn thread() -> PlatformCapability {
        cap(true, "std::thread", "")
    }

    /// Checks whether file system access (`FilePath`) is available (native OS file system or browser origin-private storage on web).
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `file_system` (for example `PlatformCapability::file_system(...)`).
    pub fn file_system() -> PlatformCapability {
        cap(true, "std::fs", "")
    }

    /// Checks whether system dialogs (`FileDialog`, `ColorPickerDialog`, `MsgBox`) are available.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `dialogs` (for example `PlatformCapability::dialogs(...)`).
    pub fn dialogs() -> PlatformCapability {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            cap(
                true,
                "OS document picker",
                "file pickers only: color picker and message boxes resolve as cancelled",
            )
        } else {
            cap(true, "tfd", "")
        }
    }

    /// Checks whether the HTTP client (`HttpRequestConfig`) is available on the current target.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `http` (for example `PlatformCapability::http(...)`).
    pub fn http() -> PlatformCapability {
        if cfg!(feature = "http") {
            cap(true, "ureq + rustls", "")
        } else {
            cap(
                false,
                "none",
                "built without the `http` feature: every request resolves with HttpError::Other",
            )
        }
    }

    /// Checks whether opening additional windows (`CallbackInfo::create_window`) is supported (desktop only; single-window targets treat it as a no-op).
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `multi_window` (for example `PlatformCapability::multi_window(...)`).
    pub fn multi_window() -> PlatformCapability {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            cap(false, "none", "one window per app on mobile")
        } else {
            cap(true, "native windows", "")
        }
    }

    /// Checks raw SQL access availability. Always returns unavailable because `Db` exposes a key/value and index API rather than raw SQL.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `sql` (for example `PlatformCapability::sql(...)`).
    pub fn sql() -> PlatformCapability {
        if cfg!(az_db_engine) {
            cap(
                false,
                "turso (internal)",
                "raw SQL is not part of the API; use Db::get / set / iterate / query_index",
            )
        } else {
            cap(false, "none", "built without the `db-sqlite` feature")
        }
    }

    /// Checks whether database backup sync (`DbConfig::with_backup_sync_url`) is available (requires HTTP client support).
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `sync` (for example `PlatformCapability::sync(...)`).
    pub fn sync() -> PlatformCapability {
        if cfg!(all(feature = "http", az_db_engine)) {
            cap(true, "oplog over ureq", "")
        } else if cfg!(az_db_engine) {
            cap(
                false,
                "none",
                "built without the `http` feature: the local store works, sync stays Queued",
            )
        } else {
            cap(false, "none", "built without the `db-sqlite` feature")
        }
    }

    /// Checks whether camera capture is available and reports the active backend.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `camera` (for example `PlatformCapability::camera(...)`).
    pub fn camera() -> PlatformCapability {
        if cfg!(target_os = "linux") {
            let have = (0..8).any(|i| std::path::Path::new(&format!("/dev/video{}", i)).exists());
            if have {
                cap(true, "v4l2 (libv4l2)", "")
            } else {
                cap(false, "v4l2 (libv4l2)", "no /dev/video* device node")
            }
        } else if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
            // An iPhone Simulator has no camera: the probe says so instead of "available" (a Mac with a camera or an
            // iPhone answers as before; the permission is still asked at open(), never here).
            #[cfg(all(target_os = "ios", feature = "objc2-av-foundation"))]
            if !super::camera::avf_auth::has_capture_device(true) {
                return cap(false, "AVFoundation", "no camera on this device (an iOS Simulator has none)");
            }
            cap(true, "AVFoundation", "device presence confirmed at open()")
        } else if cfg!(target_os = "windows") {
            cap(
                true,
                "Media Foundation (nokhwa)",
                "device presence confirmed at open()",
            )
        } else if cfg!(target_os = "android") {
            cap(true, "Camera2 (NDK)", "needs runtime CAMERA permission")
        } else {
            cap(false, "none", "no camera backend on this target")
        }
    }

    /// Checks whether screen capture is available and reports the active backend.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `screen_capture` (for example `PlatformCapability::screen_capture(...)`).
    pub fn screen_capture() -> PlatformCapability {
        if cfg!(target_os = "linux") {
            cap(
                true,
                "xdg-desktop-portal + PipeWire",
                "the portal permission dialog is shown at open()",
            )
        } else if cfg!(target_os = "macos") {
            let have_sck =
                std::path::Path::new("/System/Library/Frameworks/ScreenCaptureKit.framework")
                    .exists();
            if have_sck {
                cap(
                    true,
                    "ScreenCaptureKit",
                    "needs the Screen-Recording TCC grant (System Settings → Privacy & Security)",
                )
            } else {
                cap(
                    false,
                    "ScreenCaptureKit",
                    "needs macOS 12.3+ (framework not present)",
                )
            }
        } else if cfg!(target_os = "windows") {
            cap(false, "DXGI duplication", "not yet implemented (stub)")
        } else if cfg!(any(target_os = "ios", target_os = "android")) {
            cap(
                false,
                "ReplayKit / MediaProjection",
                "not yet implemented (stub)",
            )
        } else {
            cap(false, "none", "no screen-capture backend on this target")
        }
    }

    /// Checks whether microphone input is available and reports the active backend.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `microphone` (for example `PlatformCapability::microphone(...)`).
    pub fn microphone() -> PlatformCapability {
        if cfg!(target_os = "linux") {
            let have = std::path::Path::new("/dev/snd").exists();
            if have {
                cap(true, "ALSA (libasound)", "")
            } else {
                cap(false, "ALSA (libasound)", "no /dev/snd — no audio device")
            }
        } else if cfg!(target_os = "windows") {
            cap(true, "cpal", "default input device confirmed at open()")
        } else if cfg!(target_os = "android") {
            cap(true, "AAudio", "needs runtime RECORD_AUDIO permission")
        } else if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
            cap(true, "AVAudioEngine", "needs NSMicrophoneUsageDescription")
        } else {
            cap(false, "none", "no microphone backend on this target")
        }
    }

    /// Checks whether audio output (`AudioSink`) is available and reports the active backend.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `audio_output` (for example `PlatformCapability::audio_output(...)`).
    pub fn audio_output() -> PlatformCapability {
        if cfg!(target_os = "linux") {
            let have = std::path::Path::new("/dev/snd").exists();
            if have {
                cap(true, "ALSA (libasound)", "")
            } else {
                cap(false, "ALSA (libasound)", "no /dev/snd — no audio device")
            }
        } else if cfg!(target_os = "windows") {
            cap(true, "cpal", "default output device confirmed at open()")
        } else if cfg!(target_os = "android") {
            cap(true, "AAudio", "")
        } else if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
            cap(true, "AVAudioEngine", "")
        } else {
            cap(false, "none", "no audio-output backend on this target")
        }
    }

    /// Checks whether device motion sensors are available and reports the active backend.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `sensors` (for example `PlatformCapability::sensors(...)`).
    pub fn sensors() -> PlatformCapability {
        if cfg!(target_os = "linux") {
            let have = std::fs::read_dir("/sys/bus/iio/devices")
                .map(|mut d| d.next().is_some())
                .unwrap_or(false);
            if have {
                cap(true, "iio (sysfs)", "")
            } else {
                cap(false, "iio (sysfs)", "no iio motion-sensor device present")
            }
        } else if cfg!(target_os = "ios") {
            // A phone has CoreMotion's accelerometer and gyroscope; an iOS Simulator has none (the self-test rows of a
            // Simulator say UNAVAILABLE with this reason, not "no reading after 3 s").
            #[cfg(target_os = "ios")]
            if !super::sensors::apple::has_motion_hardware() {
                return cap(false, "CoreMotion", "no motion hardware (an iOS Simulator has none)");
            }
            cap(true, "CoreMotion", "")
        } else if cfg!(target_os = "android") {
            // AzulSensors.java ships (one listener per kind, started while a node listens for SensorChanged): the
            // probe said "helper pending" and false, and an app that gated its compass on it never started.
            // Which KINDS a phone has is the sensor manager's answer: `get_sensor_reading` is None for the others.
            cap(true, "SensorManager (JNI)", "")
        } else if cfg!(target_os = "macos") {
            // MWA-C-sensors: REAL probe (was hardcoded false, hiding working
            // sensors on IMU-equipped hardware from AzCapability gates).
            #[cfg(target_os = "macos")]
            {
                if super::sensors::apple::has_motion_hardware() {
                    return cap(true, "CoreMotion", "");
                }
                return cap(false, "CoreMotion", "no motion hardware present");
            }
            #[cfg(not(target_os = "macos"))]
            cap(false, "CoreMotion", "unreachable")
        } else if cfg!(target_os = "windows") {
            // MWA-C-sensors: REAL probe via WinRT GetDefault (was hardcoded
            // false).
            #[cfg(target_os = "windows")]
            {
                if super::sensors::windows::has_motion_hardware() {
                    return cap(true, "WinRT Sensors", "");
                }
                return cap(false, "WinRT Sensors", "no motion hardware present");
            }
            #[cfg(not(target_os = "windows"))]
            cap(false, "WinRT Sensors", "unreachable")
        } else {
            cap(false, "none", "no motion-sensor backend on this target")
        }
    }

    /// Checks whether a gamepad input backend is available.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `gamepad` (for example `PlatformCapability::gamepad(...)`).
    pub fn gamepad() -> PlatformCapability {
        if cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows"
        )) {
            cap(
                true,
                "gilrs",
                "a controller is detected when polled (none may be connected)",
            )
        } else if cfg!(target_os = "ios") {
            // MWA-A1 honesty: the GCController backend is an empty stub —
            // reporting supported=true made apps show gamepad UI that could
            // never receive input. Flips back with the real backend.
            cap(false, "GCController", "backend not implemented yet")
        } else if cfg!(target_os = "android") {
            // AzulGamepad.java + extra/gamepad/android.rs ship (InputDevice listener, buttons, sticks, triggers).
            cap(
                true,
                "InputDevice (JNI)",
                "a controller is detected when one is connected (none may be)",
            )
        } else {
            cap(false, "none", "no gamepad backend on this target")
        }
    }

    /// Checks whether geolocation is available on this platform (geoclue D-Bus on Linux,
    /// CoreLocation on macOS/iOS, Windows Location API, and LocationManager on Android).
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `geolocation` (for example `PlatformCapability::geolocation(...)`).
    pub fn geolocation() -> PlatformCapability {
        if cfg!(target_os = "linux") {
            cap(
                true,
                "geoclue (D-Bus)",
                "needs the GeoClue2 service; fix delivered async",
            )
        } else if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
            cap(
                true,
                "CoreLocation",
                "needs location permission; fix delivered async",
            )
        } else if cfg!(target_os = "windows") {
            cap(
                true,
                "Location API (COM)",
                "needs the location consent switch; fix delivered async",
            )
        } else if cfg!(target_os = "android") {
            // AzulGeolocation.java ships: the platform LocationManager (no Play services needed).
            cap(
                true,
                "LocationManager (JNI)",
                "needs location permission; fix delivered async",
            )
        } else {
            cap(false, "none", "no geolocation backend on this target")
        }
    }

    /// Checks whether system-wide hotkeys (`CallbackInfo::register_global_hotkey`) are supported on this platform.
    /// Individual key combinations can still be rejected at registration if already claimed by another application.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `global_hotkeys` (for example `PlatformCapability::global_hotkeys(...)`).
    pub fn global_hotkeys() -> PlatformCapability {
        let probe = crate::desktop::global_hotkey::probe();
        PlatformCapability {
            available: probe.available,
            backend: AzString::from_const_str(probe.backend),
            reason: AzString::from(probe.reason),
        }
    }

    /// Checks whether the OS credential keyring backend is available.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `keyring` (for example `PlatformCapability::keyring(...)`).
    pub fn keyring() -> PlatformCapability {
        if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
            cap(
                true,
                "Keychain",
                "result delivered async via get_keyring_result",
            )
        } else if cfg!(target_os = "linux") {
            cap(
                true,
                "libsecret (Secret Service)",
                "needs a running secret service",
            )
        } else if cfg!(target_os = "windows") {
            cap(true, "Credential Manager", "")
        } else if cfg!(target_os = "android") {
            cap(true, "Keystore", "")
        } else {
            cap(false, "none", "no keyring backend on this target")
        }
    }

    /// Checks whether biometric authentication is available and enrolled on this device.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `biometric` (for example `PlatformCapability::biometric(...)`).
    pub fn biometric() -> PlatformCapability {
        use azul_core::biometric::BiometricKind;
        match super::biometric::probe_availability() {
            BiometricKind::NotAvailable => cap(
                false,
                "platform",
                "no usable biometric sensor (absent/unenrolled)",
            ),
            BiometricKind::Fingerprint => cap(true, "fingerprint", ""),
            BiometricKind::Face => cap(true, "face", ""),
            BiometricKind::Iris => cap(true, "iris", ""),
        }
    }

    /// Checks whether native desktop notifications (`CallbackInfo::post_notification`) are available.
    /// On macOS, requires running from a `.app` bundle with a `CFBundleIdentifier`.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `notifications` (for example `PlatformCapability::notifications(...)`).
    pub fn notifications() -> PlatformCapability {
        crate::desktop::notifications::probe()
    }

    /// Checks whether scheduled notifications (`Notification::deliver_at`) can be queued with the OS for delivery while the app is closed.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `scheduled_notifications` (for example `PlatformCapability::scheduled_notifications(...)`).
    pub fn scheduled_notifications() -> PlatformCapability {
        scheduling_of(std::env::consts::OS, Self::notifications())
    }

    /// Checks whether hardware video codec support is available and reports the active backend.
    ///
    /// # Returns
    ///
    /// A new `PlatformCapability` instance initialized via `video_codec` (for example `PlatformCapability::video_codec(...)`).
    pub fn video_codec() -> PlatformCapability {
        use crate::desktop::extra::video_codec;
        // The engine, proven: on Android a codec of the device is really created and named, so
        // `available` is true only where `VideoDecoder::open` gets one.
        let engine = match video_codec::decode_engine_proven() {
            Ok(engine) => engine,
            Err(why) => {
                return PlatformCapability {
                    available: false,
                    backend: video_codec::VideoEncoder::backend_name(),
                    reason: AzString::from(format!("this build cannot decode H.264: {why}")),
                };
            }
        };
        let p = video_codec::provision::probe_hw_decode();
        let reason = if p.available {
            AzString::from_const_str("")
        } else if p.can_remediate {
            AzString::from(format!(
                "{} — a driver install can enable it (ProvisionPlan::detect)",
                p.detail
            ))
        } else {
            AzString::from(p.detail)
        };
        PlatformCapability {
            available: p.available,
            // The engine names itself: MediaCodec says which codec and whether it is hardware.
            backend: if p.available {
                AzString::from(engine)
            } else {
                AzString::from_const_str(p.backend)
            },
            reason,
        }
    }
}

#[cfg(test)]
mod scheduling_tests {
    use azul_css::AzString;

    use super::{scheduling_of, PlatformCapability};

    fn notifications(available: bool, backend: &str) -> PlatformCapability {
        PlatformCapability {
            available,
            backend: AzString::from(backend.to_string()),
            reason: AzString::from(if available { "" } else { "no server" }.to_string()),
        }
    }

    /// CLOCK9: an alarm app must know whether a scheduled notification fires
    /// while it is closed. UNUserNotificationCenter and a WinRT toast keep
    /// the delivery time themselves; the freedesktop server, the portal,
    /// Android (until its alarm receiver exists) and the Windows balloon
    /// cannot - the process holds the notification and shows it when due,
    /// only while it runs (desktop/notifications/mod.rs).
    #[test]
    fn scheduled_notifications_capability_says_whether_the_backend_can_schedule() {
        let can =
            |os: &str, backend: &str| scheduling_of(os, notifications(true, backend)).available;
        assert!(can("macos", "UNUserNotificationCenter"));
        assert!(can("ios", "UNUserNotificationCenter"));
        assert!(can("windows", "WinRT toast (AppUserModelID azul.app)"));
        assert!(!can("windows", "Shell_NotifyIconW balloon (NIF_INFO)"));
        assert!(!can("linux", "org.freedesktop.Notifications (D-Bus)"));
        assert!(!can(
            "linux",
            "org.freedesktop.portal.Notification (Flatpak)"
        ));
        assert!(!can(
            "android",
            "NotificationManager (AzulNotifications.java)"
        ));

        // Held, not scheduled: the reason says so.
        let held = scheduling_of(
            "linux",
            notifications(true, "org.freedesktop.Notifications (D-Bus)"),
        );
        assert!(held.reason.as_str().contains("while"), "{:?}", held.reason);

        // No notifications at all: no scheduling, for the same reason.
        let none = scheduling_of("macos", notifications(false, "UNUserNotificationCenter"));
        assert!(!none.available);
        assert_eq!(none.reason.as_str(), "no server");
    }
}
