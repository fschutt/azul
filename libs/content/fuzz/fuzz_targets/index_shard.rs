//! The fuzz target of a stored chunk index: `ChunkIndex::open` on objects that a hostile server or another member
//! has made up. The entry point is the file that the seeded test of the crate runs
//! (`tests/index_common/fuzz_entry.rs`). Run it with `cargo +nightly fuzz run index_shard` from the `fuzz` folder.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../tests/index_common/fuzz_entry.rs"]
mod fuzz_entry;

fuzz_target!(|data: &[u8]| {
    fuzz_entry::index_shard(data);
});
