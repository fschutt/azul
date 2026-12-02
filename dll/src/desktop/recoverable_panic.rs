//! Tracks caught-panic nesting depth so the panic hook suppresses fatal modal dialogs.
//!
//! A modal panic dialog pumps the message queue and can re-enter the failing callback
//! (e.g. a borrowed accesskit adapter), aborting the process; panics inside [`catch`]
//! are logged without showing UI.

use core::cell::Cell;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Runs `f`, catching a panic the caller handles itself.
pub fn catch<R>(f: impl FnOnce() -> R) -> std::thread::Result<R> {
    let _ = DEPTH.try_with(|depth| depth.set(depth.get() + 1));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let _ = DEPTH.try_with(|depth| depth.set(depth.get().saturating_sub(1)));
    result
}

/// Whether this thread is inside [`catch`], i.e. a panic right now is already handled.
#[must_use]
pub fn in_progress() -> bool {
    DEPTH.try_with(|depth| depth.get() > 0).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{catch, in_progress};

    #[test]
    fn a_caught_panic_is_marked_recoverable_only_inside_the_scope() {
        assert!(!in_progress());
        let seen = catch(|| in_progress());
        assert_eq!(seen.ok(), Some(true));
        assert!(!in_progress());
    }

    #[test]
    fn the_depth_unwinds_with_the_panic() {
        let result = catch(|| {
            let _ = catch(|| panic!("inner"));
            in_progress()
        });
        assert_eq!(result.ok(), Some(true));
        assert!(!in_progress());
    }
}
