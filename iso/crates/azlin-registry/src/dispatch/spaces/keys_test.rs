//! Which keys a change has to bring.

use azlin_seams::Hash32;
use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, GrantTo, HistoryMode, Payer, RekeyReason, SpaceOp};
use azlin_wire::verbs::WhyUnsound;

use super::super::bed::*;
use super::super::Refused;
use super::*;

/// A new key goes to everybody who stays and to nobody else.
#[test]
fn a_new_key_comes_for_everybody_who_stays() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    bed.lets_in(person(DAVE), GrantRole::Viewer);
    bed.does(ALICE, revoke(person(DAVE)), Vec::new());
    let op = || rekey(2, UpTo::Nothing);
    let all = bed.keys_of(2);
    assert_eq!(all.len(), 4, "Alice, Bob, the group, and the old key");
    let whose = |bed: &Bed, id: KeyId| {
        let everybody = [person(ALICE), person(BOB), team_of(SALES)];
        let mut whose = everybody.into_iter();
        whose
            .find(|to| bed.key_of(to) == Some(id))
            .expect("one of them")
    };
    for left_out in 0..all.len() {
        let mut keys = all.clone();
        let key = keys.remove(left_out);
        let refused = bed.is_refused(ALICE, op(), keys);
        let expected = if key.kind == WrapKind::Older {
            no_link(1, 2)
        } else {
            no_key_for(&whose(&bed, key.recipient), key.recipient, 2)
        };
        assert_eq!(refused, Refused::Key(expected));
        // The same key a second time is one too many.
        let mut twice = all.clone();
        twice.push(key.clone());
        let refused = bed.is_refused(ALICE, op(), twice);
        let one_too_many = KeyRefused::NotNeeded { epoch: key.epoch };
        assert_eq!(refused, Refused::Key(one_too_many));
    }
    let mut and_dave = all.clone();
    and_dave.push(bed.key_for(&person(DAVE), 2));
    let refused = bed.is_refused(ALICE, op(), and_dave);
    let for_dave = KeyRefused::NotNeeded { epoch: epoch(2) };
    assert_eq!(refused, Refused::Key(for_dave));
    bed.does(ALICE, op(), all);
}

/// A folder has a link that is open to everybody who has it, and Bob is taken out. The new key comes for Alice alone: whoever has the link has the keys in
/// the link. If the group asked for a sealed key for the link, nobody could make one, and Bob would keep the only key of the folder.
#[test]
fn a_space_with_a_link_gets_a_new_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let link = Grantee::Capability(Hash32::from_bytes([0x11; 32]));
    let to_the_link = SpaceOp::Grant {
        to: GrantTo::Capability(Hash32::from_bytes([0x11; 32])),
        role: GrantRole::Viewer,
        cap_bytes: None,
        payer: Payer::Owner,
    };
    bed.does(ALICE, to_the_link, Vec::new());
    assert!(bed.list().grant(&link).is_none(), "no passkey signed it");
    bed.now += A_DAY;
    bed.does_the_regular_work();
    assert!(bed.list().grant(&link).is_some(), "the link is open");
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
    let keys = bed.keys_of(2);
    assert_eq!(keys.len(), 2, "Alice, and the old key");
    bed.does(ALICE, rekey(2, UpTo::Nothing), keys);
    assert_eq!(bed.numbers_for(&person(BOB)), [1]);
}

/// Bob left the team, and nobody has touched the list of the space since. The next key does not go to him.
#[test]
fn a_new_key_does_not_go_to_somebody_who_left_the_team() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let with_bob = bed.keys_of(2);
    bed.leaves(BOB);
    let refused = bed.is_refused(ALICE, rekey(2, UpTo::Nothing), with_bob);
    assert_eq!(refused, Refused::ReadOn(bed.places()));
    let without = bed.keys_of(2);
    bed.does(ALICE, rekey(2, UpTo::Nothing), without);
    assert_eq!(bed.numbers_for(&person(BOB)), [1]);
}

/// Bob's time in the group ends at midnight. The laptop made the key a minute before, and it comes a minute after. Bob still has the old key of the
/// group, so nothing new may be sealed to it. No entry says that his time is over: the laptop had read everything, and it has to try again.
#[test]
fn a_key_that_comes_after_a_right_has_ended_is_made_again() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Editor);
    let midnight = bed.now + 3_600;
    bed.ends_in_group(BOB, SALES, midnight);
    bed.now = midnight - 60;
    let made_before = bed.keys_of(2);
    assert_eq!(made_before.len(), 3, "Alice, the group, and the old key");
    bed.now = midnight + 60;
    let refused = bed.is_refused(ALICE, rekey(2, UpTo::Nothing), made_before);
    assert_eq!(refused, Refused::ReadOn(bed.places()));
    let made_after = bed.keys_of(2);
    assert_eq!(made_after.len(), 2, "Alice, and the old key");
    bed.does(ALICE, rekey(2, UpTo::Nothing), made_after);
    assert_eq!(bed.numbers_for(&team_of(SALES)), [1]);
}

/// The key of a group comes with the log of the team, where it is checked by other rules.
#[test]
fn a_key_of_another_kind_does_not_come_with_a_space() {
    let mut bed = Bed::new(HistoryMode::Full);
    let recipient = bed.key_of(&person(BOB)).expect("his key");
    let kinds = WrapKind::ALL.iter();
    for kind in kinds.filter(|kind| **kind != WrapKind::SpaceKey) {
        let key = wrapped(*kind, recipient, 1);
        let refused = bed.is_refused(ALICE, grant(person(BOB), GrantRole::Viewer), vec![key]);
        let not_needed = KeyRefused::NotNeeded { epoch: epoch(1) };
        assert_eq!(refused, Refused::Key(not_needed), "{kind:?}");
    }
}

/// The key of another space under the name of this one would lie in its rows, and Bob could open nothing with it.
#[test]
fn a_key_that_names_another_space_is_refused() {
    let mut bed = Bed::new(HistoryMode::Full);
    let mut key = bed.key_for(&person(BOB), 1);
    key.of = KeyOf::Space { space: OTHER_SPACE };
    let refused = bed.is_refused(ALICE, grant(person(BOB), GrantRole::Viewer), vec![key]);
    let other = KeyRefused::OfSomethingElse { epoch: epoch(1) };
    assert_eq!(refused, Refused::Key(other));
}

/// Everything about the message is right, and the envelope says something else. Nobody could open anything with it, and nobody would know why.
#[test]
fn a_key_whose_envelope_says_something_else_changes_nothing() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.gets_a_key(UpTo::Nothing);
    let op = || grant(person(BOB), GrantRole::Viewer);
    let right = bed.key_for(&person(BOB), 2);
    let with = |envelope| WrappedKey {
        envelope,
        ..right.clone()
    };
    let for_carol = bed.key_for(&person(CAROL), 2).envelope;
    let no_envelope = azlin_wire::values::Envelope::new(vec![1, 2, 3]).expect("three bytes");
    for (key, why, what) in [
        (
            with(bed.key_for(&person(BOB), 1).envelope),
            WhyUnsound::Context,
            "key 1 is inside",
        ),
        (
            with(for_carol),
            WhyUnsound::Recipient,
            "only Carol can open it",
        ),
        (
            sealed_by(DAVE, right.clone()),
            WhyUnsound::Signer,
            "Dave's laptop made it",
        ),
        (with(no_envelope), WhyUnsound::Suite, "it is no envelope"),
    ] {
        let refused = bed.is_refused(ALICE, op(), vec![key]);
        let wrong = Unsound {
            epoch: epoch(2),
            why,
        };
        assert_eq!(refused, Refused::Key(wrong.into()), "{what}");
    }
    bed.does(ALICE, op(), vec![right]);
}

/// The entry names the id of the new key. Alice's laptop drew another key 2 before, whose entry came too late, and sends the envelopes of that one.
#[test]
fn a_new_key_is_the_one_that_its_entry_names() {
    let mut bed = Bed::new(HistoryMode::Full);
    let keys = bed.keys_of(2);
    let another = SpaceOp::Rekey {
        epoch: epoch(2),
        key_id: id_of_key(77),
        reason: RekeyReason::Manual,
        after: UpTo::Nothing,
        ends: None,
        guests: None,
    };
    let refused = bed.is_refused(ALICE, another, keys.clone());
    let wrong = Unsound {
        epoch: epoch(2),
        why: WhyUnsound::Context,
    };
    assert_eq!(refused, Refused::Key(wrong.into()));
    bed.does(ALICE, rekey(2, UpTo::Nothing), keys);
}

/// Only the group "sales" manages the space, and Bob was taken out of it this morning. Nothing may be sealed to its old key, so a new key of the space would
/// be gone with Carol's laptop, and nobody could ever make the next one. It is refused until the group has its own new key.
#[test]
fn a_new_key_that_nobody_could_open_is_refused() {
    let mut bed = Bed::new(HistoryMode::Full);
    let sales = grant(team_of(SALES), GrantRole::Manager);
    bed.does(ALICE, sales, Vec::new());
    bed.now += A_DAY;
    bed.does_the_regular_work();
    bed.does(ALICE, revoke(person(ALICE)), Vec::new());
    bed.puts(BOB, SALES, false);

    let next = || rekey(2, UpTo::Nothing);
    let of_carol = |keys: Vec<WrappedKey>| -> Vec<WrappedKey> {
        let keys = keys.into_iter().map(|key| sealed_by(CAROL, key));
        keys.collect()
    };
    let only_the_link = of_carol(bed.keys_of(2));
    assert_eq!(only_the_link.len(), 1);
    let refused = bed.is_refused(CAROL, next(), only_the_link);
    let nobody = KeyRefused::NobodyOpens { epoch: epoch(2) };
    assert_eq!(refused, Refused::Key(nobody));

    bed.gives_a_group_its_key(SALES, 2);
    let keys = of_carol(bed.keys_of(2));
    assert_eq!(keys.len(), 2);
    bed.does(CAROL, next(), keys);
    assert_eq!(bed.numbers_for(&team_of(SALES)), [2]);
}
