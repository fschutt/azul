//! The question whether all pieces are at home. An answer "yes" that comes too early would make the kills after
//! it look like losses, or hide them.

use super::*;

const CHUNK: &str = "212be1fa000000000000000000000000";
/// Two disks of each of three servers: 1 and 2, 4 and 5, 7 and 8.
const HOMES: [DiskId; SHARDS] = [1, 4, 7, 2, 5, 8];

fn held(pieces: &[(u8, DiskId)]) -> Held {
    let mut held = Held::default();
    for (piece, disk) in pieces {
        held.add(CHUNK, 9, *piece, *disk);
    }
    held
}

fn asked(held: &Held) -> Stand {
    let chunks = BTreeSet::from([CHUNK.to_string()]);
    stand(held, &chunks, |_| Ok(HOMES)).unwrap()
}

/// The first server was away for the write and is back now. All six pieces are there, three on each of the two
/// others, and the loss of one of them would leave three.
#[test]
fn six_pieces_on_two_servers_are_not_in_place() {
    let doubled = [(0, 6), (1, 4), (2, 7), (3, 9), (4, 5), (5, 8)];
    let held = held(&doubled);
    assert_eq!(held.different(CHUNK), SHARDS);
    let Stand::NotYet { pieces, example } = asked(&held) else {
        panic!("the pieces of the first server lie on the two others");
    };
    assert_eq!(pieces, 2);
    assert!(example.contains("[0, 3]"), "{example}");
}

#[test]
fn a_chunk_is_in_place_when_every_piece_is_at_home() {
    let mut pieces: Vec<(u8, DiskId)> = (0..).zip(HOMES).collect();
    assert_eq!(asked(&held(&pieces)), Stand::InPlace { chunks: 1 });
    // the copy at the substitute is dropped after the one at home is there, and does no harm until then
    pieces.push((0, 6));
    assert_eq!(asked(&held(&pieces)), Stand::InPlace { chunks: 1 });
    pieces.remove(5);
    assert!(matches!(
        asked(&held(&pieces)),
        Stand::NotYet { pieces: 1, .. }
    ));
}

#[test]
fn a_chunk_that_no_disk_has_is_not_in_place() {
    assert!(matches!(
        asked(&Held::default()),
        Stand::NotYet { pieces: 6, .. }
    ));
}

/// Two copies of one piece are one piece: three different ones cannot be read, however many copies there are.
#[test]
fn copies_of_the_same_piece_count_once() {
    let held = held(&[(0, 1), (0, 6), (1, 4), (1, 9), (2, 7)]);
    assert_eq!(held.different(CHUNK), 3);
    assert!(too_few(held.different(CHUNK)));
    assert!(!too_few(4));
}

#[test]
fn a_piece_that_moved_is_seen_and_a_new_chunk_is_not_taken_for_one() {
    let before = held(&[(0, 6), (1, 4), (2, 7)]);
    let disks = BTreeSet::from([1, 4, 6, 7]);
    let mut now = before.clone();
    now.add("ff000000000000000000000000000000", 3, 0, 1);
    assert_eq!(now.moved_since(&before, &disks), None);
    // one more copy at home, and later the old one is gone
    now.add(CHUNK, 9, 0, 1);
    assert!(now.moved_since(&before, &disks).is_some());
    let gone = held(&[(1, 4), (2, 7)]);
    assert!(gone.moved_since(&before, &disks).is_some());
    // the server with disk 6 is down: what lay there says nothing
    assert_eq!(gone.moved_since(&before, &BTreeSet::from([4, 7])), None);
}

/// A node that could read no piece has not asked its metadata. That is no proof that nothing names the chunk.
#[test]
fn only_metadata_that_was_asked_can_say_that_there_is_no_name() {
    let check = |state, catalog_ok| ChunkCheck {
        pg: 9,
        chunk: CHUNK.to_string(),
        shards: vec![azlin_proto::pghealth::ShardSeen {
            pos: 0,
            disk: Some(1),
            state,
        }],
        parity_ok: None,
        chunk_hash_ok: None,
        catalog_ok,
        receipts_ok: None,
        fixed: Vec::new(),
    };
    assert_eq!(Name::of(&check(ShardState::Ok, None)), Name::None);
    assert_eq!(
        Name::of(&check(ShardState::Unreachable, None)),
        Name::NotKnown
    );
    for named in [true, false] {
        assert_eq!(Name::of(&check(ShardState::Ok, Some(named))), Name::Leads);
    }
}

/// The index of a disk can name a piece whose bytes are torn. The check reads them.
#[test]
fn a_chunk_is_whole_only_when_all_six_pieces_were_read_and_agree() {
    let check = |torn: Option<u8>, pieces: u8| ChunkCheck {
        pg: 9,
        chunk: CHUNK.to_string(),
        shards: (0..pieces)
            .map(|pos| azlin_proto::pghealth::ShardSeen {
                pos,
                disk: Some(u32::from(pos)),
                state: match torn {
                    Some(torn) if torn == pos => ShardState::Corrupt,
                    _ => ShardState::Ok,
                },
            })
            .collect(),
        parity_ok: Some(true),
        chunk_hash_ok: Some(true),
        catalog_ok: Some(true),
        receipts_ok: Some(true),
        fixed: Vec::new(),
    };
    assert_eq!(Checked::of(&check(None, 6)).fault, None);
    assert!(Checked::of(&check(Some(5), 6)).fault.is_some());
    assert!(Checked::of(&check(None, 5)).fault.is_some());
    let mut other = check(None, 6);
    other.catalog_ok = Some(false);
    assert!(Checked::of(&other).fault.is_some());
}

/// A write is confirmed with five pieces, so the sixth may be missing. The fifth may not, and a second copy of
/// a piece does not count for it.
#[test]
fn what_was_confirmed_has_five_different_pieces() {
    let judge = |pieces: &[(u8, DiskId)]| {
        let chunks = BTreeSet::from([CHUNK.to_string()]);
        as_confirmed(&held(pieces), &chunks)
    };
    let five = [(0, 1), (1, 4), (2, 7), (3, 2), (4, 5)];
    assert_eq!(judge(&five), Ok(()));
    let four_and_a_copy = [(0, 1), (1, 4), (2, 7), (3, 2), (3, 5)];
    for too_few in [&four_and_a_copy[..], &five[..4], &[]] {
        let lost = judge(too_few).unwrap_err();
        assert!(lost.starts_with("LOST"), "{lost}");
    }
}

/// The test deletes a piece on one disk and asks whether it is gone there. A copy on another disk is no answer.
#[test]
fn a_piece_is_looked_for_on_one_disk() {
    let held = held(&[(0, 1), (1, 4)]);
    assert!(held.has(CHUNK, 0, 1));
    assert!(!held.has(CHUNK, 0, 4) && !held.has(CHUNK, 1, 1));
    assert!(!held.has("00", 0, 1));
}

/// Only what the server of the disk has to rebuild itself counts: neither a piece that is there, nor one whose home is
/// another disk, nor a chunk of which more is missing.
#[test]
fn a_first_piece_counts_as_gone_only_at_its_home() {
    let all: Vec<(u8, DiskId)> = (0..).zip(HOMES).collect();
    let gone = |pieces: &[(u8, DiskId)], disk| {
        let chunks = BTreeSet::from([CHUNK.to_string()]);
        let gone = first_is_gone(&held(pieces), &chunks, disk, |_| Ok(HOMES));
        gone.unwrap().len()
    };
    assert_eq!(gone(&all[1..], 1), 1);
    assert_eq!(gone(&all, 1), 0);
    assert_eq!(gone(&all[1..], 4), 0);
    assert_eq!(gone(&all[2..], 1), 0);
}
