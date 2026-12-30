//! What a server says to a change before the group hears of it.

use azlin_keys::Epoch;
use azlin_policy::PolicyPatch;
use azlin_regbase::{Again, ClientVersion};
use azlin_teamlog::{InviteSecret, Op, PolicyScope};
use azlin_wire::values::List;
use azlin_wire::verbs::{EntryAdded, TeamChange, WhyUnsound, WrapKind, WrappedKey};

use super::super::bed::*;
use super::super::refused::RuleSays;
use super::super::{AddsAs, NotAdded};
use super::{Stays, Unsound};

fn with_keys(change: &TeamChange, keys: Vec<WrappedKey>) -> TeamChange {
    TeamChange {
        keys: List::new(keys).expect("a few wraps"),
        ..change.clone()
    }
}

fn unsound(epoch: u32, why: WhyUnsound) -> Result<(), Stays> {
    Err(Stays::Unsound(Unsound {
        epoch: Epoch::new(epoch).expect("a number from 1 on"),
        why,
    }))
}

/// The first device of an account stands in no log yet, so its keys come out of its own entry. The next ones stand there.
#[test]
fn a_change_whose_keys_are_signed_by_its_device_goes_to_the_group() {
    let mut bed = Bed::empty();
    let first = bed.first_change(0);
    assert_eq!(bed.at_the_door(bed.first(), first.clone(), 0), Ok(()));
    bed.must(bed.first(), first, 0);

    let phone = bed.phone_comes(10);
    assert_eq!(bed.at_the_door(AddsAs::Member, phone.clone(), 10), Ok(()));
    bed.must(AddsAs::Member, phone, 10);
    let laptop = bed.laptop_goes(20);
    assert_eq!(bed.at_the_door(AddsAs::Member, laptop, 20), Ok(()));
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
        Err(Stays::Behind)
    );
}

/// Alice shuts out old programs, and by mistake every program that there is, her own one too. Nobody could work in the account any more, and
/// nobody could take the rule back.
#[test]
fn nobody_asks_for_a_newer_program_than_his_own() {
    let bed = Bed::open();
    let asks = |bed: &Bed, version: ClientVersion| {
        let patch = PolicyPatch {
            min_client: Some(version),
            ..PolicyPatch::default()
        };
        let op = Op::PolicySet {
            scope: PolicyScope::Account,
            patch,
        };
        let change = bed.change(vec![says(ALICES_LAPTOP, op)], Vec::new(), 5);
        bed.at_the_door(AddsAs::Member, change, 5)
    };
    assert_eq!(asks(&bed, PROGRAM), Ok(()));
    for newer in [ClientVersion::new(2, 1, 1), ClientVersion::new(999, 0, 0)] {
        let most = PROGRAM;
        assert_eq!(asks(&bed, newer), Err(Stays::OlderThanItsRule { most }));
    }
}

/// The first change of an account counts, and its answer gets lost. Nobody has a credential yet, so the laptop sends the same once more and
/// hears what it did not hear. Whoever sends another first change to this account goes nowhere, and the group does not hear of him.
#[test]
fn a_change_that_is_sent_again_is_answered_here() {
    let mut bed = Bed::empty();
    let first = bed.first_change(0);
    bed.must(bed.first(), first.clone(), 0);
    let (seq, hash) = bed.end.expect("the log has an entry");
    let added = EntryAdded {
        seq,
        hash,
        time: at(0),
        again: Again::Already,
    };
    let again = bed.at_the_door(bed.first(), first, 9);
    assert_eq!(again, Err(Stays::StandsThere(added)));

    let another = bed.change_after(
        None,
        vec![
            says(ALICES_LAPTOP, bed.genesis()),
            says(ALICES_LAPTOP, bed.ways(ALICE, ALICES_NEW_PAPER)),
        ],
        Vec::new(),
        5,
    );
    assert_eq!(
        bed.at_the_door(bed.first(), another, 9),
        Err(Stays::Refused(NotAdded::NotNewest { seq, hash }))
    );
}

/// Bob has the link of Alice. While he compares his key with her on the telephone, another entry comes in. His laptop hears where the log ends
/// now, and Alice signs along once more. Somebody who only knows the numbers of the account and of Bob hears nothing about the log, and neither
/// does somebody who names the account as if he opened it.
#[test]
fn only_who_belongs_to_the_account_hears_where_its_log_ends() {
    let mut bed = Bed::open();
    let invites = bed.change(vec![says(ALICES_LAPTOP, invitation())], Vec::new(), 10);
    bed.must(AddsAs::Member, invites, 10);
    let of_bob = bed.join(11);
    let guessed = {
        let mut orders = bed.join_orders();
        let Op::MemberJoin { secret, .. } = &mut orders[0].op else {
            panic!("the first order of Bob is his join");
        };
        *secret = InviteSecret([MALLORY; 32]);
        bed.change(orders, Vec::new(), 11)
    };
    let of_mallory = Bed::empty().first_change_of(MALLORY, 11);
    let another = bed.change(vec![says(ALICES_LAPTOP, new_group(1))], Vec::new(), 12);
    bed.must(AddsAs::Member, another, 12);

    let (seq, hash) = bed.end.expect("a log with entries");
    let cases = [
        (bed.invited(), of_bob, NotAdded::NotNewest { seq, hash }),
        (
            bed.invited(),
            guessed,
            NotAdded::Rules(RuleSays::Invitation),
        ),
        (
            bed.first(),
            of_mallory,
            NotAdded::Rules(RuleSays::NotItsNumber),
        ),
    ];
    for (by, change, says) in cases {
        let door = bed.at_the_door(by, change.clone(), 13);
        assert_eq!(door, Err(Stays::Refused(says)));
        assert_eq!(bed.refused(by, change, 13), says);
    }
}
