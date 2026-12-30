//! What a server says to a change before the group hears of it.

use azlin_keys::Epoch;
use azlin_wire::values::List;
use azlin_wire::verbs::{TeamChange, WhyUnsound, WrapKind, WrappedKey};

use super::super::bed::*;
use super::super::AddsAs;
use super::{AtTheDoor, Unsound};

fn with_keys(change: &TeamChange, keys: Vec<WrappedKey>) -> TeamChange {
    TeamChange {
        keys: List::new(keys).expect("a few wraps"),
        ..change.clone()
    }
}

fn unsound(epoch: u32, why: WhyUnsound) -> AtTheDoor {
    AtTheDoor::Unsound(Unsound {
        epoch: Epoch::new(epoch).expect("a number from 1 on"),
        why,
    })
}

/// The first device of an account stands in no log yet, so its keys come out of its own entry. The next ones stand there.
#[test]
fn a_change_whose_keys_are_signed_by_its_device_goes_to_the_group() {
    let mut bed = Bed::empty();
    let first = bed.first_change(0);
    assert_eq!(
        bed.at_the_door(bed.first(), first.clone(), 0),
        AtTheDoor::Fine
    );
    bed.must(bed.first(), first, 0);

    let phone = bed.phone_comes(10);
    assert_eq!(
        bed.at_the_door(AddsAs::Member, phone.clone(), 10),
        AtTheDoor::Fine
    );
    bed.must(AddsAs::Member, phone, 10);
    let laptop = bed.laptop_goes(20);
    assert_eq!(bed.at_the_door(AddsAs::Member, laptop, 20), AtTheDoor::Fine);
}

/// Mallory has a key that Alice's laptop is to have sealed, with her own signature under it. The order compares only what the key says on its
/// outside, and that is right. So this is the only place that finds her.
#[test]
fn a_key_with_the_signature_of_somebody_else_does_not_come_to_the_group() {
    let bed = Bed::open();
    let right = bed.phone_comes(10);
    let forged = bed.wrap_signed(
        ALICES_LAPTOP,
        MALLORY,
        ALICE,
        WrapKind::MemberKey,
        1,
        ALICES_PHONE,
    );
    assert_eq!(
        bed.at_the_door(AddsAs::Member, with_keys(&right, vec![forged]), 10),
        unsound(1, WhyUnsound::Signature)
    );
    // Her own device has sealed it, and says so.
    let by_mallory = bed.wrap(MALLORY, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    assert_eq!(
        bed.at_the_door(AddsAs::Member, with_keys(&right, vec![by_mallory]), 10),
        unsound(1, WhyUnsound::Signer)
    );
}

/// One wrong key among many: the change goes nowhere, whatever place the key has.
#[test]
fn every_key_of_a_change_is_looked_at() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let right = bed.laptop_goes(20);
    let all = right.keys.as_slice();
    for place in 0..all.len() {
        let wrong = |(at, wrap): (usize, &WrappedKey)| {
            if at == place {
                bed.no_envelope(wrap.of, wrap.kind, ALICES_PHONE)
            } else {
                wrap.clone()
            }
        };
        let keys = all.iter().enumerate().map(wrong).collect();
        assert_eq!(
            bed.at_the_door(AddsAs::Member, with_keys(&right, keys), 20),
            unsound(1, WhyUnsound::Suite),
            "place {place}"
        );
    }
}

/// Bob has joined at another server a second ago, and this one has not read it yet. It does not say "wrong", because Bob would believe that.
#[test]
fn a_server_that_does_not_know_the_device_yet_says_that_it_is_behind() {
    let bed = Bed::open();
    let of_bob = bed.wrap(BOBS_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
    let change = bed.change(vec![says(BOBS_LAPTOP, new_group(1))], vec![of_bob], 5);
    assert_eq!(
        bed.at_the_door(AddsAs::Member, change, 5),
        AtTheDoor::Behind
    );
}
