//! The randomness seam.

use super::testing::SeqRng;
use super::*;

#[test]
fn a_sequence_rng_replays_in_order_and_fails_when_used_up() {
    let mut rng = SeqRng::new(&[1, 2, 3, 4, 5]);
    let mut a = [0u8; 2];
    let mut b = [0u8; 3];
    assert!(rng.fill(&mut a).is_ok());
    assert!(rng.fill(&mut b).is_ok());
    assert_eq!((a, b), ([1, 2], [3, 4, 5]));
    assert_eq!(rng.used(), 5);
    assert_eq!(rng.fill(&mut [0u8; 1]), Err(RngError));
}

#[test]
fn a_counting_rng_counts_and_wraps() {
    let mut rng = SeqRng::counting(254, 4);
    let mut out = [0u8; 4];
    assert!(rng.fill(&mut out).is_ok());
    assert_eq!(out, [254, 255, 0, 1]);
}

#[cfg(feature = "os-rng")]
#[test]
fn the_os_source_fills_and_two_draws_differ() {
    let mut rng = OsRng;
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    assert!(rng.fill(&mut a).is_ok());
    assert!(rng.fill(&mut b).is_ok());
    assert_ne!(a, b);
}
