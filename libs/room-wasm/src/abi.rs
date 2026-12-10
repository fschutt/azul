//! The C functions the Worker calls. Every pointer and length is a place in the module's own
//! linear memory; the Worker gets the places from [`az_alloc`], writes into them, and gives them
//! back with [`az_free`]. The functions hold no state.

use crate::{verify_set, ERR_ARGUMENT};

/// A buffer of `len` bytes in the module's memory, for the Worker to write into. Give it back with
/// [`az_free`] and the same `len`. A length of 0 gives a pointer that is not null.
#[no_mangle]
pub extern "C" fn az_alloc(len: usize) -> *mut u8 {
    let mut buffer = vec![0u8; len.max(1)].into_boxed_slice();
    let pointer = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    pointer
}

/// Gives a buffer of [`az_alloc`] back.
///
/// # Safety
///
/// `pointer` and `len` are exactly what one call of [`az_alloc`] returned and was given, and the
/// buffer is not used after this call.
#[no_mangle]
pub unsafe extern "C" fn az_free(pointer: *mut u8, len: usize) {
    if pointer.is_null() {
        return;
    }
    // SAFETY: the caller's contract above: a box of `len.max(1)` bytes made by `az_alloc`.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer, len.max(1))) });
}

/// A slice of the module's memory, or `None` for a null pointer with a length.
///
/// # Safety
///
/// `pointer` points at `len` readable bytes that nothing writes during the call.
unsafe fn bytes<'a>(pointer: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the caller's contract above.
    Some(unsafe { std::slice::from_raw_parts(pointer, len) })
}

/// Checks a signature set: 1 when it verifies, 0 when it does not, a negative code for input that
/// is not usable (see [`crate::verify_set`]).
///
/// # Safety
///
/// Every pointer points at as many bytes as its length says, inside buffers of [`az_alloc`].
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn az_verify_set(
    keys: *const u8,
    keys_len: usize,
    domain: *const u8,
    domain_len: usize,
    message: *const u8,
    message_len: usize,
    set: *const u8,
    set_len: usize,
) -> i32 {
    // SAFETY: the caller's contract above.
    let inputs = unsafe {
        (
            bytes(keys, keys_len),
            bytes(domain, domain_len),
            bytes(message, message_len),
            bytes(set, set_len),
        )
    };
    let (Some(keys), Some(domain), Some(message), Some(set)) = inputs else {
        return ERR_ARGUMENT;
    };
    verify_set(keys, domain, message, set)
}
