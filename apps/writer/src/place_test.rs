//! Which block a tap on a page of the preview lands in.

use super::block_at;

/// Three blocks on a page: 0 - 40, 48 - 80 (8 px of paragraph spacing before it), 88 - 200.
const PAGE: [(f32, f32); 3] = [(0.0, 40.0), (48.0, 32.0), (88.0, 112.0)];

#[test]
fn a_tap_in_a_block_chooses_that_block() {
    assert_eq!(block_at(10.0, 7, &PAGE), 7);
    assert_eq!(block_at(60.0, 7, &PAGE), 8);
    assert_eq!(block_at(150.0, 7, &PAGE), 9);
}

#[test]
fn a_tap_in_the_spacing_between_blocks_chooses_the_one_above() {
    assert_eq!(block_at(44.0, 7, &PAGE), 7);
    assert_eq!(block_at(84.0, 7, &PAGE), 8);
}

#[test]
fn a_tap_above_the_first_or_below_the_last_chooses_the_first_or_the_last() {
    assert_eq!(block_at(-20.0, 7, &PAGE), 7);
    assert_eq!(block_at(500.0, 7, &PAGE), 9);
    assert_eq!(block_at(10.0, 7, &[]), 7, "a page with no block laid out: its first");
}
