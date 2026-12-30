//! A secret key that is written to bytes must not stay behind in freed memory.
//!
//! `Zeroizing` wipes a buffer when it is dropped. It does not see that a growing `Vec` has moved: the
//! old place is given back with the bytes still in it. *Example:* the signing keys of suite 3 are a
//! seed of 32 bytes for Ed25519 and one for ML-DSA-87. Written into an empty `Vec`, the second seed
//! makes it move, and the first one stays in memory that a crash dump shows.
//!
//! Only the allocator sees such a move. This file has its own program and its own allocator, which
//! looks at every block that is about to move.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::sig::{sig_keygen, SigningKeys};
use azul_crypto::{Rng, RngError};

/// Every secret of this file is made of this byte.
const MARK: u8 = 0xA7;
/// So many of them in a row are a piece of a secret and no accident.
const RUN: usize = 16;

thread_local! {
    /// How many blocks with a secret in them have moved on this thread. `const`: reading it must
    /// not allocate, because the allocator reads it.
    static MOVED: Cell<usize> = const { Cell::new(0) };
}

struct Watching;

fn holds_a_secret(block: &[u8]) -> bool {
    let mut run = 0;
    block.iter().any(|byte| {
        run = if *byte == MARK { run + 1 } else { 0 };
        run >= RUN
    })
}

// SAFETY: every call goes to the system's allocator with the caller's own layout. Each block is
// zeroed when it is given out, and the new end of a block that grows too, so `realloc` never reads
// a byte without a value; the caller guarantees that the old block has `layout.size()` bytes.
unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        System.alloc_zeroed(layout)
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if holds_a_secret(std::slice::from_raw_parts(block, layout.size())) {
            let _ = MOVED.try_with(|moved| moved.set(moved.get() + 1));
        }
        let moved = System.realloc(block, layout, new_size);
        if !moved.is_null() && new_size > layout.size() {
            moved.add(layout.size()).write_bytes(0, new_size - layout.size());
        }
        moved
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        System.dealloc(block, layout)
    }
}

#[global_allocator]
static WATCHING: Watching = Watching;

/// A random source that gives the mark and nothing else.
struct Marked;

impl Rng for Marked {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        out.fill(MARK);
        Ok(())
    }
}

/// How many blocks with a secret moved while `work` ran.
fn moved_during<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let before = MOVED.with(Cell::get);
    let out = work();
    (out, MOVED.with(Cell::get) - before)
}

/// The watch itself works: a `Vec` that grows with a secret in it is seen.
#[test]
fn a_growing_buffer_with_a_secret_is_seen() {
    let (_, moved) = moved_during(|| {
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(&[MARK; 32]);
        out.extend_from_slice(&[MARK; 32]);
        out
    });
    assert_eq!(moved, 1);
}

#[test]
fn a_signing_key_is_written_into_a_buffer_that_never_grows() {
    for suite in [SUITE_STRONG_1024, SUITE_ROOT_1024] {
        let (_, keys) = sig_keygen(suite, &mut Marked).expect("keys");
        let (bytes, moved) = moved_during(|| keys.to_bytes());
        assert_eq!(moved, 0, "suite {suite}");
        assert!(bytes.iter().all(|byte| *byte == MARK));
        // The keys that are read back are the same.
        assert_eq!(SigningKeys::from_bytes(suite, &bytes).expect("read back").verify_keys(), keys.verify_keys());
    }
}

#[test]
fn a_key_for_sealing_is_made_and_written_in_a_buffer_that_never_grows() {
    let (made, moved) = moved_during(|| kem_keygen(SUITE_STRONG_1024, &mut Marked));
    let (public, secret) = made.expect("a key pair");
    assert_eq!(moved, 0);
    let (_, moved) = moved_during(|| secret.to_bytes());
    assert_eq!(moved, 0);
    assert_eq!(secret.public().expect("a public key"), public);
}
