//! The panic hooks of this library, set once and in their order: the report in the log and the dialog, the crash
//! record of the telemetry above it, and room for the wall around the decoders of strangers' files
//! (`azlin_contain`) on top.
//!
//! The wall's hook has to be the last one: after a decoder stopped on a damaged file, `std` keeps the lock of the
//! hook, and setting another one would wait for ever. So nobody sets a hook at the moment its report is switched
//! on. All of them are set before the first file of a stranger can be read, and each looks at its own switch when
//! a panic comes ([`Report`], the tier of the telemetry).
//!
//! [`stand`] is called where an app is made and where a program opens its first drive with the Sync SDK. A
//! program without a window has no app; there a damaged file ended it.

#[cfg(feature = "logging")]
use core::sync::atomic::{AtomicU8, Ordering};

/// Who gets to see the report of a panic.
#[cfg(feature = "logging")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Report {
    /// No app asked for one: the hook from before this library's speaks, `std`'s own if there was none.
    NotAsked,
    /// The log alone: nobody sits in front of this run, and a dialog would hang it.
    LogOnly,
    /// The log, and the dialog where the app wants one.
    LogAndDialog,
}

/// What the app asked for, as a number of [`Report`]. One for the process, as the hook is.
#[cfg(feature = "logging")]
static ASKED: AtomicU8 = AtomicU8::new(0);

#[cfg(feature = "logging")]
impl Report {
    /// The app asks for a report of every panic from now on.
    pub(super) fn ask(unattended: bool) {
        let asked = if unattended { Self::LogOnly } else { Self::LogAndDialog };
        ASKED.store(asked as u8, Ordering::SeqCst);
    }

    /// What was asked for so far.
    pub(super) fn asked() -> Self {
        let asked = ASKED.load(Ordering::SeqCst);
        [Self::LogOnly, Self::LogAndDialog]
            .into_iter()
            .find(|report| *report as u8 == asked)
            .unwrap_or(Self::NotAsked)
    }
}

/// Sets the hooks, the first time it is called.
pub(crate) fn stand() {
    static SET: std::sync::Once = std::sync::Once::new();
    // `take_hook` panics on a thread that is panicking.
    if std::thread::panicking() {
        return;
    }
    SET.call_once(|| {
        #[cfg(feature = "logging")]
        super::logging::set_up_panic_hooks();
        #[cfg(feature = "telemetry")]
        azul_layout::telemetry::install_panic_hook(start_crash_reporter);
        // On a phone the app and the engine share one `std`, and with it the wall, whatever features the engine has.
        #[cfg(any(feature = "storage", target_os = "android", target_os = "ios"))]
        azlin_contain::engine_hooks_are_set();
    });
}

/// Starts this program once more, as the crash reporter for the dump in the file `dump`. It is a window of its own: it goes on when the
/// app that crashed is gone, and it ends when the person closes it.
#[cfg(feature = "telemetry")]
pub(super) fn start_crash_reporter(dump: &std::path::Path) -> bool {
    let started = std::env::current_exe().and_then(|exe| {
        std::process::Command::new(exe)
            .env(azul_layout::telemetry::CRASH_DUMP_ENV, dump)
            .stdin(std::process::Stdio::null())
            .spawn()
    });
    if let Err(why) = &started {
        eprintln!("[azul] the crash reporter did not start: {why}");
    }
    started.is_ok()
}

#[cfg(all(test, feature = "logging"))]
#[path = "panic_hooks_test.rs"]
mod panic_hooks_test;
