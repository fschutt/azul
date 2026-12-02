//! Cross-thread run-loop wakeup for app-level event sources (system tray, notifications, global hotkeys).
//!
//! Unlike window events, these sources use app-wide channels (D-Bus, X11 hotkey display connection,
//! macOS `NSStatusItem` / UserNotifications / Carbon, Windows hidden/message-only windows).
//!
//! - [`wait_fds`]: exposes Linux `poll(2)` fds (wake fd, shared D-Bus session bus, hotkey fd).
//! - [`wake`]: thread-safe wakeup that signals the wake fd on Linux or posts an `NSEvent` on macOS.
//! - [`must_not_park`]: checks for buffered D-Bus/X11 work or queued loop-thread mailboxes before parking.
//! - [`service_sources`]: acknowledges wakes, drains D-Bus, and polls hotkeys before collector dispatch.

use core::sync::atomic::{AtomicBool, Ordering};

/// Set by [`wake`], cleared by [`service_sources`]. The flag, not the
/// descriptor, is the source of truth: a descriptor can be drained by one
/// `poll(2)` round while the work it announced is taken by the next.
static PENDING: AtomicBool = AtomicBool::new(false);

/// Wakes the event-loop thread from any thread.
///
/// Call after enqueueing work into its mailbox so the loop processes it on the wakeup turn.
pub fn wake() {
    // SeqCst with `LOOP_AWAKE` (see `loop_may_park`): a wake and a loop going
    // to park always see each other.
    PENDING.store(true, Ordering::SeqCst);
    #[cfg(az_x11)]
    {
        let fd = wake_fd();
        if fd >= 0 {
            crate::desktop::shell2::linux::timer::signal_wake_fd(fd);
        }
    }
    // Only post an NSEvent while parked; posting on every active animation frame would
    // keep the event drain loop spinning indefinitely.
    #[cfg(target_os = "macos")]
    if !LOOP_AWAKE.load(Ordering::SeqCst) {
        #[cfg(test)]
        WAKE_EVENTS_POSTED.fetch_add(1, Ordering::SeqCst);
        macos::post_wake_event();
    }
}

/// Whether the macOS event loop runs: from its [`loop_awake`] to the
/// [`loop_may_park`] before it blocks. `false` for a loop that never says
/// (`NSApplication.run()`), whose wakes keep posting the event.
static LOOP_AWAKE: AtomicBool = AtomicBool::new(false);

/// How many wake-up events [`wake`] posted: the tests' work counter.
#[cfg(all(test, target_os = "macos"))]
static WAKE_EVENTS_POSTED: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The macOS event loop runs: it comes around again by itself, so a
/// [`wake`] needs no event to reach it.
pub fn loop_awake() {
    LOOP_AWAKE.store(true, Ordering::SeqCst);
}

/// The macOS event loop returned: a later loop that does not say it runs
/// gets its wakes as events again.
pub fn loop_stopped() {
    LOOP_AWAKE.store(false, Ordering::SeqCst);
}

/// Marks the macOS event loop as about to block in `runMode:beforeDate:`, enabling wakeup events.
///
/// Returns `false` and restores `LOOP_AWAKE` if pending work arrived (via `SeqCst` ordering with `PENDING`).
#[must_use]
pub fn loop_may_park() -> bool {
    LOOP_AWAKE.store(false, Ordering::SeqCst);
    if must_not_park() {
        LOOP_AWAKE.store(true, Ordering::SeqCst);
        return false;
    }
    true
}

/// Has a [`wake`] arrived that no iteration has served yet?
#[must_use]
pub fn is_pending() -> bool {
    PENDING.load(Ordering::SeqCst)
}

/// Clear the flag and report whether it was set. The collector calls this
/// through [`service_sources`]; exposed for the tests.
#[must_use]
pub fn take_pending() -> bool {
    PENDING.swap(false, Ordering::AcqRel)
}

/// Drains app-level sources on the event-loop thread before mailbox collection: clears the wake,
/// dispatches the shared D-Bus session connection (tray, notifications, GNOME menu), and polls hotkeys.
pub fn service_sources() {
    #[cfg(az_x11)]
    {
        let fd = wake_fd();
        if fd >= 0 {
            crate::desktop::shell2::linux::timer::drain_fd(fd);
        }
    }
    let _ = take_pending();
    #[cfg(az_x11)]
    dbus_watch::drain_all();
    if let Some(app) = crate::desktop::global_hotkey::app() {
        app.poll_backend();
    }
}

/// Returns `true` when pending work exists that [`wait_fds`] will not signal: an unserviced [`wake`],
/// libdbus-buffered messages, Xlib-buffered hotkey events, or mailboxes filled on the loop thread.
#[must_use]
pub fn must_not_park() -> bool {
    if is_pending() {
        return true;
    }
    #[cfg(az_x11)]
    if dbus_watch::any_undispatched() {
        return true;
    }
    if crate::desktop::global_hotkey::has_buffered_input() {
        return true;
    }
    // The App's mailboxes (the run loop is process-wide: it reads the App's services from
    // `process_app`).
    crate::desktop::process_app::services().is_some_and(|services| {
        services.tray.has_queued_tray_events()
            || services.notifications.has_queued_requests()
            || services.notifications.has_queued_events()
    })
}

/// Returns Linux `poll(2)` descriptors (wake fd, D-Bus connections, hotkey connection) whose
/// readability wakes the loop for [`service_sources`] to drain.
#[cfg(az_x11)]
#[must_use]
pub fn wait_fds() -> Vec<i32> {
    let mut fds: Vec<i32> = Vec::with_capacity(3);
    let fd = wake_fd();
    if fd >= 0 {
        fds.push(fd);
    }
    for fd in dbus_watch::fds() {
        if !fds.contains(&fd) {
            fds.push(fd);
        }
    }
    for fd in crate::desktop::global_hotkey::wake_fds() {
        if !fds.contains(&fd) {
            fds.push(fd);
        }
    }
    fds
}

/// Registers the shared D-Bus session `conn` in the wait set (idempotent; retains its own ref
/// so window teardown in the GNOME menu exporter cannot leave a dangling fd).
#[cfg(az_x11)]
pub fn watch_dbus_connection(
    lib: &std::sync::Arc<crate::desktop::shell2::linux::dbus::DBusLib>,
    conn: *mut crate::desktop::shell2::linux::dbus::DBusConnection,
) {
    dbus_watch::watch(lib, conn);
}

/// Returns the lazily created wake descriptor (eventfd on Linux, kqueue `EVFILT_USER` on macOS X11), or `-1`.
#[cfg(az_x11)]
fn wake_fd() -> i32 {
    static WAKE_FD: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    *WAKE_FD.get_or_init(crate::desktop::shell2::linux::timer::new_wake_fd)
}

/// The watched D-Bus connections. In practice exactly one: the process's
/// shared session connection.
#[cfg(az_x11)]
mod dbus_watch {
    use std::sync::{Arc, Mutex, PoisonError};

    use crate::desktop::shell2::linux::dbus::{self, DBusConnection, DBusLib};

    struct Watched {
        lib: Arc<DBusLib>,
        /// A `*mut DBusConnection` we hold a reference on, as `usize` so the
        /// static is `Send`. Only the event-loop thread uses it.
        conn: usize,
    }

    static WATCHED: Mutex<Vec<Watched>> = Mutex::new(Vec::new());

    fn with<R>(f: impl FnOnce(&mut Vec<Watched>) -> R) -> R {
        let mut guard = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }

    pub(super) fn watch(lib: &Arc<DBusLib>, conn: *mut DBusConnection) {
        if conn.is_null() {
            return;
        }
        with(|watched| {
            if watched.iter().any(|w| w.conn == conn as usize) {
                return;
            }
            // Our own reference, never released: see `watch_dbus_connection`.
            let held = unsafe { (lib.dbus_connection_ref)(conn) };
            if held.is_null() {
                return;
            }
            watched.push(Watched {
                lib: lib.clone(),
                conn: held as usize,
            });
        });
    }

    pub(super) fn fds() -> Vec<i32> {
        with(|watched| {
            watched
                .iter()
                .filter_map(|w| unsafe { dbus::connection_fd(&w.lib, w.conn as *mut DBusConnection) })
                .collect()
        })
    }

    /// Drains every watched D-Bus connection, dropping closed ones so `poll(2)` does not spin on `POLLHUP`.
    pub(super) fn drain_all() {
        // Handlers run inside the dispatch and may reach `watch` (a tray
        // created from a callback), so the lock is not held across it.
        let snapshot: Vec<(Arc<DBusLib>, usize)> =
            with(|watched| watched.iter().map(|w| (w.lib.clone(), w.conn)).collect());
        let mut closed: Vec<usize> = Vec::new();
        for (lib, conn) in snapshot {
            if !unsafe { dbus::drain_connection(&lib, conn as *mut DBusConnection) } {
                closed.push(conn);
            }
        }
        if !closed.is_empty() {
            crate::plog_warn!(
                "[loop-waker] the D-Bus session connection closed; the tray and notifications \
                 no longer hear from the desktop"
            );
            with(|watched| watched.retain(|w| !closed.contains(&w.conn)));
        }
    }

    pub(super) fn any_undispatched() -> bool {
        with(|watched| {
            watched.iter().any(|w| unsafe {
                dbus::has_undispatched_messages(&w.lib, w.conn as *mut DBusConnection)
            })
        })
    }
}

/// Posts an application-defined `NSEvent` on macOS to unblock `runMode:beforeDate:` / `nextEventMatchingMask:`.
#[cfg(target_os = "macos")]
mod macos {
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject},
    };
    use objc2_foundation::NSPoint;

    /// `NSEventTypeApplicationDefined`.
    const NS_EVENT_TYPE_APPLICATION_DEFINED: usize = 15;

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {
        /// Global `NSApp` pointer (null until `+[NSApplication sharedApplication]` runs on the main thread).
        /// Read directly instead of calling `sharedApplication`, which must not create the app off the main thread.
        #[allow(non_upper_case_globals)]
        static NSApp: *mut AnyObject;
    }

    /// `postEvent:atStart:` may be sent from any thread.
    pub(super) fn post_wake_event() {
        let app: *mut AnyObject = unsafe { NSApp };
        if app.is_null() {
            return;
        }
        let Some(event_cls) = AnyClass::get(c"NSEvent") else {
            return;
        };
        let event: *mut AnyObject = unsafe {
            msg_send![
                event_cls,
                otherEventWithType: NS_EVENT_TYPE_APPLICATION_DEFINED,
                location: NSPoint::new(0.0, 0.0),
                modifierFlags: 0usize,
                timestamp: 0.0f64,
                windowNumber: 0isize,
                context: core::ptr::null_mut::<AnyObject>(),
                subtype: 0i16,
                data1: 0isize,
                data2: 0isize
            ]
        };
        if event.is_null() {
            return;
        }
        let _: () = unsafe { msg_send![app, postEvent: event, atStart: false] };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The flag is process-wide; the tests that touch it take turns.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        SERIAL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn a_wake_from_another_thread_is_seen_once_by_the_loop() {
        let _serial = serial();
        let _ = take_pending();
        std::thread::spawn(wake).join().expect("the waking thread ran");
        assert!(is_pending(), "the wake is visible to the loop thread");
        assert!(must_not_park(), "a pending wake forbids parking");
        assert!(take_pending(), "the loop takes it");
        assert!(!take_pending(), "exactly once");
    }

    /// Verifies [`wake`] only posts an `NSEvent` when parked, avoiding infinite event-drain spinning during animations.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_wake_posts_a_wake_up_event_only_to_a_parked_loop() {
        let _serial = serial();
        let posted = || WAKE_EVENTS_POSTED.load(Ordering::SeqCst);
        let _ = take_pending();
        loop_awake();
        let before = posted();
        std::thread::spawn(wake).join().expect("the waking thread ran");
        assert_eq!(posted(), before, "a wake while the loop runs posts no wake-up event");
        assert!(
            !loop_may_park(),
            "the wake is still owed: the loop must not park over it"
        );
        assert!(take_pending(), "the loop takes the wake on its next turn");
        assert!(loop_may_park(), "with nothing owed the loop parks");
        std::thread::spawn(wake).join().expect("the waking thread ran");
        assert_eq!(posted(), before + 1, "a wake while the loop is parked posts one");
        // Leave it as a loop that never announced itself: parked.
        let _ = take_pending();
        let _ = loop_may_park();
    }

    #[test]
    fn service_sources_acknowledges_the_wake() {
        let _serial = serial();
        wake();
        service_sources();
        assert!(!is_pending(), "one iteration served the wake");
    }

    /// The descriptor half, where it exists: a wake makes the wake
    /// descriptor readable for `poll(2)`, and serving it clears it again - a
    /// descriptor left readable would spin every idle loop.
    #[cfg(az_x11)]
    #[test]
    fn a_wake_makes_the_wake_descriptor_readable_until_served() {
        let _serial = serial();
        service_sources();
        let fd = wake_fd();
        assert!(fd >= 0, "the wake descriptor exists");
        assert!(wait_fds().contains(&fd), "it is in the loops' wait set");
        let readable = |fd: i32| {
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            unsafe { libc::poll(&mut p, 1, 0) > 0 && p.revents & libc::POLLIN != 0 }
        };
        assert!(!readable(fd), "an idle loop parks");
        std::thread::spawn(wake).join().expect("the waking thread ran");
        assert!(readable(fd), "a wake from another thread ends the park");
        service_sources();
        assert!(!readable(fd), "serving the wake re-arms the park");
    }
}
