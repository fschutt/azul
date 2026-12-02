//! Process-wide [`AppServices`] slot for OS callbacks and global run-loop collectors that receive
//! no explicit context pointer (`UNUserNotificationCenter`, AppKit tray, D-Bus, MPRIS, Win32
//! message windows, `app_events`, `loop_waker`, and hotkey pumps).
//!
//! One `App` runs per process; [`register`] replaces any prior services from an earlier run.

use std::sync::RwLock;

use azul_layout::managers::app_services::AppServices;

/// The App that runs in this process. OS-forced: see the module docs.
static SERVICES: RwLock<Option<AppServices>> = RwLock::new(None);

/// Make `services` the App's of this process: what the platform callbacks and the run loops'
/// collectors reach. `App::run` calls it before any window or run loop exists, so the tap that
/// launched the app finds it.
pub fn register(services: &AppServices) {
    *SERVICES
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(services.clone());
}

/// The App's services, if an App runs in this process.
#[must_use]
pub fn services() -> Option<AppServices> {
    SERVICES
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}
