//! Cross-thread process exit coordination.
//!
//! Allows worker threads (such as `AZ_E2E`'s `e2e-result-printer`) to request process exit and
//! wake the UI loop, rather than calling `libc::exit()` directly while UI/worker threads and the
//! debug server are still running atexit-sensitive state. Loops that poll exit requests stop,
//! join worker threads, and exit on the UI thread; backends without request polling exit directly.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

/// A request to end the process with a code, made off the UI thread.
#[derive(Debug, Default)]
pub struct ExitRequest {
    /// The first code asked for (`None`: no request).
    code: Mutex<Option<i32>>,
    /// A run loop that honours requests is running.
    taken_by_loop: AtomicBool,
}

impl ExitRequest {
    /// No request, no loop.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            code: Mutex::new(None),
            taken_by_loop: AtomicBool::new(false),
        }
    }

    /// Records the process exit `code`; only the first request takes effect.
    pub fn request(&self, code: i32) {
        let mut slot = self
            .code
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(code);
        }
    }

    /// The code asked for, if any (read by the run loop every turn).
    #[must_use]
    pub fn requested(&self) -> Option<i32> {
        *self
            .code
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A run loop that ends the process on a request is running (called by
    /// that loop before its first turn).
    pub fn loop_takes_requests(&self) {
        self.taken_by_loop.store(true, Ordering::SeqCst);
    }

    /// Must the asking worker end the process itself? Only when no loop takes
    /// requests - otherwise the loop exits on the UI thread with everything
    /// else stopped, and the worker waits for that.
    #[must_use]
    pub fn worker_must_exit_itself(&self) -> bool {
        !self.taken_by_loop.load(Ordering::SeqCst)
    }
}

/// The process's one request (`run.rs` asks, the headless loop honours).
pub static EXIT_REQUEST: ExitRequest = ExitRequest::new();

#[cfg(test)]
mod tests {
    use super::ExitRequest;

    #[test]
    fn an_exit_asked_for_off_the_ui_thread_reaches_the_loop_with_its_code() {
        let r = ExitRequest::new();
        assert_eq!(r.requested(), None, "no request yet");
        r.request(1);
        assert_eq!(r.requested(), Some(1), "the loop reads the code asked for");
    }

    #[test]
    fn the_first_exit_code_asked_for_wins() {
        let r = ExitRequest::new();
        r.request(1);
        r.request(0);
        assert_eq!(
            r.requested(),
            Some(1),
            "a later request does not overturn the verdict"
        );
    }

    #[test]
    fn a_worker_leaves_the_exit_to_a_loop_that_takes_requests() {
        let r = ExitRequest::new();
        assert!(
            r.worker_must_exit_itself(),
            "no loop takes requests: the worker ends the process itself"
        );
        r.loop_takes_requests();
        assert!(
            !r.worker_must_exit_itself(),
            "the loop exits on the UI thread, the worker waits"
        );
    }
}
