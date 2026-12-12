//! The C functions, called as the Worker calls them: buffers from `az_alloc`, one `az_seal`.

use crate::{
    abi::{az_alloc, az_entropy_len, az_free, az_overhead, az_seal},
    seal_into,
    seal_tests::{draws, record},
    ENTROPY_LEN, ERR_ARGUMENT, OVERHEAD,
};

#[test]
fn the_sizes_the_worker_asks_for_are_the_modules_own() {
    assert_eq!(az_entropy_len(), ENTROPY_LEN);
    assert_eq!(az_overhead(), OVERHEAD);
}

#[test]
fn a_buffer_of_any_length_has_a_place_and_is_given_back() {
    for len in [0usize, 1, 7, 4096] {
        let pointer = az_alloc(len);
        assert!(!pointer.is_null());
        // SAFETY: `pointer` and `len` are what `az_alloc` took and gave, used once.
        unsafe {
            for at in 0..len {
                assert_eq!(*pointer.add(at), 0, "a new buffer is zero");
                *pointer.add(at) = 0xab;
            }
            az_free(pointer, len);
        }
    }
    // SAFETY: a null pointer is a no-op.
    unsafe { az_free(std::ptr::null_mut(), 5) };
}

#[test]
fn a_seal_through_the_buffers_is_the_seal_of_the_safe_function() {
    let record = record();
    let ctx = b"drop:00112233445566778899aabbccddeeff";
    let plaintext = b"{\"v\":1,\"received\":5,\"folder\":\"Spam\"}\nhello".to_vec();
    let random = draws();
    let mut wanted = vec![0u8; plaintext.len() + OVERHEAD];
    let length = seal_into(&record, ctx, &plaintext, &random, &mut wanted);
    assert!(length > 0);

    let put = |data: &[u8]| {
        let pointer = az_alloc(data.len());
        // SAFETY: `pointer` has `data.len()` bytes (at least one).
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), pointer, data.len()) };
        pointer
    };
    let (r, c, p, d) = (put(&record), put(ctx), put(&plaintext), put(&random));
    let out = az_alloc(wanted.len());
    // SAFETY: every pointer holds as many bytes as its length says; `out` is apart from them.
    let written = unsafe {
        az_seal(
            r,
            record.len(),
            c,
            ctx.len(),
            p,
            plaintext.len(),
            d,
            random.len(),
            out,
            wanted.len(),
        )
    };
    assert_eq!(written, length);
    // SAFETY: `out` has `wanted.len()` bytes, `written` of them set.
    let got = unsafe { std::slice::from_raw_parts(out, wanted.len()) }.to_vec();
    assert_eq!(got, wanted);
    // SAFETY: each pair is what `az_alloc` took and gave, used once.
    unsafe {
        az_free(r, record.len());
        az_free(c, ctx.len());
        az_free(p, plaintext.len());
        az_free(d, random.len());
        az_free(out, wanted.len());
    }
}

#[test]
fn a_null_pointer_with_a_length_is_an_argument_error_and_not_a_crash() {
    let mut out = [0u8; 8];
    // SAFETY: a null pointer with a length is what the function checks for; `out` is real.
    let code = unsafe {
        az_seal(
            std::ptr::null(),
            5,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    assert_eq!(code, ERR_ARGUMENT);
    // SAFETY: the inputs are empty; the output pointer is null.
    let code = unsafe {
        az_seal(
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
        )
    };
    assert_eq!(code, ERR_ARGUMENT);
}
