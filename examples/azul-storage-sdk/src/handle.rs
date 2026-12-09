//! The handle: `{ ptr, run_destructor }` over a reference-counted engine value.
//!
//! A clone shares the value. The last drop frees it. A default handle holds nothing and every
//! call on it answers an error, so a handle that was not made is never a crash. This is the
//! shape of `Db` in libazul.

/// Defines a handle type over `$inner`.
macro_rules! handle {
    ($(#[$meta:meta])* $name:ident, $inner:ty) => {
        $(#[$meta])*
        #[repr(C)]
        #[derive(Debug)]
        pub struct $name {
            /// The engine value, as an `Arc` turned into a pointer. Null for a default handle.
            pub ptr: *mut core::ffi::c_void,
            /// Whether dropping this handle gives up its share of the value.
            pub run_destructor: bool,
        }

        // The engine value is only used through `&self` and keeps its own locks.
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}

        impl Clone for $name {
            fn clone(&self) -> Self {
                if !self.ptr.is_null() {
                    // SAFETY: `ptr` came from `Arc::into_raw` and this handle still owns a share.
                    unsafe { std::sync::Arc::increment_strong_count(self.ptr as *const $inner) };
                }
                $name { ptr: self.ptr, run_destructor: !self.ptr.is_null() }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                $name { ptr: core::ptr::null_mut(), run_destructor: false }
            }
        }

        impl Drop for $name {
            fn drop(&mut self) {
                if self.run_destructor && !self.ptr.is_null() {
                    // SAFETY: balances the `into_raw` or the increment that made this share.
                    unsafe { std::sync::Arc::decrement_strong_count(self.ptr as *const $inner) };
                }
                self.ptr = core::ptr::null_mut();
                self.run_destructor = false;
            }
        }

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

pub(crate) use handle;
