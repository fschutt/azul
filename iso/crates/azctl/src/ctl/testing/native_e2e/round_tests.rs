//! What is left of something after a kill.

use super::*;

#[test]
fn an_object_is_as_good_as_its_worst_chunk() {
    let mut held = Held::default();
    for piece in 0..4 {
        held.add("a", 1, piece, u32::from(piece));
    }
    // three different pieces and one of them twice
    for (piece, disk) in [(0, 1), (0, 2), (1, 3), (2, 4)] {
        held.add("b", 2, piece, disk);
    }
    let named = |chunks: &[&str]| Named {
        chunks: chunks.iter().map(|chunk| (*chunk).to_string()).collect(),
        version: 7,
        committed_at: UnixSecs::new(1_000),
    };
    let left = |chunks: &[&str]| {
        left_of(
            Thing::Head,
            Some(&named(chunks)),
            &held,
            UnixSecs::new(1_004),
        )
        .seen
    };
    let committed = |pieces| Seen::Committed {
        before: Secs::new(4),
        pieces,
    };
    assert_eq!(left(&["a"]), committed(4));
    assert_eq!(left(&["a", "b"]), committed(3));
    assert_eq!(left(&["a", "nowhere"]), committed(0));
    assert_eq!(
        left_of(Thing::Head, None, &held, UnixSecs::new(1_004)).seen,
        Seen::CommitNotSeen
    );
}
