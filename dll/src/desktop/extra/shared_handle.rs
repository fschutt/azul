//! One engine behind all copies of a handle.
//!
//! A handle such as `AudioSink` is a pointer and a mark, as C needs it. A copy of it (`clone`) counts here as one more owner: the engine
//! ends with the last handle, not with the first. Without the count the copy pointed to freed memory once the original was dropped.

use core::ffi::c_void;
use std::sync::Arc;

/// Puts `engine` behind a pointer that one handle owns.
pub(crate) fn owned<T>(engine: T) -> *mut c_void {
    Arc::into_raw(Arc::new(engine)).cast_mut().cast()
}

/// The pointer for one more handle of the same engine. Null, a closed handle, stays null.
///
/// # Safety
///
/// `ptr` is null, or comes from [`owned`] with the same `T` and belongs to a handle that was not released.
pub(crate) unsafe fn another<T>(ptr: *mut c_void) -> *mut c_void {
    if !ptr.is_null() {
        // SAFETY: the caller's handle keeps the count above zero.
        unsafe { Arc::increment_strong_count(ptr.cast_const().cast::<T>()) };
    }
    ptr
}

/// One handle lets go. The last one gets the engine, to end it.
///
/// # Safety
///
/// As for [`another`]; `ptr` is not used by this handle again.
pub(crate) unsafe fn release<T>(ptr: *mut c_void) -> Option<T> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: gives back the one count that this handle has.
    Arc::into_inner(unsafe { Arc::from_raw(ptr.cast_const().cast::<T>()) })
}

#[cfg(test)]
#[path = "shared_handle_test.rs"]
mod tests;
