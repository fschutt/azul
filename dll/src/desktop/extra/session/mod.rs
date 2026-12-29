//! Platform session state observer (screen lock/unlock, sleep/wake), forwarding events into
//! `azul_layout::managers::device_events::SessionLog` for delivery as `SessionChange` at window roots.
//!
//! - macOS: `NSWorkspace` sleep/wake/screen/session notifications and `com.apple.screenIsLocked` / `Unlocked`.
//! - Windows: `WM_POWERBROADCAST` and `WM_WTSSESSION_CHANGE` (registered once via `windows::register_window`).
//! - Linux: logind `PrepareForSleep`, the session's `Lock` / `Unlock` signals and its `LockedHint`.
//!
//! The phones report their background through `desktop::lifecycle::background`. What no platform
//! announces, the clocks tell (`SessionLog::look_at_the_clocks`).

use azul_core::events::SessionChange;
use azul_layout::managers::device_events::SessionLog;

/// Start the platform's observers, once per process. They report into `log`, the app's: every
/// window of the app reads it for itself.
pub fn ensure_started(log: &SessionLog) {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    #[cfg(target_os = "macos")]
    apple::start(log);
    #[cfg(target_os = "linux")]
    linux::start(log);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = log;
}

/// Report `change` and wake the event loop, which tells the app: nothing else may move in a window
/// behind a lock screen.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn report(log: &SessionLog, change: SessionChange) {
    log.push(change);
    crate::desktop::loop_waker::wake();
}

#[cfg(target_os = "macos")]
mod apple {
    use azul_core::events::SessionChange;
    use azul_layout::managers::{device_events::SessionLog, suspend::SuspendCause};
    use block2::RcBlock;
    use objc2::{
        define_class, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject},
        sel, AllocAnyThread, DefinedClass,
    };
    use objc2_foundation::{NSObject, NSObjectProtocol, NSString};

    define_class!(
        /// Hears the lock screen. An object with a selector, not a block: only that call takes a
        /// suspension behaviour, and `AppKit` holds the distributed notifications of an app that is
        /// not the active one back until it is again - a lock behind another app's window was
        /// heard after the unlock.
        #[unsafe(super(NSObject))]
        #[name = "AzulLockScreenObserver"]
        #[ivars = SessionLog]
        struct LockScreenObserver;

        unsafe impl NSObjectProtocol for LockScreenObserver {}

        impl LockScreenObserver {
            #[unsafe(method(screenIsLocked:))]
            fn screen_is_locked(&self, _note: *mut AnyObject) {
                super::report(self.ivars(), SessionChange::Locked);
            }

            #[unsafe(method(screenIsUnlocked:))]
            fn screen_is_unlocked(&self, _note: *mut AnyObject) {
                super::report(self.ivars(), SessionChange::Unlocked);
            }
        }
    );

    impl LockScreenObserver {
        fn create(log: &SessionLog) -> Retained<Self> {
            let this = Self::alloc().set_ivars(log.clone());
            // SAFETY: `init` of `NSObject`.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// `NSNotificationSuspensionBehaviorDeliverImmediately`.
    const DELIVER_IMMEDIATELY: usize = 4;

    pub(super) fn start(log: &SessionLog) {
        // SAFETY: AppKit's notification names are process-lifetime constants,
        // and the observers below live as long as the process.
        unsafe {
            let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
            let workspace_center = workspace.notificationCenter();
            let center: *const AnyObject =
                (&*workspace_center as *const objc2_foundation::NSNotificationCenter).cast();
            for (name, change) in [
                (
                    objc2_app_kit::NSWorkspaceWillSleepNotification,
                    SessionChange::WillSleep,
                ),
                (
                    objc2_app_kit::NSWorkspaceDidWakeNotification,
                    SessionChange::Woke,
                ),
                // Fast user switching: the session is switched away from and back.
                (
                    objc2_app_kit::NSWorkspaceSessionDidResignActiveNotification,
                    SessionChange::Locked,
                ),
                (
                    objc2_app_kit::NSWorkspaceSessionDidBecomeActiveNotification,
                    SessionChange::Unlocked,
                ),
            ] {
                let log = log.clone();
                observe(center, name, move || super::report(&log, change));
            }
            for (name, off) in [
                (objc2_app_kit::NSWorkspaceScreensDidSleepNotification, true),
                (objc2_app_kit::NSWorkspaceScreensDidWakeNotification, false),
            ] {
                let log = log.clone();
                observe(center, name, move || {
                    log.suspend(SuspendCause::ScreensOff, off);
                    crate::desktop::loop_waker::wake();
                });
            }
            let Some(distributed) = std::ffi::CString::new("NSDistributedNotificationCenter")
                .ok()
                .as_deref()
                .and_then(AnyClass::get)
            else {
                return;
            };
            let distributed: *mut AnyObject = msg_send![distributed, defaultCenter];
            if distributed.is_null() {
                return;
            }
            let locked = NSString::from_str("com.apple.screenIsLocked");
            let unlocked = NSString::from_str("com.apple.screenIsUnlocked");
            let observer = LockScreenObserver::create(log);
            for (name, selector) in [
                (&*locked, sel!(screenIsLocked:)),
                (&*unlocked, sel!(screenIsUnlocked:)),
            ] {
                let nil: *mut AnyObject = core::ptr::null_mut();
                let _: () = msg_send![
                    distributed,
                    addObserver: &*observer,
                    selector: selector,
                    name: name,
                    object: nil,
                    suspensionBehavior: DELIVER_IMMEDIATELY
                ];
            }
            // The center does not keep its observers: this one stays for the process.
            core::mem::forget(observer);
        }
    }

    /// Run `tell` on every `name` notification of `center`.
    ///
    /// # Safety
    /// `center` is a live notification center or null.
    unsafe fn observe(center: *const AnyObject, name: &NSString, tell: impl Fn() + 'static) {
        if center.is_null() {
            return;
        }
        let handler = RcBlock::new(move |_note: *mut AnyObject| tell());
        let nil: *mut AnyObject = core::ptr::null_mut();
        let _: *mut AnyObject = unsafe {
            msg_send![
                center,
                addObserverForName: name,
                object: nil,
                queue: nil,
                usingBlock: &*handler
            ]
        };
        // The center keeps a copy of the block; this one stays for the process.
        core::mem::forget(handler);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use azul_core::events::SessionChange;
    use azul_layout::managers::device_events::SessionLog;

    /// logind on the system bus.
    const LOGIND: &str = "org.freedesktop.login1";
    /// logind's manager: `PrepareForSleep`.
    const MANAGER: (&str, &str) = ("/org/freedesktop/login1", "org.freedesktop.login1.Manager");
    /// The caller's own session under logind's fixed name. Calls and properties work on it, signals
    /// do not: they come from the session's own path ([`own_session`]).
    const SESSION_AUTO: &str = "/org/freedesktop/login1/session/auto";
    /// A session: `Lock`, `Unlock`, `LockedHint`.
    const SESSION: &str = "org.freedesktop.login1.Session";

    pub(super) fn start(log: &SessionLog) {
        // `PrepareForSleep(true)` before the machine sleeps, `(false)` after it woke.
        spawn("PrepareForSleep", log, |conn, log| {
            let proxy = zbus::blocking::Proxy::new(conn, LOGIND, MANAGER.0, MANAGER.1)?;
            for message in proxy.receive_signal("PrepareForSleep")? {
                if let Ok(going) = message.body().deserialize::<bool>() {
                    super::report(
                        log,
                        if going {
                            SessionChange::WillSleep
                        } else {
                            SessionChange::Woke
                        },
                    );
                }
            }
            Ok(())
        });
        for (signal, change) in [
            ("Lock", SessionChange::Locked),
            ("Unlock", SessionChange::Unlocked),
        ] {
            spawn(signal, log, move |conn, log| {
                let path = own_session(conn)?;
                let proxy = zbus::blocking::Proxy::new(conn, LOGIND, path, SESSION)?;
                for _ in proxy.receive_signal(signal)? {
                    super::report(log, change);
                }
                Ok(())
            });
        }
        // `Lock` asks a lock screen to come up; what the lock screen did, however it was asked, is
        // the hint it sets on the session (GNOME, KDE and swaylock's kind do).
        spawn("LockedHint", log, |conn, log| {
            let path = own_session(conn)?;
            let proxy = zbus::blocking::Proxy::new(conn, LOGIND, path, SESSION)?;
            let mut was = proxy.get_property::<bool>("LockedHint").unwrap_or(false);
            for changed in proxy.receive_property_changed::<bool>("LockedHint") {
                let Ok(is) = changed.get() else {
                    continue;
                };
                if is != was {
                    was = is;
                    super::report(
                        log,
                        if is {
                            SessionChange::Locked
                        } else {
                            SessionChange::Unlocked
                        },
                    );
                }
            }
            Ok(())
        });
    }

    /// The object path of the caller's session, from the id the fixed name answers with.
    fn own_session(
        conn: &zbus::blocking::Connection,
    ) -> zbus::Result<zbus::zvariant::OwnedObjectPath> {
        let id: String =
            zbus::blocking::Proxy::new(conn, LOGIND, SESSION_AUTO, SESSION)?.get_property("Id")?;
        zbus::blocking::Proxy::new(conn, LOGIND, MANAGER.0, MANAGER.1)?.call("GetSession", &(id,))
    }

    /// Watch one signal on a thread of its own (the iterators block). A system without logind has
    /// nothing to say: the thread ends.
    fn spawn(
        name: &'static str,
        log: &SessionLog,
        watch: impl FnOnce(&zbus::blocking::Connection, &SessionLog) -> zbus::Result<()>
            + Send
            + 'static,
    ) {
        let log = log.clone();
        let _ = std::thread::Builder::new()
            .name(format!("azul-session-{name}"))
            .spawn(move || {
                let ended = zbus::blocking::Connection::system().and_then(|conn| watch(&conn, &log));
                if let Err(why) = ended {
                    crate::plog_debug!("[session] {name}: {why}");
                }
            });
    }
}

/// The window procedure's half (the messages arrive at each top-level window).
#[cfg(target_os = "windows")]
pub mod windows {
    use azul_core::events::SessionChange;

    /// `WM_POWERBROADCAST`.
    pub const WM_POWERBROADCAST: u32 = 0x0218;
    /// `WM_WTSSESSION_CHANGE`.
    pub const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
    const PBT_APMSUSPEND: usize = 0x0004;
    const PBT_APMRESUMESUSPEND: usize = 0x0007;
    const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
    const WTS_SESSION_LOCK: usize = 0x0007;
    const WTS_SESSION_UNLOCK: usize = 0x0008;
    /// `NOTIFY_FOR_THIS_SESSION`.
    const NOTIFY_FOR_THIS_SESSION: u32 = 0;

    /// Ask for `WM_WTSSESSION_CHANGE` at `hwnd` (`WTSRegisterSessionNotification`,
    /// loaded from wtsapi32 at run time).
    pub fn register_window(hwnd: isize) {
        type Register = unsafe extern "system" fn(isize, u32) -> i32;
        static WTSAPI: std::sync::OnceLock<Option<Register>> = std::sync::OnceLock::new();
        let register = WTSAPI.get_or_init(|| unsafe {
            let lib = crate::desktop::system_library("wtsapi32.dll").ok()?;
            let f: Register = *lib.get(b"WTSRegisterSessionNotification\0").ok()?;
            // The function stays valid while the library is loaded: for the process.
            core::mem::forget(lib);
            Some(f)
        });
        if let Some(register) = register {
            // SAFETY: a live window handle.
            let _ = unsafe { register(hwnd, NOTIFY_FOR_THIS_SESSION) };
        }
    }

    /// The session change a power or session message reports, if any.
    #[must_use]
    pub const fn change_of(msg: u32, wparam: usize) -> Option<SessionChange> {
        match (msg, wparam) {
            (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some(SessionChange::WillSleep),
            (WM_POWERBROADCAST, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) => {
                Some(SessionChange::Woke)
            }
            (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some(SessionChange::Locked),
            (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => Some(SessionChange::Unlocked),
            _ => None,
        }
    }

    /// Report the change `msg` stands for into the app's `log`.
    pub fn handle(msg: u32, wparam: usize, log: &azul_layout::managers::device_events::SessionLog) {
        if let Some(change) = change_of(msg, wparam) {
            log.push(change);
        }
    }

    #[cfg(test)]
    mod tests {
        use azul_core::events::SessionChange;

        use super::*;

        #[test]
        fn the_power_and_session_messages_name_their_change() {
            assert_eq!(change_of(WM_POWERBROADCAST, 0x4), Some(SessionChange::WillSleep));
            assert_eq!(change_of(WM_POWERBROADCAST, 0x12), Some(SessionChange::Woke));
            assert_eq!(change_of(WM_WTSSESSION_CHANGE, 0x7), Some(SessionChange::Locked));
            assert_eq!(change_of(WM_WTSSESSION_CHANGE, 0x8), Some(SessionChange::Unlocked));
            assert_eq!(change_of(WM_POWERBROADCAST, 0xA), None, "a power status change");
        }
    }
}
