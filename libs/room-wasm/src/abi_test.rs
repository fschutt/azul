//! The C function, called as the Worker calls it: buffers from `az_alloc`, one `az_verify_set`.

use azul_crypto::policy::Policy;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::sig::{sig_keygen, sign};

use crate::abi::{az_alloc, az_free, az_verify_set};
use crate::{ERR_ARGUMENT, REJECTED, VERIFIED};

/// A buffer of the module's memory that holds `data`.
fn put(data: &[u8]) -> *mut u8 {
    let pointer = az_alloc(data.len());
    // SAFETY: `az_alloc` gave `data.len().max(1)` writable bytes.
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), pointer, data.len()) };
    pointer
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
            }
            az_free(pointer, len);
        }
    }
    // SAFETY: a null pointer is a no-op.
    unsafe { az_free(std::ptr::null_mut(), 5) };
}

#[test]
fn the_c_function_gives_the_same_answers_as_the_rust_one() {
    let (verify, keys) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).expect("keys");
    let message = b"azmeet/v2/proof\nthe text".to_vec();
    let domain = b"azmeet/v2/proof".to_vec();
    let set = sign(&Policy::strongest(), &keys, "azmeet/v2/proof", &message, &mut OsRng).expect("set").to_bytes();
    let bundle = verify.to_bytes();
    let (k, d, m, s) = (put(&bundle), put(&domain), put(&message), put(&set));
    let other = put(b"another text");
    // SAFETY: every pointer holds as many bytes as its length says.
    unsafe {
        assert_eq!(az_verify_set(k, bundle.len(), d, domain.len(), m, message.len(), s, set.len()), VERIFIED);
        assert_eq!(az_verify_set(k, bundle.len(), d, domain.len(), other, 12, s, set.len()), REJECTED);
        assert_eq!(az_verify_set(std::ptr::null(), 5, d, domain.len(), m, message.len(), s, set.len()), ERR_ARGUMENT);
        for (pointer, len) in [(k, bundle.len()), (d, domain.len()), (m, message.len()), (s, set.len()), (other, 12)] {
            az_free(pointer, len);
        }
    }
}
