//! The end of `azproxy serve`: the service manager sends TERM, and what is in memory only (the last minute of the numbers) is written
//! before the program ends.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

/// How long the program may take to end by itself. Then it ends whatever it does: a look at a drive that does not answer must not hold up a
/// restart.
const MOST_SECONDS: u64 = 5;

/// The flag that ends [`crate::serve::serve`] when TERM, INT or HUP comes. Called before any other thread is started, because the signals
/// are kept away from all threads but one.
#[must_use]
pub fn stop_on_signal() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    azrun::sys::block_shutdown_signals();
    azrun::sys::leave_ignored_hangup();
    let started = thread::Builder::new().name("azproxy-signal".to_string()).spawn(move || {
        let _ = azrun::sys::wait_shutdown_signal();
        flag.store(true, Ordering::SeqCst);
        thread::sleep(Duration::from_secs(MOST_SECONDS));
        azrun::sys::say_ended();
        std::process::exit(0);
    });
    // Without the thread nobody would take the signal, and the program could only be killed.
    if started.is_err() {
        std::process::exit(71);
    }
    stop
}
