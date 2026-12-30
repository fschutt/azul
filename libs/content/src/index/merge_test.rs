use std::collections::BTreeSet;

use super::{
    samples_test::{chunk, entry, id, index, live, pack, space},
    ChunkIndex, FalsePlace, MergeReport, NotMerged, PackIs, PackState,
};
use crate::ids::PackId;

/// What one computer does with the index of entry 5.
type Goes = fn(&mut ChunkIndex);

fn takes_out(index: &mut ChunkIndex, at: u64, packs: &[u16]) {
    let packs: BTreeSet<PackId> = packs.iter().map(|number| id(*number)).collect();
    let none = BTreeSet::new();
    index.write_entry(entry(at), &[], &packs, &none).unwrap();
}

fn deletes(index: &mut ChunkIndex, at: u64, packs: &[u16]) {
    let packs: BTreeSet<PackId> = packs.iter().map(|number| id(*number)).collect();
    let none = BTreeSet::new();
    index.write_entry(entry(at), &[], &none, &packs).unwrap();
}

fn adds(index: &mut ChunkIndex, at: u64, number: u16) {
    let none = BTreeSet::new();
    let new = [pack(number, 5000, &[(number, 1000), (1, 1000)])];
    index.write_entry(entry(at), &new, &none, &none).unwrap();
}

fn finds_a_false_place(index: &mut ChunkIndex, at: u64) {
    let place = FalsePlace {
        chunk: chunk(40),
        pack: id(2),
    };
    assert_eq!(index.note_false([place], entry(at)), [place]);
}

const WAYS: [Goes; 8] = [
    |_| {},
    |index| takes_out(index, 6, &[1]),
    |index| {
        takes_out(index, 6, &[1, 2]);
        deletes(index, 7, &[1]);
    },
    |index| adds(index, 6, 8),
    |index| {
        adds(index, 6, 8);
        takes_out(index, 7, &[8]);
    },
    // Another computer took pack 8 for a broken upload.
    |index| deletes(index, 6, &[8]),
    |index| {
        adds(index, 6, 9);
        takes_out(index, 9, &[2, 3]);
        deletes(index, 10, &[3]);
    },
    // A device has read pack 2 and has not found chunk 40 in it.
    |index| finds_a_false_place(index, 6),
];

fn before() -> ChunkIndex {
    let packs = [1, 2, 3].map(|number| pack(number, 5000, &[(number, 1000), (40, 500)]));
    index(5, &packs)
}

fn after(goes: Goes) -> ChunkIndex {
    let mut index = before();
    goes(&mut index);
    index
}

fn merged(a: &ChunkIndex, b: &ChunkIndex) -> ChunkIndex {
    a.merged(b, Some(entry(5))).unwrap().0
}

#[test]
fn who_merges_and_in_which_order_does_not_matter() {
    for a in WAYS.map(after) {
        assert_eq!(merged(&a, &a), a);
        for b in WAYS.map(after) {
            assert_eq!(merged(&a, &b), merged(&b, &a));
            for c in WAYS.map(after) {
                let left = merged(&merged(&a, &b), &c);
                assert_eq!(left, merged(&a, &merged(&b, &c)));
            }
        }
    }
}

/// A laptop was away for months. Its index still uses pack 1.
#[test]
fn an_old_copy_does_not_bring_a_pack_back() {
    let here = after(|index| takes_out(index, 90, &[1]));
    for (ours, theirs) in [(&here, &before()), (&before(), &here)] {
        let (both, report) = ours.merged(theirs, Some(entry(5))).unwrap();
        assert!(matches!(both.pack(&id(1)), PackIs::Retired { at, .. } if at == entry(90)));
        assert_eq!(both.place(&chunk(1)), None);
        assert_eq!(report.added, 0);
    }
}

/// One device that has looked is enough: the other side does not bring the place back.
#[test]
fn a_false_place_stays_false() {
    let looked = after(|index| finds_a_false_place(index, 6));
    let is_there = |index: &ChunkIndex| index.places(&chunk(40)).any(|place| place.pack == id(2));
    assert!(is_there(&before()));
    for both in [merged(&looked, &before()), merged(&before(), &looked)] {
        assert!(!is_there(&both));
        assert_eq!(both.places(&chunk(40)).count(), 2);
    }
}

/// The desktop has deleted pack 8, which no entry had used at that time. On the laptop a file uses it. What lay in
/// it stays known, so the next cleaning can copy it if it is there after all.
#[test]
fn what_lay_in_a_pack_that_one_side_deleted_stays_known() {
    let laptop = after(|index| adds(index, 6, 8));
    let desktop = after(|index| deletes(index, 6, &[8]));
    let both = merged(&laptop, &desktop);
    assert!(matches!(both.pack(&id(8)), PackIs::Retired { .. }));
    let needed = live(7, [chunk(8)]);
    assert!(both.holes(&needed).is_empty());
    assert_eq!(both.without_place(&needed), BTreeSet::from([chunk(8)]));
}

#[test]
fn the_report_counts_what_has_changed() {
    let ours = after(|index| adds(index, 6, 8));
    let theirs = after(|index| {
        adds(index, 6, 9);
        takes_out(index, 7, &[2, 3]);
        deletes(index, 8, &[3]);
    });
    let (_, report) = ours.merged(&theirs, Some(entry(5))).unwrap();
    let expected = MergeReport {
        added: 1,
        taken_out: 2,
    };
    assert_eq!(report, expected);
}

/// The index remembers only the latest packs that were taken out. What went apart before that cannot be brought
/// together: a pack that is gone would come back into use.
#[test]
fn indexes_that_went_apart_too_long_ago_are_refused() {
    let old = before();
    let new = before().written_long_after(entry(900), entry(400));
    let too_far = Err(NotMerged::TooFarApart {
        forgotten: entry(400),
    });
    for (a, b) in [(&old, &new), (&new, &old)] {
        assert_eq!(a.merged(b, Some(entry(5))), too_far);
        assert_eq!(a.merged(b, None), too_far);
        assert!(a.merged(b, Some(entry(400))).is_ok());
    }
}

#[test]
fn two_stories_about_one_pack_are_refused() {
    let ours = index(5, &[pack(1, 5000, &[(1, 1000), (2, 1000)])]);
    let longer = index(5, &[pack(1, 6000, &[(1, 1000), (2, 1000)])]);
    let other_place = index(5, &[pack(1, 5000, &[(2, 1000), (1, 1000)])]);
    for theirs in [longer, other_place] {
        let both = ours.merged(&theirs, Some(entry(5)));
        assert_eq!(both, Err(NotMerged::OtherPack));
    }
    let other = ChunkIndex::of_a_new_space(space(8));
    assert_eq!(ours.merged(&other, None), Err(NotMerged::OtherSpace));
}

/// Along the log a pack goes one way only.
#[test]
fn no_state_of_a_pack_goes_back() {
    let mut index = before();
    takes_out(&mut index, 6, &[1]);
    takes_out(&mut index, 7, &[1]);
    let states: Vec<PackState> = index.packs().map(|(_, state)| state).collect();
    assert!(states.contains(&PackState::Retired { at: entry(6) }));
    assert!(!states.contains(&PackState::Retired { at: entry(7) }));
    let none = BTreeSet::new();
    let again = [pack(1, 5000, &[(1, 1000), (40, 500)])];
    assert!(index.write_entry(entry(8), &again, &none, &none).is_err());
    deletes(&mut index, 9, &[1, 2]);
    assert!(matches!(index.pack(&id(1)), PackIs::Gone { at } if at == entry(6)));
    // Pack 2 is in use, and stays.
    assert!(matches!(index.pack(&id(2)), PackIs::Live(_)));
    assert!(index.write_entry(entry(10), &again, &none, &none).is_err());
}
