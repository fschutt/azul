//! What another device or a server hands over as bytes: an envelope, a public key, a share. Never a panic, and what is
//! accepted has one form only (planning/architecture.md section 1.4 rule 3: every parser has a fuzz target).
#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../tests/common/strong_entry.rs"]
#[allow(dead_code)]
mod strong_entry;

fuzz_target!(|data: &[u8]| {
    strong_entry::strong_bytes_entry(data);
});
