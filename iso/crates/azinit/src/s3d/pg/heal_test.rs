use super::*;

/// A shard goes from a substitute to its home while the group is counted: the home was listed before it came, and the
/// substitute after it went. RED when the chunk counts as one with 3 shards, which rings as a loss.
#[test]
fn a_shard_that_moves_while_the_lists_are_read_still_counts() {
    let homes = [11, 12, 13, 14, 15, 16].map(Some);
    let mut need = Need {
        chunk: [1; 16],
        present: vec![(11, 0), (12, 1), (13, 2)],
        missing: vec![3, 4, 5],
        short: true,
        have: 3,
    };
    need.found_at_home(&[], &homes);
    assert!(need.short);
    need.found_at_home(&[3], &homes);
    assert!(!need.short);
    assert_eq!((need.have, &need.missing[..]), (4, &[4, 5][..]));
    assert!(need.present.contains(&(14, 3)), "a rebuild reads it there");
}
