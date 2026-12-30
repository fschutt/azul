//! A wrapped key that does not open: who can say so, and who can bring another one.

use azlin_keys::Epoch;
use azlin_teamlog::{NextGroupKey, Op};
use azlin_wire::verbs::{CalledDamaged, KeyOf, MissingWrap, WrapAdded, WrapKind, WrappedKey};

use super::super::bed::*;
use super::super::AddsAs;
use crate::digest::registry_digest;

fn digest(bed: &Bed) -> azlin_seams::Hash48 {
    registry_digest(&bed.fx.reg).expect("the store answers")
}

/// Alice's laptop and her phone. The phone has the key of the person from the laptop.
fn two_devices() -> (Bed, WrappedKey) {
    let mut bed = Bed::open();
    let phone = bed.change(vec![bed.phone_order()], Vec::new(), 10);
    bed.must(AddsAs::Member, phone, 10);
    let wrap = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    let stored = bed.brings_later(ALICES_LAPTOP, &wrap, 10);
    assert_eq!(stored, WrapAdded::Stored);
    (bed, wrap)
}

/// A program on Alice's laptop has sealed rubbish to her phone. The phone says that it does not open. The rubbish stays and is given out. The phone
/// itself brings no other one, and the laptop has to wait for a day, because it has sealed the bad one. On the third day it hears that the phone misses
/// the key and brings a good one, and that one stays.
#[test]
fn a_damaged_envelope_makes_room_for_a_good_one() {
    let (mut bed, rubbish) = two_devices();
    let missing = |bed: &Bed, now| {
        let of = KeyOf::Member {
            member: member(ALICE),
        };
        bed.hears_who_misses(ALICE, ALICES_LAPTOP, of, now)
    };
    let third_day = 23 + 2 * A_DAY;
    assert_eq!(missing(&bed, 12), Ok(Vec::new()));
    let good = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    assert_ne!(good.envelope, rubbish.envelope);
    let taken = bed.brings_later(ALICES_LAPTOP, &good, 20);
    assert_eq!(taken, WrapAdded::AlreadyThere, "nobody has said anything");

    let said = bed.calls_damaged(ALICES_PHONE, &rubbish, 20);
    assert_eq!(said, CalledDamaged::Noted);
    assert_eq!(bed.envelope_at(&rubbish), Some(rubbish.envelope.clone()));
    let before = digest(&bed);
    let again = bed.calls_damaged(ALICES_PHONE, &rubbish, 21);
    assert_eq!(again, CalledDamaged::Noted, "it stands there already");
    let own = bed.wrap(ALICES_PHONE, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    let own = bed.brings_later(ALICES_PHONE, &own, 22);
    assert_eq!(own, WrapAdded::AlreadyThere);
    assert_eq!(digest(&bed), before);

    let taken = bed.brings_later(ALICES_LAPTOP, &good, 23);
    assert_eq!(taken, WrapAdded::AlreadyThere, "it has sealed the bad one");
    assert_eq!(missing(&bed, 23), Ok(Vec::new()));
    assert_eq!(digest(&bed), before);

    let phone = MissingWrap {
        kind: WrapKind::MemberKey,
        recipient: rubbish.recipient,
    };
    assert_eq!(missing(&bed, third_day), Ok(vec![phone]));
    let taken = bed.brings_later(ALICES_LAPTOP, &good, third_day);
    assert_eq!(taken, WrapAdded::Stored);
    assert_eq!(bed.envelope_at(&rubbish), Some(good.envelope));
    assert_eq!(missing(&bed, third_day), Ok(Vec::new()));
    let third = bed.brings_later(ALICES_LAPTOP, &rubbish, third_day + 1);
    assert_eq!(third, WrapAdded::AlreadyThere);
}

/// Alice's laptop has sealed rubbish to Bob as the key of the names, and his laptop says that it does not open. Her laptop and her phone could be the
/// first ones each time. So for two days neither of them hears that Bob misses the key, and what they bring stays outside. On the third day both may.
#[test]
fn who_sealed_the_damaged_one_brings_no_other_for_a_day() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let names = bed.names_key();
    let rubbish = bed.wrap_of_names(ALICES_LAPTOP, &names, BOB);
    let stored = bed.brings_later(ALICES_LAPTOP, &rubbish, 30);
    assert_eq!(stored, WrapAdded::Stored);
    let said = bed.calls_damaged(BOBS_LAPTOP, &rubbish, 31);
    assert_eq!(said, CalledDamaged::Noted);
    let hears = |bed: &Bed, from, now| {
        let named = bed.hears_who_misses(ALICE, from, KeyOf::Names, now);
        named.expect("she has the key").contains(&MissingWrap {
            kind: WrapKind::Names,
            recipient: rubbish.recipient,
        })
    };
    let before = digest(&bed);
    for now in [40, A_DAY] {
        for by in [ALICES_LAPTOP, ALICES_PHONE] {
            assert!(!hears(&bed, by, now), "{by} at {now}");
            let again = bed.wrap_of_names(by, &names, BOB);
            let taken = bed.brings_later(by, &again, now);
            assert_eq!(taken, WrapAdded::AlreadyThere, "{by} at {now}");
        }
    }
    assert_eq!(digest(&bed), before);
    let third_day = 31 + 2 * A_DAY;
    for by in [ALICES_LAPTOP, ALICES_PHONE] {
        assert!(hears(&bed, by, third_day), "{by}");
    }
    let better = bed.wrap_of_names(ALICES_PHONE, &names, BOB);
    let taken = bed.brings_later(ALICES_PHONE, &better, third_day);
    assert_eq!(taken, WrapAdded::Stored);
}

/// The names for Alice open for nobody else. Her laptop has sealed them and says itself that they do not open. Her phone brings a good one on the same
/// day: it is perhaps the only other device that has the key.
#[test]
fn another_device_of_the_reader_brings_a_good_one_on_the_same_day() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let names = bed.names_key();
    let hers = bed.wrap_of_names(ALICES_LAPTOP, &names, ALICE);
    let said = bed.calls_damaged(ALICES_LAPTOP, &hers, 30);
    assert_eq!(said, CalledDamaged::Noted);
    let good = bed.wrap_of_names(ALICES_PHONE, &names, ALICE);
    let taken = bed.brings_later(ALICES_PHONE, &good, 31);
    assert_eq!(taken, WrapAdded::Stored);
}

/// Three times in one day the names for Alice are called damaged, and each time costs a new wrap, from Bob's laptop and from hers in turn. The fourth time
/// has to wait until tomorrow.
#[test]
fn a_place_is_called_damaged_three_times_a_day() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let names = bed.names_key();
    let mut there = bed.wrap_of_names(ALICES_LAPTOP, &names, ALICE);
    for (by, now) in [(BOBS_LAPTOP, 20), (ALICES_LAPTOP, 30), (BOBS_LAPTOP, 40)] {
        let said = bed.calls_damaged(ALICES_PHONE, &there, now);
        assert_eq!(said, CalledDamaged::Noted);
        there = bed.wrap_of_names(by, &names, ALICE);
        let taken = bed.brings_later(by, &there, now + 1);
        assert_eq!(taken, WrapAdded::Stored, "from {by}");
    }
    let before = digest(&bed);
    let said = bed.calls_damaged(ALICES_PHONE, &there, 50);
    assert_eq!(said, CalledDamaged::TooOften);
    assert_eq!(digest(&bed), before);
    let said = bed.calls_damaged(ALICES_PHONE, &there, 50 + A_DAY);
    assert_eq!(said, CalledDamaged::Noted);
}

/// Only the one for whom a wrap is can say that it does not open. Everybody else hears the same, whether one lies there or not: Bob is not to find out
/// in this way which devices of Alice have her key.
#[test]
fn nobody_calls_the_envelope_of_somebody_else_damaged() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let of_alice = |kind, to| bed.wrap(ALICES_LAPTOP, ALICE, kind, 1, to);
    let (for_the_phone, for_the_laptop, for_the_paper) = (
        of_alice(WrapKind::MemberKey, ALICES_PHONE),
        of_alice(WrapKind::MemberKey, ALICES_LAPTOP),
        of_alice(WrapKind::Recovery, ALICES_PAPER),
    );
    let nowhere = of_alice(WrapKind::MemberKey, MALLORY);
    let names = bed.names_key();
    let names_of_alice = bed.wrap_of_names(ALICES_LAPTOP, &names, ALICE);
    let names_of_bob = bed.wrap_of_names(ALICES_LAPTOP, &names, BOB);
    let cases = [
        // her laptop about her phone, and her phone about her laptop and her paper
        (ALICES_LAPTOP, &for_the_phone),
        (ALICES_PHONE, &for_the_laptop),
        (ALICES_PHONE, &for_the_paper),
        (BOBS_LAPTOP, &for_the_phone),
        (BOBS_LAPTOP, &nowhere),
        (BOBS_LAPTOP, &names_of_alice),
        (MALLORY, &for_the_phone),
        (MALLORY, &names_of_bob),
    ];
    let before = digest(&bed);
    for (by, wrap) in cases {
        let said = bed.calls_damaged(by, wrap, 30);
        assert_eq!(said, CalledDamaged::NotYours, "{by}: {wrap:?}");
    }
    // This one is Bob's, and nobody has brought it yet.
    let said = bed.calls_damaged(BOBS_LAPTOP, &names_of_bob, 30);
    assert_eq!(said, CalledDamaged::NotThere);
    assert_eq!(digest(&bed), before);
}

/// Somebody has Alice's phone for an hour and calls every wrap damaged that it can open. Nothing goes away, he brings no other one, and her laptop
/// opens its own all the time. On the third day it leaves good ones: they come from the same laptop as the ones that he called damaged.
#[test]
fn a_thief_with_one_device_loses_no_key_for_anna() {
    let (mut bed, for_the_phone) = two_devices();
    let names = bed.names_key();
    let key_of = |bed: &Bed, by, to| bed.wrap(by, ALICE, WrapKind::MemberKey, 1, to);
    let for_the_laptop = key_of(&bed, ALICES_LAPTOP, ALICES_LAPTOP);
    let of_names = bed.wrap_of_names(ALICES_LAPTOP, &names, ALICE);
    let all = [&for_the_phone, &for_the_laptop, &of_names];
    let there = all.map(|wrap| bed.envelope_at(wrap));
    assert!(there.iter().all(Option::is_some));

    assert_eq!(
        all.map(|wrap| bed.calls_damaged(ALICES_PHONE, wrap, 20)),
        [
            CalledDamaged::Noted,
            CalledDamaged::NotYours,
            CalledDamaged::Noted
        ]
    );
    for his in [
        key_of(&bed, ALICES_PHONE, ALICES_PHONE),
        key_of(&bed, ALICES_PHONE, ALICES_LAPTOP),
        bed.wrap_of_names(ALICES_PHONE, &names, ALICE),
    ] {
        let taken = bed.brings_later(ALICES_PHONE, &his, 21);
        assert_eq!(taken, WrapAdded::AlreadyThere);
    }
    assert_eq!(all.map(|wrap| bed.envelope_at(wrap)), there);

    let good = bed.wrap_of_names(ALICES_LAPTOP, &names, ALICE);
    let taken = bed.brings_later(ALICES_LAPTOP, &good, 20 + 2 * A_DAY);
    assert_eq!(taken, WrapAdded::Stored);
    assert_eq!(bed.envelope_at(&of_names), Some(good.envelope));
}

/// "Sales" is a part of "Europe", so the key of "Europe" is sealed to the key of "Sales", and everybody in "Sales" opens the same wrap. Alice's phone
/// calls it damaged. Bob has the key, and yet he brings no other one: two members together could else take the key away from all the others.
/// Alice's laptop may, because she is the owner and could give "Europe" a new key at any time. It has sealed the one that lies there, so it waits for a day.
#[test]
fn two_members_together_replace_no_wrap_of_the_group() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let (sales, europe) = (group(1), group(2));
    let key = |group, number| Op::GroupRekey {
        group,
        keys: NextGroupKey {
            epoch: Epoch::FIRST,
            public: bed.seal_public(number),
        },
    };
    let below = Op::GroupCreate {
        group: sales,
        parent: Some(europe),
    };
    let first = [
        new_group(2),
        below,
        into_group(1, ALICE),
        into_group(1, BOB),
    ];
    let second = [key(sales, SALES), key(europe, EUROPE)];
    let signed = |op: &Op| says(ALICES_LAPTOP, op.clone());
    let first = first.iter().map(signed).collect();
    let second = second.iter().map(signed).collect();
    let change = bed.change(first, Vec::new(), 30);
    bed.must(AddsAs::Member, change, 30);
    let change = bed.change(second, Vec::new(), 31);
    bed.must(AddsAs::Member, change, 31);

    let to_sales = |bed: &Bed, by| bed.wrap_of_group(by, europe, EUROPE, SALES);
    let there = to_sales(&bed, ALICES_LAPTOP);
    let stored = bed.brings_later(ALICES_LAPTOP, &there, 40);
    assert_eq!(stored, WrapAdded::Stored);
    let said = bed.calls_damaged(ALICES_PHONE, &there, 41);
    assert_eq!(said, CalledDamaged::Noted);
    for by in [BOBS_LAPTOP, ALICES_PHONE] {
        let other = to_sales(&bed, by);
        let taken = bed.brings_later(by, &other, 42);
        assert_eq!(taken, WrapAdded::AlreadyThere, "from {by}");
    }
    assert_eq!(bed.envelope_at(&there), Some(there.envelope.clone()));
    let good = to_sales(&bed, ALICES_LAPTOP);
    let taken = bed.brings_later(ALICES_LAPTOP, &good, 43);
    assert_eq!(taken, WrapAdded::AlreadyThere);
    let taken = bed.brings_later(ALICES_LAPTOP, &good, 43 + 2 * A_DAY);
    assert_eq!(taken, WrapAdded::Stored);
}
