//! The entry point of the fuzz target `index_shard` on 20,000 fixed inputs, so that the ordinary test run finds
//! what a fuzzer would find in its first seconds.

#[path = "index_common/fuzz_entry.rs"]
mod fuzz_entry;

use azlin_keys::{Entropy, SeededEntropy};

#[test]
fn no_bytes_end_the_program() {
    let mut random = SeededEntropy::from_u64(5);
    for round in 0..20_000usize {
        // Few changes most of the time: with many of them the first object is refused already.
        let mut input = vec![0u8; 1 + 4 * (round % 5)];
        random.fill(&mut input).unwrap();
        fuzz_entry::index_shard(&input);
    }
    fuzz_entry::index_shard(&[]);
}

#[test]
fn a_good_index_is_written_back_as_it_was_read() {
    // An odd number, and no change.
    fuzz_entry::index_shard(&[1]);
}
