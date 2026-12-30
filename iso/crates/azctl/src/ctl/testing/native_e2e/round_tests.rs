//! What is left of something after a kill.

use super::*;

fn pack() -> Thing {
    Thing::Pack {
        number: 1,
        id: "ab".to_string(),
    }
}

fn committed(before: u64, pieces: usize, chunks: &[&str]) -> Seen {
    Seen::Committed {
        before: Secs::new(before),
        pieces,
        chunks: chunks.iter().map(|chunk| (*chunk).to_string()).collect(),
    }
}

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
        left_of(pack(), Some(&named(chunks)), &held, UnixSecs::new(1_004)).map(|left| left.seen)
    };
    for (chunks, pieces) in [(&["a"][..], 4), (&["a", "b"], 3), (&["a", "nowhere"], 0)] {
        let expected = committed(4, pieces, chunks);
        assert_eq!(left(chunks), Ok(expected));
    }
    let not_seen = left_of(pack(), None, &held, UnixSecs::new(1_004)).unwrap();
    assert_eq!(not_seen.seen, Seen::CommitNotSeen);
    // an object without chunks is no object with 0 pieces, which a reader may miss
    assert!(left(&[]).is_err());
}

/// Only what is new may wait. What was at home on all three servers has four pieces on any two of them, however
/// new it is.
#[test]
fn too_few_pieces_are_excused_for_new_data_that_was_never_at_home() {
    let at_home = BTreeSet::from(["old".to_string()]);
    let judged = |before, pieces, chunk| excuse(&committed(before, pieces, &[chunk]), &at_home);
    assert_eq!(judged(5, 3, "new"), Ok(Excuse::MayWait));
    assert_eq!(judged(59, 0, "new"), Ok(Excuse::MayWait));
    assert_eq!(judged(5, 4, "new"), Ok(Excuse::None));
    assert_eq!(judged(500, 4, "old"), Ok(Excuse::None));
    assert!(judged(60, 3, "new").is_err());
    assert!(judged(5, 3, "old").is_err());
    let unseen = excuse(&Seen::CommitNotSeen, &at_home);
    assert_eq!(unseen, Ok(Excuse::MayWait));
}

/// The two servers that run have forgotten something, or know only what was there before it.
#[test]
fn metadata_that_went_back_is_not_taken() {
    let named = |version| Named {
        chunks: vec!["a".to_string()],
        version,
        committed_at: UnixSecs::new(1_000),
    };
    for least in [None, Some(7)] {
        assert!(new_enough(None, least).is_err());
        assert_eq!(new_enough(Some(named(7)), least), Ok(named(7)));
    }
    assert!(new_enough(Some(named(6)), Some(7)).is_err());
}

/// The answer "all at home" after 140 seconds is too late, although it is a yes.
#[test]
fn pieces_that_come_home_late_are_late() {
    assert!(in_time(Duration::from_secs(120)).is_ok());
    assert!(in_time(Duration::from_secs(140)).is_err());
}

#[test]
fn a_confirmed_chunk_needs_its_name_and_six_right_pieces() {
    let checked = |name, fault: Option<&str>| Checked {
        name,
        fault: fault.map(str::to_string),
    };
    let judged = |checked: Option<&Checked>| confirmed_is_whole("ab", checked);
    assert_eq!(judged(Some(&checked(Name::Leads, None))), Ok(()));
    assert!(judged(Some(&checked(Name::Leads, Some("piece 5 is torn")))).is_err());
    assert!(judged(Some(&checked(Name::None, None))).is_err());
    assert!(judged(None).is_err());
}

/// Such a chunk is in no list of a disk. It has to be missed all the same.
#[test]
fn a_confirmed_chunk_without_any_piece_is_lost() {
    let whole = Checked {
        name: Name::Leads,
        fault: None,
    };
    let found = BTreeMap::from([("ab".to_string(), whole)]);
    let judge = |chunks: &[&str]| {
        let chunks = chunks.iter().map(|chunk| chunk.to_string()).collect();
        confirmed_are_whole(&chunks, &found)
    };
    assert_eq!(judge(&["ab"]), Ok(()));
    let missed = judge(&["ab", "cd"]).unwrap_err();
    assert!(missed.starts_with("LOST: chunk cd"), "{missed}");
}
