use super::*;

fn written(at: i64) -> Dated {
    let entry = ListEntry {
        chunk: [0; 16],
        pos: 0,
        bucket: 0,
        len: 1,
        blake3: [0; 32],
        epoch: 1,
    };
    (at, 7, entry)
}

/// The newest go first, and only so many: what was written last lies on two servers for the shortest time only if
/// it does not wait for an hour of older ones. RED when the order is that of the index, or when nothing is left out.
#[test]
fn the_newest_go_first_and_the_oldest_wait() {
    let times = |found: &[Dated]| found.iter().map(|(at, ..)| *at).collect::<Vec<i64>>();
    let mut found: Vec<Dated> = [30, 10, 50, 20, 40].map(written).to_vec();
    assert!(!keep_newest(&mut found, 5));
    assert_eq!(times(&found), [50, 40, 30, 20, 10]);
    assert!(keep_newest(&mut found, 2));
    assert_eq!(times(&found), [50, 40]);
}
