//! The C functions the Worker calls. Every pointer and length is a place in the module's own
//! linear memory; the Worker gets the places from [`az_alloc`], writes into them, and gives them
//! back with [`az_free`].
//!
//! The functions hold no state. [`az_seal`] reads its inputs, writes its output into the buffer
//! the Worker allocated, and returns the length or a negative code ([`crate::ERR_RECORD`] and its
//! siblings).

use crate::{seal_into, ENTROPY_LEN, ERR_ARGUMENT, OVERHEAD};

/// How many bytes of random the Worker draws for one seal.
#[no_mangle]
pub extern "C" fn az_entropy_len() -> usize {
    ENTROPY_LEN
}

/// What a sealed file weighs over its plaintext.
#[no_mangle]
pub extern "C" fn az_overhead() -> usize {
    OVERHEAD
}

/// A buffer of `len` bytes in the module's memory, for the Worker to write into or read from. Give
/// it back with [`az_free`] and the same `len`. A length of 0 gives a pointer that is not null.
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

/// Seals the plaintext to the key of the record. Returns the length of the sealed file written to
/// `out`, or a negative code.
///
/// # Safety
///
/// Every pointer points at as many bytes as its length says, inside buffers of [`az_alloc`]. `out`
/// is writable and does not overlap an input.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn az_seal(
    record: *const u8,
    record_len: usize,
    ctx: *const u8,
    ctx_len: usize,
    plaintext: *const u8,
    plaintext_len: usize,
    random: *const u8,
    random_len: usize,
    out: *mut u8,
    out_len: usize,
) -> i32 {
    // SAFETY: the caller's contract above.
    let inputs = unsafe {
        (
            bytes(record, record_len),
            bytes(ctx, ctx_len),
            bytes(plaintext, plaintext_len),
            bytes(random, random_len),
        )
    };
    let (Some(record), Some(ctx), Some(plaintext), Some(random)) = inputs else {
        return ERR_ARGUMENT;
    };
    if out.is_null() {
        return ERR_ARGUMENT;
    }
    // SAFETY: `out` is writable for `out_len` bytes and apart from the inputs.
    let out = unsafe { std::slice::from_raw_parts_mut(out, out_len) };
    seal_into(record, ctx, plaintext, random, out)
}
