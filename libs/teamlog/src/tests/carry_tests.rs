//! Tests of an order that several people signed and that comes into the log later, inside an entry of one of them
//! (`carry.rs`).
//!
//! The cast is the one of [`universe`]: two people sign an order about an admin. The owners are 1 and 2, the admins 3 and 4,
//! and member 40 belongs to no group. As a rule 1 and 3 sign that 40 becomes an admin, and 1 has a second device, 11.
//!
//! Implements planning/architecture.md section 5.9 (`order_carry`).

use std::collections::BTreeSet;

use azlin_chain::{ChainRefusal, RefusalClass};
use azlin_policy::PolicyPatch;
use azlin_regbase::Place;
use azlin_seams::{AccountId, AccountKind, ChainSeq, FakeSets, Hash48, RestoreEpoch, Stamp};

use super::kit::{
    account, along, at, carry_op, delegate_key, device, device_add_op, device_remove_op,
    genesis_op, group, hash, key, member, passkeys_op,
};
use super::signed::{
    invite_op, join_op, newest, sign_with, trusted, universe, unseen, Shape, SignedKit,
};
use super::waits_tests::{asked, ends, everybody_reads_the_same, notes, waits};
use crate::admit::{if_sent, Goes, IfSent, Invalid, Refusal, MAX_AHEAD};
use crate::carry::{CarriedOrder, LastDay, MOST_ROWS};
use crate::codec::entry_bytes;
use crate::decode::{DecodedEntry, NotAnEntry};
use crate::members::MemberState;
use crate::ops::{EntitlementState, EntitlementVersion, Op, OpName, PolicyScope};
use crate::order::A_DAY;
use crate::proposal::{RawEntry, Signer};
use crate::replay::{replay, replay_stored};
use crate::roles::Role;
use crate::state::TeamState;
use crate::verify::verify_signatures;
use crate::waiting::WaitEnd;

/// The person whom most orders here are about.
const CAROL: u8 = 40;

fn becomes(role: Role, n: u8) -> Op {
    Op::MemberRole {
        member: member(n),
        role,
        admin_scope: None,
    }
}

/// 1 and 3 sign that Carol becomes an admin. Both had a finger on their passkey, so it counts at once.
pub(super) fn signed_by_two(kit: &SignedKit) -> RawEntry {
    kit.entry_by(1, &[3], becomes(Role::Admin, CAROL))
}

/// The device `by` puts this order into an entry of its own, behind the newest one.
pub(super) fn carried(kit: &SignedKit, by: u8, order: &RawEntry) -> RawEntry {
    let Signer::Device(first) = order.signer else {
        panic!("no device has signed this order first");
    };
    let op = carry_op(&order.preimage);
    let entry = kit.entry(Signer::Device(device(by)), op, &[], order.sealed.clone());
    let first = (along(first.as_bytes()[0]), order.sig.clone());
    RawEntry {
        cosigs: std::iter::once(first).chain(order.cosigs.clone()).collect(),
        passkeys: order.passkeys.clone(),
        ..entry
    }
}

/// Somebody else writes into the log.
fn a_trainee_is_invited(kit: &mut SignedKit) {
    kit.must(2, invite_op(60, &[]));
}

/// The newest entry of the log.
pub(super) fn newest_place(kit: &SignedKit) -> Place {
    let head = kit.state.head().expect("a log with entries");
    Place {
        seq: head.seq,
        hash: head.hash,
        restores: kit.state.tip().epoch(),
    }
}

fn role_of(state: &TeamState, n: u8) -> Role {
    state.member(&member(n)).expect("a member").role
}

fn no_signer(role: Option<Role>) -> Result<(), Refusal> {
    Err(Refusal::RoleMaySignNo {
        op: OpName::OrderCarry,
        role,
    })
}

/// Lets time pass until the next entry has exactly this stamp.
fn wait_until(kit: &mut SignedKit, then: Stamp) {
    let missing = then.elapsed_since(kit.stamp()).expect("a later time");
    kit.advance(missing.as_secs());
    assert_eq!(kit.stamp(), then);
}

// ---- it counts -----------------------------------------------------------------------------------------------

#[test]
fn the_second_signature_counts_although_others_wrote_in_between() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    kit.must(7, notes());
    // At the place that it names there is no room any more.
    assert!(matches!(kit.verdict(&order), Err(Refusal::Chain(_))));

    let effects = kit.must_push(carried(&kit, 3, &order));
    assert_eq!(role_of(&kit.state, CAROL), Role::Admin);
    // Everybody hears of the order, and nobody of how it came.
    let told: Vec<OpName> = effects.notices.iter().map(|notice| notice.op).collect();
    assert_eq!(told, [OpName::MemberRole]);
    everybody_reads_the_same(&kit);
}

/// What an entry of the log says to whoever shows it.
#[test]
fn an_entry_says_the_order_in_it_and_who_gave_it() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    let by_itself = order.order_in_it();
    assert_eq!((by_itself.op, by_itself.hash), (&order.op, order.hash));
    a_trainee_is_invited(&mut kit);
    let entry = carried(&kit, 3, &order);
    assert_ne!(entry.signer, order.signer);
    assert_eq!(entry.order_in_it(), by_itself);
    assert_eq!(entry.op.order_in_it(), &order.op);
}

/// Without a finger on a passkey the order waits for a day. The day begins when it is in the log, and whoever stops it names
/// the entry that carries it.
#[test]
fn an_order_waits_from_the_moment_in_which_it_is_carried() {
    let mut kit = universe();
    let order = unseen(signed_by_two(&kit));
    kit.advance(3_600);
    a_trainee_is_invited(&mut kit);
    let stamp = kit.stamp();
    let effects = kit.must_push(carried(&kit, 1, &order));
    assert_eq!(waits(&effects), Some(A_DAY));
    let place = asked(&effects);
    assert_eq!(place, newest_place(&kit));
    let waiting = kit.state.waiting().next().expect("it waits");
    assert_eq!(waiting.asked_at, stamp);
    assert_eq!(waiting.order, order.op);

    let mut stopped = kit.clone();
    stopped.must(4, Op::Stop { entry: place });
    stopped.wait(A_DAY);
    assert_eq!(role_of(&stopped.state, CAROL), Role::Member);
    everybody_reads_the_same(&stopped);

    let over = kit.wait(A_DAY);
    assert_eq!(ends(&over), [WaitEnd::Counts]);
    assert_eq!(role_of(&kit.state, CAROL), Role::Admin);
    everybody_reads_the_same(&kit);
}

// ---- it ends -------------------------------------------------------------------------------------------------

#[test]
fn an_order_ends_when_its_person_changed_meanwhile() {
    let stricter = PolicyPatch {
        browser_devices: Some(false),
        ..PolicyPatch::none()
    };
    // What happens in between, who signs that, and with whom.
    let changes: [(&str, u8, &[u8], Op); 6] = [
        (
            "Carol has a new passkey",
            CAROL,
            &[],
            passkeys_op(CAROL, &[CAROL, 41]),
        ),
        (
            "Carol has a new device",
            CAROL,
            &[],
            device_add_op(CAROL, 90),
        ),
        (
            "the second signer has a new passkey",
            3,
            &[],
            passkeys_op(3, &[3, 33]),
        ),
        (
            "a device of the first signer goes",
            1,
            &[],
            device_remove_op(11),
        ),
        (
            "other rules hold",
            2,
            &[4],
            Op::PolicySet {
                scope: PolicyScope::Account,
                patch: stricter,
            },
        ),
        (
            "a group has a new place",
            2,
            &[4],
            Op::GroupMove {
                group: group(3),
                new_parent: group(1),
            },
        ),
    ];
    for (what, by, along, op) in changes {
        let mut kit = universe();
        let order = signed_by_two(&kit);
        kit.must_with(by, along, op);
        let entry = newest_place(&kit);
        a_trainee_is_invited(&mut kit);
        let late = carried(&kit, 3, &order);
        assert_eq!(
            kit.verdict(&late),
            Err(Refusal::ChangedSince { entry }),
            "{what}"
        );
    }
}

/// Nobody writes an entry when a wait is over. It is a change all the same.
#[test]
fn an_order_ends_when_a_wait_about_its_person_is_over() {
    let mut kit = universe();
    let earlier = kit.entry_by(2, &[4], becomes(Role::Admin, CAROL));
    let effects = kit.must_push(unseen(earlier));
    let place = asked(&effects);
    kit.advance(A_DAY.as_secs() - 3_600);
    let order = kit.entry_by(
        1,
        &[3],
        Op::MemberSuspend {
            member: member(CAROL),
        },
    );
    let mut early = kit.clone();
    a_trainee_is_invited(&mut early);
    assert_eq!(early.verdict(&carried(&early, 1, &order)), Ok(()));

    kit.advance(3_600);
    // Before anybody else has written, the order is the next entry, and it goes in as today. A carried one does not.
    assert_eq!(kit.verdict(&order), Ok(()));
    assert_eq!(
        kit.verdict(&carried(&kit, 1, &order)),
        Err(Refusal::ChangedSince { entry: place })
    );
    a_trainee_is_invited(&mut kit);
    assert_eq!(role_of(&kit.state, CAROL), Role::Admin);
    assert_eq!(
        kit.verdict(&carried(&kit, 1, &order)),
        Err(Refusal::ChangedSince { entry: place })
    );

    // Whoever signs after the end of that wait knew it.
    let order = kit.entry_by(
        1,
        &[3],
        Op::MemberSuspend {
            member: member(CAROL),
        },
    );
    kit.must(7, notes());
    kit.must_push(carried(&kit, 3, &order));
    assert_eq!(
        kit.state.member(&member(CAROL)).map(|carol| carol.state),
        Some(MemberState::Suspended)
    );
    everybody_reads_the_same(&kit);
}

#[test]
fn after_a_day_both_sign_again() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    let last = order.at.checked_add(A_DAY).expect("a time");
    a_trainee_is_invited(&mut kit);
    wait_until(&mut kit, last);
    assert_eq!(kit.verdict(&carried(&kit, 3, &order)), Ok(()));
    kit.advance(1);
    assert_eq!(
        kit.verdict(&carried(&kit, 3, &order)),
        Err(Refusal::OrderTooOld)
    );
    // After two more entries the log does not know the place any more that the order names.
    a_trainee_is_invited_again(&mut kit);
    kit.advance(A_DAY.as_secs());
    kit.must(7, notes());
    kit.must(7, notes());
    assert_eq!(
        kit.verdict(&carried(&kit, 3, &order)),
        Err(Refusal::OrderTooOld)
    );
}

/// A thousand entries have come in one hour. The log does not know any more what stood before them.
#[test]
fn after_a_thousand_entries_both_sign_again() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    let first = newest_place(&kit).seq.get();
    let in_the_state = |kit: &mut SignedKit, how_many: usize| {
        for n in 1..=how_many as u64 {
            let place = Place {
                seq: ChainSeq::new(first + n),
                hash: hash(1),
                restores: RestoreEpoch::ZERO,
            };
            let stamp = kit.state.tip().last_at().expect("a time");
            kit.state
                .last_day
                .note_entry(place, stamp, hash(2), BTreeSet::new());
        }
    };
    // With the invitation and the entry before the order there are exactly a thousand.
    let mut almost = kit.clone();
    in_the_state(&mut almost, MOST_ROWS - 2);
    assert_eq!(almost.verdict(&carried(&almost, 3, &order)), Ok(()));
    in_the_state(&mut kit, MOST_ROWS - 1);
    assert_eq!(
        kit.verdict(&carried(&kit, 3, &order)),
        Err(Refusal::OrderTooOld)
    );
}

fn a_trainee_is_invited_again(kit: &mut SignedKit) {
    kit.must(2, invite_op(61, &[]));
}

/// The clock of the first signer is wrong by half an hour. An entry with that time is refused too.
#[test]
fn an_order_from_the_future_does_not_count() {
    let mut kit = universe();
    let ahead = |seconds: u64| {
        let limit = kit.stamp().checked_add(MAX_AHEAD).expect("a time");
        let claimed = Stamp::from_secs(limit.as_secs() + seconds);
        let shape = Shape {
            at: Some(claimed),
            ..Shape::default()
        };
        // Its passkeys answered to the other time.
        let order = unseen(kit.reshape(&signed_by_two(&kit), shape));
        (claimed, order)
    };
    // The next entry comes ten seconds later, so both limits are ten seconds later as well.
    let ((_, just_right), (claimed, too_far)) = (ahead(10), ahead(11));
    a_trainee_is_invited(&mut kit);
    assert_eq!(kit.verdict(&carried(&kit, 1, &just_right)), Ok(()));
    assert_eq!(
        kit.verdict(&carried(&kit, 1, &too_far)),
        Err(Refusal::SignedAhead {
            signed: claimed,
            stamp: kit.stamp()
        })
    );
}

#[test]
fn an_order_from_before_a_restore_does_not_count() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    let not_of_this_log = Err(Refusal::NotOfThisLog);
    let mut restored = kit.clone();
    restored.state.tip.raise_floor(RestoreEpoch::new(1));
    let late = carried(&restored, 3, &order);
    assert_eq!(restored.verdict(&late), not_of_this_log);

    // Nor does one of another account, behind another entry, or behind one that does not exist yet.
    let shapes = [
        Shape {
            account: Some(AccountId::from_bytes([0x11; 16])),
            ..Shape::default()
        },
        Shape {
            prev: Some(hash(0x99)),
            ..Shape::default()
        },
        Shape {
            seq: Some(ChainSeq::new(newest_place(&kit).seq.get() + 2)),
            ..Shape::default()
        },
    ];
    for shape in shapes {
        let other = unseen(kit.reshape(&order, shape));
        let verdict = kit.verdict(&carried(&kit, 3, &other));
        assert_eq!(verdict, not_of_this_log, "{shape:?}");
    }
}

// ---- once ----------------------------------------------------------------------------------------------------

#[test]
fn an_order_counts_once_by_itself_or_carried() {
    let kit = universe();
    let order = signed_by_two(&kit);

    let mut by_itself = kit.clone();
    by_itself.must_push(order.clone());
    let entry = newest_place(&by_itself);
    a_trainee_is_invited(&mut by_itself);
    let again = carried(&by_itself, 3, &order);
    let counted = |entry| Err(Refusal::CountedAlready { entry });
    assert_eq!(by_itself.verdict(&again), counted(entry));

    let mut carried_once = kit;
    a_trainee_is_invited(&mut carried_once);
    carried_once.must_push(carried(&carried_once, 1, &order));
    let entry = newest_place(&carried_once);
    // Carol is no admin any more, and the old order does not make her one again.
    carried_once.must_with(2, &[4], becomes(Role::Member, CAROL));
    for by in [1, 3] {
        let again = carried(&carried_once, by, &order);
        assert_eq!(carried_once.verdict(&again), counted(entry), "device {by}");
    }
    assert!(matches!(
        carried_once.verdict(&order),
        Err(Refusal::Chain(_))
    ));
}

/// An order that somebody has stopped had its turn.
#[test]
fn an_order_that_was_stopped_is_not_carried_again() {
    let mut kit = universe();
    let order = unseen(signed_by_two(&kit));
    a_trainee_is_invited(&mut kit);
    let effects = kit.must_push(carried(&kit, 3, &order));
    let entry = asked(&effects);
    kit.must(4, Op::Stop { entry });
    assert_eq!(
        kit.verdict(&carried(&kit, 3, &order)),
        Err(Refusal::CountedAlready { entry })
    );
}

/// Both see that somebody else was faster, and both devices do the same about it in the same second.
#[test]
fn both_signers_carry_the_order_at_once_and_it_counts_once() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    let (of_1, of_3) = (carried(&kit, 1, &order), carried(&kit, 3, &order));
    kit.must_push(of_1);
    let entry = newest_place(&kit);
    assert!(matches!(kit.verdict(&of_3), Err(Refusal::Chain(_))));
    // The device reads on and makes its entry anew, as after every other entry that was faster.
    let again = carried(&kit, 3, &order);
    let why = kit.verdict(&again).expect_err("it counts once");
    assert_eq!(why, Refusal::CountedAlready { entry });
    assert_eq!(why.class(), RefusalClass::Refuse, "and it is no alarm");
    everybody_reads_the_same(&kit);
}

// ---- who, and with what --------------------------------------------------------------------------------------

#[test]
fn nobody_else_brings_in_a_signed_order() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    // The admin 4 has read it and has not signed it. Member 7 has found it in a chat.
    assert_eq!(
        kit.verdict(&carried(&kit, 4, &order)),
        no_signer(Some(Role::Admin))
    );
    assert_eq!(
        kit.verdict(&carried(&kit, 7, &order)),
        no_signer(Some(Role::Member))
    );
    // He puts his own signature beside it. Nobody has asked for that one.
    let mut with_his = order.clone();
    with_his
        .cosigs
        .push((along(7), sign_with(7, &order.preimage)));
    assert_eq!(
        kit.verdict(&carried(&kit, 7, &with_his)),
        no_signer(Some(Role::Member))
    );
    // Nor does an admin whose signature the order does not need: everybody can put one beside a text that he has found.
    let suspends = Op::MemberSuspend {
        member: member(CAROL),
    };
    let one_is_enough = kit.entry_by(1, &[3], suspends);
    kit.must(7, notes());
    assert_eq!(
        kit.verdict(&carried(&kit, 3, &one_is_enough)),
        no_signer(Some(Role::Admin))
    );
    assert_eq!(kit.verdict(&carried(&kit, 1, &one_is_enough)), Ok(()));
    // Whoever has signed does it from any of his devices.
    for by in [1, 11, 3] {
        assert_eq!(kit.verdict(&carried(&kit, by, &order)), Ok(()), "{by}");
    }
    // A service has no device.
    let by_a_service = kit.entry(Signer::PaymentsKey, carry_op(&order.preimage), &[], None);
    assert_eq!(kit.verdict(&by_a_service), no_signer(None));
}

/// The order of the key of a program has no signer who could carry it.
#[test]
fn an_order_of_a_program_is_not_carried() {
    let mut kit = universe();
    let gives = Op::Delegate {
        key: delegate_key(50),
        ops: BTreeSet::from([OpName::MemberSuspend]),
        expires: None,
    };
    kit.must_with(1, &[2], gives);
    let suspends = Op::MemberSuspend {
        member: member(CAROL),
    };
    let order = kit.entry(Signer::DelegateKey(key(50)), suspends, &[], None);
    a_trainee_is_invited(&mut kit);
    let entry = kit.entry_by(1, &[], carry_op(&order.preimage));
    assert_eq!(kit.verdict(&entry), no_signer(None));
}

/// Nobody signs which signatures stand beside an entry. Whoever hands it on can leave some out, and then it does not hold.
#[test]
fn a_carried_order_needs_the_signatures_of_the_order() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    let good = carried(&kit, 3, &order);
    assert_eq!(kit.verdict(&good), Ok(()));
    let changed = |change: &dyn Fn(&mut RawEntry)| {
        let mut entry = good.clone();
        change(&mut entry);
        kit.verdict(&entry)
    };
    let bad = Err(Refusal::BadSignature);
    let without_the_first = changed(&|entry| drop(entry.cosigs.remove(0)));
    assert_eq!(without_the_first, bad);
    let without_the_second = changed(&|entry| {
        entry.cosigs.pop();
        entry.passkeys.clear();
    });
    assert_eq!(
        without_the_second,
        Err(Refusal::QuorumShort { have: 1, need: 2 })
    );
    // They are over the order and not over the entry around it, and with the entry it is the other way.
    let over_the_entry = changed(&|entry| {
        let entry_bytes = entry.preimage.clone();
        entry.cosigs[1].1 = sign_with(3, &entry_bytes);
    });
    assert_eq!(over_the_entry, bad);
    assert_eq!(
        changed(&|entry| entry.sig = sign_with(3, &order.preimage)),
        bad
    );
    // The passkeys have answered to the order.
    let to_the_entry = changed(&|entry| {
        let seen = super::signed::seen_by(entry.clone(), &[1, 3]);
        entry.passkeys = seen.passkeys;
    });
    assert!(matches!(to_the_entry, Err(Refusal::Passkey(_))));
}

/// The sealed names are signed with the order, so whoever carries it cannot put other ones beside it.
#[test]
fn the_names_of_an_order_come_along_with_it() {
    let mut kit = universe();
    let named = |name: u8| {
        let op = Op::GroupRename { group: group(4) };
        kit.entry(Signer::Device(device(1)), op, &[], Some(vec![name; 8]))
    };
    let (order, other) = (named(1), named(2));
    a_trainee_is_invited(&mut kit);
    let good = carried(&kit, 1, &order);
    assert_eq!(kit.verdict(&good), Ok(()));
    let renamed = RawEntry {
        sealed: other.sealed.clone(),
        ..order
    };
    assert_eq!(
        kit.verdict(&carried(&kit, 1, &renamed)),
        Err(Refusal::Invalid(Invalid::Args(
            "an entry has the names of the order that it carries"
        )))
    );
}

#[test]
fn some_orders_go_in_by_themselves_only() {
    let kit = universe();
    let read = |signer: Signer, op: Op| {
        let order = DecodedEntry {
            account: account(),
            seq: ChainSeq::new(5),
            prev: hash(9),
            at: at(1_000),
            epoch: RestoreEpoch::ZERO,
            signer,
            op,
            names: None,
        };
        let bytes = entry_bytes(&order).expect("a short entry");
        CarriedOrder::read(&bytes).map(|read| read.says().op.name())
    };
    let phone = Signer::Device(device(1));
    assert_eq!(read(phone, notes()), Ok(OpName::App));
    let paid = Op::Entitlement {
        version: EntitlementVersion(1),
        state: EntitlementState::Active,
        quota: azlin_seams::ByteCount::gib(1),
        seats: 3,
    };
    let inside_another = carry_op(&signed_by_two(&kit).preimage);
    for (signer, op) in [
        (phone, genesis_op(AccountKind::Team)),
        (Signer::Device(device(60)), join_op(60, 60)),
        (Signer::PaymentsKey, paid),
        (phone, inside_another),
    ] {
        let name = op.name();
        assert_eq!(read(signer, op), Err(NotAnEntry), "{name}");
    }
    assert_eq!(CarriedOrder::read(b"no entry"), Err(NotAnEntry));
}

// ---- everybody says the same ---------------------------------------------------------------------------------

fn entries_of(kit: &SignedKit) -> (Vec<RawEntry>, Vec<Stamp>) {
    kit.log.iter().cloned().unzip()
}

fn read_from_the_start(
    entries: &[RawEntry],
    stamps: &[Stamp],
) -> Result<TeamState, (usize, Refusal)> {
    let start = TeamState::empty(account());
    let decoder = &crate::codec::EntryCodec;
    let head = newest(stamps);
    replay(start, entries, &FakeSets, &trusted(), decoder, stamps, head)
}

/// Whoever reads the log for the first time a month later sees the same as those who were there: which orders came in, which
/// waited, and what the last day looks like.
#[test]
fn a_fresh_reader_of_the_log_says_the_same() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    a_trainee_is_invited(&mut kit);
    kit.must_push(carried(&kit, 3, &order));
    kit.advance(3_600);
    let demotes = unseen(kit.entry_by(2, &[4], becomes(Role::Member, CAROL)));
    kit.must(7, notes());
    kit.must_push(carried(&kit, 4, &demotes));
    kit.advance(2 * A_DAY.as_secs());
    kit.must(7, notes());

    let (entries, stamps) = entries_of(&kit);
    let read = read_from_the_start(&entries, &stamps).expect("a sound log");
    assert_eq!(read, kit.state);
    assert_eq!(read.state_hash(), kit.state.state_hash());
    // A server that starts again does not check the signatures a second time.
    let stored = replay_stored(TeamState::empty(account()), &entries, &stamps);
    assert_eq!(
        stored.map(|state| state.state_hash()),
        Ok(read.state_hash())
    );
    // Two readers who differ in one row of the last day do not have the same hash.
    let mut other = read.clone();
    other.last_day = LastDay::default();
    assert_ne!(other.state_hash(), read.state_hash());
}

/// Somebody has stolen the key of the servers and signs a new head whenever he likes. Member 7 was taken out while the order
/// was on its way, and he wants to be in again.
///
/// The devices of the two who signed the order did not know of his removal. The entry that carries the order names the hash of
/// the one before it all the same, and so it holds the removal in its place.
#[test]
fn a_stolen_group_key_cannot_leave_out_what_stands_before_a_carried_order() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    // An entry of 7 for the place where his removal will stand. The servers have it, and they have never shown it.
    let kept_back = kit.entry_by(7, &[], notes());
    kit.must(2, Op::MemberRemove { member: member(7) });
    let removal = kit.log.len() - 1;
    kit.must_push(carried(&kit, 3, &order));
    let (entries, stamps) = entries_of(&kit);
    assert!(read_from_the_start(&entries, &stamps).is_ok());

    let (mut without, mut times) = (entries.clone(), stamps.clone());
    without.remove(removal);
    times.remove(removal);
    let gap = read_from_the_start(&without, &times).expect_err("an entry is missing");
    assert_eq!(gap.0, removal);
    assert!(matches!(gap.1, Refusal::Chain(ChainRefusal::Gap { .. })));

    let mut replaced = entries;
    replaced[removal] = kept_back;
    let other = read_from_the_start(&replaced, &stamps).expect_err("another entry");
    assert_eq!(other.0, removal + 1, "the entry that carries the order");
    assert!(matches!(
        other.1,
        Refusal::Chain(ChainRefusal::WrongPrev { .. })
    ));
}

/// What a device says to the people who sign, before anybody sends the order.
#[test]
fn a_device_says_how_an_order_would_go_in() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    let alone = kit.entry_by(1, &[], becomes(Role::Admin, CAROL));
    let asks = |kit: &SignedKit, order: &RawEntry| -> Result<IfSent, Refusal> {
        let state = kit.settled();
        let proposal = verify_signatures(&state, order, &FakeSets, &trusted(), kit.decoder())?;
        if_sent(&state, &proposal, kit.stamp())
    };
    let goes = |kit: &SignedKit, order: &RawEntry| asks(kit, order).map(|sent| sent.goes);
    assert_eq!(goes(&kit, &order), Ok(Goes::ByItself));
    a_trainee_is_invited(&mut kit);
    let sent = asks(&kit, &order).expect("it can be carried");
    assert_eq!(sent.goes, Goes::Carried);
    assert_eq!(role_of(&sent.after, CAROL), Role::Admin);
    // The second person is asked although somebody was faster.
    let short = Refusal::QuorumShort { have: 1, need: 2 };
    assert_eq!(goes(&kit, &alone), Err(short));
    // An order that waits stands in the copy under its own hash.
    let waits = asks(&kit, &unseen(order.clone())).expect("it waits");
    let found = waits.after.waiting().map(|waiting| waiting.place.hash);
    assert_eq!(found.collect::<Vec<Hash48>>(), [order.hash]);

    // What it says is what the servers say.
    kit.must_push(carried(&kit, 3, &order));
    let entry = newest_place(&kit);
    assert_eq!(goes(&kit, &order), Err(Refusal::CountedAlready { entry }));
    // An entry that cannot be carried is late, as before.
    kit.must(1, invite_op(62, &[]));
    let joins = kit.entry(Signer::Device(device(62)), join_op(62, 62), &[1], None);
    kit.must(7, notes());
    assert!(matches!(goes(&kit, &joins), Err(Refusal::Chain(_))));
}

/// The state keeps the entries of a day, the newest one before it, and never more than a thousand.
#[test]
fn the_last_day_has_an_end() {
    let place = |n: u64| Place {
        seq: ChainSeq::new(n),
        hash: hash(1),
        restores: RestoreEpoch::ZERO,
    };
    let kept = |day: &LastDay| -> Vec<u64> { day.rows().map(|row| row.place.seq.get()).collect() };
    let mut day = LastDay::default();
    let most = MOST_ROWS as u64;
    for n in 0..most + 200 {
        day.note_entry(place(n), at(n), hash(2), BTreeSet::new());
    }
    assert_eq!(kept(&day), (200..most + 200).collect::<Vec<u64>>());

    let last = most + 199;
    let day_after = last + A_DAY.as_secs();
    // Exactly a day later the last entry still belongs to the day, and the one before it is the newest older one.
    day.note_wait_over(place(3), at(day_after), BTreeSet::new());
    assert_eq!(kept(&day), [last - 1, last, 3]);
    day.note_entry(place(last + 1), at(day_after + 1), hash(2), BTreeSet::new());
    assert_eq!(kept(&day), [last, 3, last + 1]);
}
