//! Whose signature a wrapped key has, and what it says about itself.

use azlin_keys::Epoch;
use azlin_teamlog::{Op, RawEntry, Signer};
use azlin_wire::verbs::{KeyOf, WrapKind};

use super::super::bed::*;
use super::super::state::raw;
use super::super::AddsAs;
use super::{context, who_seals};

/// Alice's laptop is gone, and she comes back with her paper. The paper signs the entries, but it is no device and seals nothing: that does
/// the new phone, which comes with the same change. Whoever looks for the signature of the paper would refuse everybody who comes back.
#[test]
fn whoever_comes_back_seals_with_the_new_device() {
    let bed = Bed::open();
    let change = bed.phone_comes(10);
    let mut entries: Vec<RawEntry> = Vec::new();
    for entry in change.entries.as_slice() {
        entries.push(raw(entry).expect("an entry"));
    }
    assert_eq!(who_seals(&entries), Some(device(ALICES_LAPTOP)));

    let by_paper = Signer::Recovery {
        member: member(ALICE),
        way: azlin_regbase::Way::Code,
    };
    for entry in &mut entries {
        entry.signer = by_paper;
    }
    assert_eq!(who_seals(&entries), Some(device(ALICES_PHONE)));

    // a program that adds somebody to a group has the key of nobody
    for entry in &mut entries {
        entry.signer = Signer::PaymentsKey;
    }
    assert_eq!(who_seals(&entries), None);
    assert_eq!(who_seals(&[]), None);
}

/// A key that the log does not name says nothing that could be compared. So there is nothing that it may say.
#[test]
fn a_key_that_the_log_does_not_name_has_no_text() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let team = bed.team(10);
    let right = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    let older = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::Older, 1, ALICES_NEXT_KEY);
    let (as_key, as_older) = (context(&team, &right), context(&team, &older));
    assert!(as_key.is_some() && as_older.is_some());
    // The same key at another place has another text, so nobody can move it.
    assert_ne!(as_key, as_older);

    let mut key_2 = right.clone();
    key_2.epoch = Epoch::new(2).expect("a number from 1 on");
    let mut of_bob = right.clone();
    of_bob.of = KeyOf::Member {
        member: member(BOB),
    };
    // The key of the names is there for the life of the account, so it has no second one.
    let mut of_names = bed.wrap_of_names(ALICES_LAPTOP, &bed.names_key(), ALICE);
    assert_eq!(context(&team, &of_names), Some(bed.names_key().ctx()));
    of_names.epoch = Epoch::new(2).expect("a number from 1 on");
    let mut as_space = right;
    as_space.kind = WrapKind::SpaceKey;
    let of_group = bed.wrap_of_group(ALICES_LAPTOP, group(1), SALES, ALICE);
    for wrap in [key_2, of_bob, of_names, as_space, of_group] {
        assert_eq!(context(&team, &wrap), None, "{:?} {:?}", wrap.of, wrap.kind);
    }
}
