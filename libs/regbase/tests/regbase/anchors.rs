//! S9A-30 `anchors_windows`: `identity_at`, `payments_at` and `operator_at` over open-ended and
//! overlapping windows at the boundary seconds; an empty set returns no key (the callers refuse:
//! an empty anchor set is never "no check").

use azlin_regbase::{
    AnchorSet, AnchorsFrom, BoundError, KeyWindow, LeaderTime, MapBeside, MapEpoch, MapHash,
    MapMark, MetaGroupId, SignerPublic, ANCHOR_WINDOWS_MAX,
};

use crate::common::filler_signer;

/// The mark of a map with this number, whose text is `text`.
fn mark(number: u64, text: &str) -> MapMark {
    MapMark::new(MapEpoch::new(number).unwrap(), MapHash::of(text)).unwrap()
}

fn map(number: u64) -> AnchorsFrom {
    AnchorsFrom::Map(mark(number, "one"))
}

fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

fn key(n: u8) -> SignerPublic {
    filler_signer(n)
}

fn window(n: u8, from: u64, until: Option<u64>) -> KeyWindow {
    KeyWindow {
        public: key(n),
        not_before: at(from),
        not_after: until.map(at),
        revoked_from: None,
    }
}

fn revoked(n: u8, from: u64, until: Option<u64>, revoked_from: u64) -> KeyWindow {
    KeyWindow {
        revoked_from: Some(at(revoked_from)),
        ..window(n, from, until)
    }
}

fn keys(found: Vec<&KeyWindow>) -> Vec<u8> {
    found.iter().map(|w| w.public.keys()[0]).collect()
}

#[test]
fn s9a_30_a_window_is_not_before_inclusive_and_not_after_exclusive() {
    let w = window(1, 100, Some(200));
    assert!(!w.contains(at(0)));
    assert!(!w.contains(at(99)));
    assert!(w.contains(at(100)), "the first second is inside");
    assert!(w.contains(at(150)));
    assert!(w.contains(at(199)), "the last second is inside");
    assert!(
        !w.contains(at(200)),
        "not_after is the first second outside"
    );
    assert!(!w.contains(at(201)));
    // open-ended: never ends
    let open = window(2, 100, None);
    assert!(!open.contains(at(99)));
    assert!(open.contains(at(100)));
    assert!(open.contains(at(u64::MAX)));
    // a window that holds no second contains nothing
    let empty = window(3, 100, Some(100));
    assert!(!empty.contains(at(99)) && !empty.contains(at(100)) && !empty.contains(at(101)));
}

#[test]
fn s9a_30_payments_and_operator_windows_overlap_during_a_rotation() {
    let set = AnchorSet {
        payments: vec![window(1, 0, Some(1_000)), window(2, 900, None)],
        operator: vec![window(5, 0, None), window(6, 500, Some(700))],
        identity: Vec::new(),
        from: map(4),
    };
    assert_eq!(keys(set.payments_at(at(0))), [1]);
    assert_eq!(keys(set.payments_at(at(899))), [1]);
    assert_eq!(
        keys(set.payments_at(at(900))),
        [1, 2],
        "the overlap verifies both keys"
    );
    assert_eq!(keys(set.payments_at(at(999))), [1, 2]);
    assert_eq!(
        keys(set.payments_at(at(1_000))),
        [2],
        "the old key ends at its not_after"
    );
    assert_eq!(keys(set.payments_at(at(u64::MAX))), [2]);

    assert_eq!(keys(set.operator_at(at(499))), [5]);
    assert_eq!(keys(set.operator_at(at(500))), [5, 6]);
    assert_eq!(keys(set.operator_at(at(699))), [5, 6]);
    assert_eq!(keys(set.operator_at(at(700))), [5]);
    // the lists do not mix
    assert!(set.identity_at(MetaGroupId::FIRST, at(950)).is_empty());
}

#[test]
fn s9a_30_identity_windows_are_per_metadata_group() {
    let g0 = MetaGroupId::FIRST;
    let g1 = MetaGroupId::new(1);
    let g9 = MetaGroupId::new(9);
    let set = AnchorSet {
        payments: Vec::new(),
        operator: Vec::new(),
        identity: vec![
            (g0, window(10, 0, Some(100))),
            (g1, window(11, 0, None)),
            (g0, window(12, 100, None)),
            (g0, window(13, 50, Some(150))),
        ],
        from: map(1),
    };
    assert_eq!(keys(set.identity_at(g0, at(49))), [10]);
    assert_eq!(keys(set.identity_at(g0, at(50))), [10, 13]);
    assert_eq!(
        keys(set.identity_at(g0, at(100))),
        [12, 13],
        "10 ends at 100, 12 starts at 100"
    );
    assert_eq!(keys(set.identity_at(g0, at(150))), [12]);
    assert_eq!(keys(set.identity_at(g1, at(1_000_000))), [11]);
    assert!(
        set.identity_at(g9, at(10)).is_empty(),
        "a group with no key has no key"
    );
    assert!(set.identity_at(g1, at(0)).len() == 1);
}

#[test]
fn s9a_30_an_empty_anchor_set_returns_no_key() {
    let set = AnchorSet::empty();
    assert!(set.is_empty());
    assert_eq!(set, AnchorSet::default());
    for t in [0, 1, 1_800_000_000, u64::MAX] {
        assert!(set.payments_at(at(t)).is_empty());
        assert!(set.operator_at(at(t)).is_empty());
        assert!(set.identity_at(MetaGroupId::FIRST, at(t)).is_empty());
    }
    // a set with only one list is not empty
    let some = AnchorSet {
        payments: vec![window(1, 0, None)],
        ..AnchorSet::empty()
    };
    assert!(!some.is_empty());
}

#[test]
fn s9a_30_the_windows_of_a_list_are_bounded() {
    let many = |n: usize| {
        (0..n)
            .map(|i| window(1, i as u64, None))
            .collect::<Vec<_>>()
    };
    let ok = AnchorSet {
        payments: many(ANCHOR_WINDOWS_MAX),
        from: map(3),
        ..AnchorSet::empty()
    };
    assert_eq!(ok.check(), Ok(()));
    let over = AnchorSet {
        operator: many(ANCHOR_WINDOWS_MAX + 1),
        from: map(3),
        ..AnchorSet::empty()
    };
    assert_eq!(
        over.check(),
        Err(BoundError::TooMany {
            what: "AnchorSet.operator",
            count: ANCHOR_WINDOWS_MAX + 1,
            max: ANCHOR_WINDOWS_MAX
        })
    );
    let identity: Vec<(MetaGroupId, KeyWindow)> = (0..=ANCHOR_WINDOWS_MAX)
        .map(|i| (MetaGroupId::new(i as u16), window(2, 0, None)))
        .collect();
    assert!(AnchorSet {
        identity,
        from: map(3),
        ..AnchorSet::empty()
    }
    .check()
    .is_err());
}

/// Every map is newer than no map. A server that held keys and no map would take the oldest map that somebody
/// kept, and with it a key that was taken out of service.
#[test]
fn keys_without_a_map_are_refused() {
    let lists = [
        AnchorSet {
            payments: vec![window(1, 0, None)],
            ..AnchorSet::empty()
        },
        AnchorSet {
            operator: vec![window(1, 0, None)],
            ..AnchorSet::empty()
        },
        AnchorSet {
            identity: vec![(MetaGroupId::FIRST, window(1, 0, None))],
            ..AnchorSet::empty()
        },
    ];
    for set in lists {
        assert_eq!(set.check(), Err(BoundError::KeysWithoutMap), "{set:?}");
        let of_a_map = AnchorSet {
            from: map(3),
            ..set
        };
        assert_eq!(of_a_map.check(), Ok(()));
    }
    // a new group has neither
    assert_eq!(AnchorSet::empty().check(), Ok(()));
}

/// A window names its key by the id of the key, and the id is of the whole key: two windows of one key
/// have one id, whatever their times, and another key has another.
#[test]
fn the_id_of_a_window_is_the_id_of_its_key() {
    assert_eq!(window(1, 0, None).id(), window(1, 7, Some(9)).id());
    assert_eq!(window(1, 0, None).id(), key(1).id());
    assert_ne!(window(1, 0, None).id(), window(2, 0, None).id());
}

/// D-W1S9E3 (drift row X-DELTA-W1S9E-5): the revocation instant is data of the window. `contains` and
/// the three lookups do not read it (the VERIFIER does: azlin-creds' `verify_entitlement`), and two
/// windows that differ only in it are two windows.
#[test]
fn s9a_30_the_revocation_instant_is_data_the_lookups_do_not_read() {
    let retired = window(1, 100, Some(200));
    let stolen = revoked(1, 100, Some(200), 150);
    assert_eq!(
        retired.revoked_from, None,
        "a window is not revoked unless it says so"
    );
    assert_eq!(stolen.revoked_from, Some(at(150)));
    assert_ne!(
        retired, stolen,
        "windows that differ only in the revocation are different"
    );
    assert!(
        retired < stolen,
        "None orders before Some: the order is total and stable"
    );
    // `contains` is the retirement window: before, at and after the revocation instant it answers alike
    for t in [100, 149, 150, 151, 199] {
        assert!(stolen.contains(at(t)), "{t} is inside the window");
    }
    assert!(!stolen.contains(at(99)) && !stolen.contains(at(200)));
    // the lookups return the window with its revocation visible; they do not filter it out
    let set = AnchorSet {
        payments: vec![stolen.clone()],
        operator: vec![revoked(5, 0, None, 10)],
        identity: vec![(MetaGroupId::FIRST, revoked(9, 0, None, 10))],
        from: map(3),
    };
    assert_eq!(set.payments_at(at(160)), vec![&stolen]);
    assert_eq!(set.payments_at(at(160))[0].revoked_from, Some(at(150)));
    assert_eq!(keys(set.operator_at(at(500))), [5]);
    assert_eq!(keys(set.identity_at(MetaGroupId::FIRST, at(500))), [9]);
    assert_eq!(set.check(), Ok(()));
}

/// Two operators sign at the same time, and both maps have the number 7. The number alone would say "the same".
#[test]
fn anchors_of_another_map_with_this_number_are_not_the_same() {
    let known = mark(7, "one");
    let beside = |from: AnchorsFrom| from.beside(&known);
    assert_eq!(beside(map(7)), MapBeside::Same);
    assert_eq!(
        beside(AnchorsFrom::Map(mark(7, "two"))),
        MapBeside::AnotherWithThisNumber
    );
    assert_eq!(beside(map(6)), MapBeside::Older);
    assert_eq!(beside(map(8)), MapBeside::Newer);
    assert_eq!(beside(AnchorsFrom::NoMap), MapBeside::Older);
    assert_eq!(AnchorSet::empty().from, AnchorsFrom::NoMap);
    assert_eq!(AnchorsFrom::NoMap.to_string(), "no map");
    assert!(map(7).to_string().starts_with("map 7 ("));
}
