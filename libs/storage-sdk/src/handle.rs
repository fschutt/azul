//! What the seven handles share: the reference count behind `ptr`, and the helper methods.
//!
//! The handles themselves are in `handles.rs`.

use std::sync::Arc;

/// One more share of the `Arc<T>` that `ptr` came from. A null `ptr` does nothing.
///
/// # Safety
///
/// `ptr` is null, or a live `Arc<T>` made by `Arc::into_raw` that the caller keeps alive.
pub(crate) unsafe fn clone_share<T>(ptr: *mut core::ffi::c_void) {
    if !ptr.is_null() {
        // SAFETY: the caller keeps the `Arc<T>` alive.
        unsafe { Arc::increment_strong_count(ptr as *const T) };
    }
}

/// Gives up one share of the `Arc<T>` that `ptr` came from. A null `ptr` does nothing.
///
/// # Safety
///
/// `ptr` is null, or a live `Arc<T>` of which the caller owns one share.
pub(crate) unsafe fn drop_share<T>(ptr: *mut core::ffi::c_void) {
    if !ptr.is_null() {
        // SAFETY: the caller owns the share that is given up.
        unsafe { Arc::decrement_strong_count(ptr as *const T) };
    }
}

/// The helper methods of a handle over `$inner`: `wrap`, `inner`, `share`, `is_empty`.
macro_rules! handle_helpers {
    ($name:ident, $inner:ty) => {
        impl $name {
            /// A handle that owns `inner`.
            #[allow(dead_code)]
            pub(crate) fn wrap(inner: $inner) -> $name {
                let ptr = std::sync::Arc::into_raw(std::sync::Arc::new(inner)) as *mut core::ffi::c_void;
                $name { ptr, run_destructor: true }
            }

            /// The engine value, or `None` for a handle that holds nothing.
            #[allow(dead_code)]
            pub(crate) fn inner(&self) -> Option<&$inner> {
                if self.ptr.is_null() {
                    None
                } else {
                    // SAFETY: a non-null `ptr` is a live `Arc<$inner>` this handle keeps alive.
                    Some(unsafe { &*(self.ptr as *const $inner) })
                }
            }

            /// A new share of the engine value, for a thread that works for this handle.
            #[allow(dead_code)]
            pub(crate) fn share(&self) -> Option<std::sync::Arc<$inner>> {
                if self.ptr.is_null() {
                    return None;
                }
                // SAFETY: `ptr` is a live `Arc<$inner>` this handle keeps alive; the count is
                // raised before a second `Arc` is made from it.
                unsafe {
                    std::sync::Arc::increment_strong_count(self.ptr as *const $inner);
                    Some(std::sync::Arc::from_raw(self.ptr as *const $inner))
                }
            }

            /// Whether this handle holds nothing.
            #[must_use]
            pub fn is_empty(&self) -> bool {
                self.ptr.is_null()
            }
        }
    };
}

pub(crate) use handle_helpers;
