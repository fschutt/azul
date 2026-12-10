//! The reading of the free memory of this computer or phone.

use crate::memory::free_kib;

#[test]
fn the_system_says_how_much_memory_is_free() {
    let kib = free_kib().expect("a reading");
    // Some megabytes at least, and not more than a million gigabytes.
    assert!(kib > 1024 && kib < 1_000_000_000_000, "{kib}");
}
