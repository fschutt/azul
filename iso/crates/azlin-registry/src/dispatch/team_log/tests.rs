//! What a change of the team log writes, and when nothing of it is written.

use std::collections::BTreeSet;

use azlin_contract::ReadOnlyWhy;
use azlin_regbase::{AccountId, Again, DeviceId, SpaceId, Way};
use azlin_seams::{AccountKind, ChainSeq, Epoch, Hash48};
use azlin_teamlog::{note_hash, Op, Role};
use azlin_wire::values::{List, SealedNote, Setting};
use azlin_wire::verbs::{EntryAdded, KeyOf, TeamChange, WrapKind, WrapPlace, WrappedKey};

use super::due::Contradicts;
use super::keys::KeyRefused;
use super::refused::{Apart, InvitationSays, RuleSays};
use super::state::TeamStates;
use super::{takes_out_only, AddsAs, NotAdded, RecentTeams, TeamLogCmd, TeamLogReply};
use crate::apply::refusal_defects;
use crate::canon::{from_slice, to_vec};
use crate::check::AccountSays;
use crate::digest::registry_digest;
use crate::dispatch::Command;
use crate::entries::{EntryKey, LogMark, LogOf};
use crate::error::{ApplyError, StoreError};
use crate::rows::{AccountState, DeviceState, Holds, MemberState};
use crate::store::{Change, RegistryRead};
use crate::team_rows::{TeamKeyOf, TeamRowKey};
use crate::testkit::{filler_keys, FaultyRead};

#[path = "bed_test.rs"]
mod bed;
use bed::*;

fn entry_at(bed: &Bed, seq: u64) -> Option<Hash48> {
    let key = EntryKey {
        log: LogOf::Team,
        seq: ChainSeq::new(seq),
    };
    let row = bed.fx.reg.log_entry(&bed.account, &key);
    row.expect("the store answers").map(|row| row.hash)
}

fn mark(bed: &Bed) -> LogMark {
    let mark = bed.fx.reg.log_mark(&bed.account, &LogOf::Team);
    mark.expect("the store answers")
        .expect("a log with an entry")
}

fn device_state(bed: &Bed, number: u8) -> Option<DeviceState> {
    let row = bed.fx.reg.device(&device(number));
    row.expect("the store answers").map(|row| row.state)
}

fn role(bed: &Bed, number: u8) -> Option<(Role, MemberState)> {
    let row = bed.fx.reg.member(&bed.account, &member(number));
    row.expect("the store answers")
        .map(|row| (row.role, row.state))
}

fn has_group(bed: &Bed, number: u8) -> bool {
    let row = bed.fx.reg.group(&bed.account, &group(number));
    row.expect("the store answers").is_some()
}

/// Whether a wrap of the key of a person lies there for somebody.
fn has_wrap(bed: &Bed, of: u8, kind: WrapKind, epoch: u32, to: u8) -> bool {
    let key = TeamRowKey::Key {
        of: TeamKeyOf::Member(member(of)),
        place: WrapPlace {
            epoch: Epoch::new(epoch).expect("a number from 1 on"),
            kind,
            recipient: bed.id_of(to),
        },
    };
    let row = bed.fx.reg.team_row(&bed.account, &key);
    row.expect("the store answers").is_some()
}

fn has_way(bed: &Bed, of: u8) -> bool {
    let key = TeamRowKey::Way {
        member: member(of),
        way: Way::Code,
    };
    let row = bed.fx.reg.team_row(&bed.account, &key);
    row.expect("the store answers").is_some()
}

fn digest(bed: &Bed) -> Hash48 {
    registry_digest(&bed.fx.reg).expect("the store answers")
}

// ---- all or nothing ----

/// Alice opens her account. Whichever read of the store fails, nothing comes back that somebody could write. When none fails, everything
/// is there in one step: both entries, she herself, her laptop, her paper, and her key for the two of them.
#[test]
fn a_team_entry_and_its_rows_are_written_together_or_not_at_all() {
    let mut bed = Bed::empty();
    let change = bed.first_change(0);
    let order = bed.order(bed.first(), change.clone());
    let counted = FaultyRead::new(&bed.fx.reg, usize::MAX);
    let whole = bed.applied(&counted, &order, 0).expect("no read fails");
    assert!(!whole.changes.is_empty());
    for nth in 1..=counted.calls() {
        let fails = FaultyRead::new(&bed.fx.reg, nth);
        assert_eq!(
            bed.applied(&fails, &order, 0),
            Err(ApplyError::Store(StoreError::Unavailable)),
            "read {nth}"
        );
    }
    assert_eq!((entry_at(&bed, 0), role(&bed, ALICE)), (None, None));

    bed.must(bed.first(), change, 0);
    let genesis = entry_at(&bed, 0);
    assert!(genesis.is_some());
    assert_eq!(entry_at(&bed, 1), bed.end.map(|(_, hash)| hash));
    let account = bed.fx.reg.account(&bed.account).expect("the store answers");
    assert_eq!(account.and_then(|row| row.genesis_hash), genesis);
    assert_eq!(role(&bed, ALICE), Some((Role::Owner, MemberState::Active)));
    assert_eq!(device_state(&bed, ALICES_LAPTOP), Some(DeviceState::Active));
    assert!(has_way(&bed, ALICE));
    assert!(has_wrap(&bed, ALICE, WrapKind::MemberKey, 1, ALICES_LAPTOP));
    assert!(has_wrap(&bed, ALICE, WrapKind::Recovery, 1, ALICES_PAPER));
    assert_eq!(mark(&bed).due, None);
}

/// Four orders in one change, and the third is about somebody who is not there. The two before it are right, and they are not written.
#[test]
fn one_wrong_entry_takes_the_right_ones_with_it() {
    let mut bed = Bed::open();
    let before = digest(&bed);
    let nobody = Op::GroupMember {
        group: group(1),
        member: member(MALLORY),
        present: true,
    };
    let orders = |with: Option<Op>| {
        let mut all = vec![new_group(1), new_group(2)];
        all.extend(with);
        all.push(new_group(3));
        all.into_iter()
            .map(|op| says(ALICES_LAPTOP, op))
            .collect::<Vec<Says>>()
    };
    let change = bed.change(orders(Some(nobody)), Vec::new(), 5);
    assert_eq!(
        bed.refused(AddsAs::Member, change, 5),
        NotAdded::Rules(RuleSays::NobodyThere)
    );
    assert_eq!(digest(&bed), before);

    let change = bed.change(orders(None), Vec::new(), 6);
    bed.must(AddsAs::Member, change, 6);
    assert_eq!([1, 2, 3].map(|number| has_group(&bed, number)), [true; 3]);
}

/// A state in the memory of the server is only faster. A server that has forgotten everything writes the same tables.
#[test]
fn a_server_without_a_memory_writes_the_same_tables() {
    let story = |teams: Box<dyn TeamStates>| {
        let mut bed = Bed::with(teams).opened();
        bed.joins(10);
        for (now, says) in [
            (20, says(ALICES_LAPTOP, bob_is_admin())),
            (30, says(ALICES_LAPTOP, new_group(1))),
            // the wait of the first one is over, and the regular work was not there
            (A_DAY + 40, says(ALICES_LAPTOP, new_group(2))),
        ] {
            let change = bed.change(vec![says], Vec::new(), now);
            bed.must(AddsAs::Member, change, now);
        }
        assert_eq!(role(&bed, BOB), Some((Role::Admin, MemberState::Active)));
        digest(&bed)
    };
    assert_eq!(
        story(Box::new(Forgets)),
        story(Box::new(RecentTeams::new(8)))
    );
}

// ---- the place in the log ----

/// The first change went through, and the train went into a tunnel before the answer came. The device sends it again, signed anew, and
/// hears that it stands there: with the same number, the same hash and the time of then. That is also so when the log went on, and when
/// the account takes nothing any more.
#[test]
fn a_change_that_is_sent_again_stands_there_once() {
    let mut bed = Bed::open();
    let first = bed.end;
    let again = bed.change_after(
        None,
        vec![
            says(ALICES_LAPTOP, bed.genesis()),
            says(ALICES_LAPTOP, bed.ways(ALICE, ALICES_PAPER)),
        ],
        Vec::new(),
        0,
    );
    let (seq, hash) = first.expect("the first change");
    let expected = TeamLogReply::Added(EntryAdded {
        seq,
        hash,
        time: at(0),
        again: Again::Already,
    });
    let before = digest(&bed);
    assert_eq!(bed.send(bed.first(), again.clone(), 60), expected);
    assert_eq!(digest(&bed), before);

    let goes_on = bed.change(vec![says(ALICES_LAPTOP, new_group(1))], Vec::new(), 70);
    bed.must(AddsAs::Member, goes_on, 70);
    assert_eq!(bed.send(bed.first(), again.clone(), 80), expected);

    let account = bed.account;
    bed.fx
        .set_account(account, |row| row.state = AccountState::Locked);
    assert_eq!(bed.send(bed.first(), again, 90), expected);
}

/// Alice's laptop and her phone both write the next entry. One of them is first, and the other one hears how far the log is.
#[test]
fn of_two_entries_for_one_place_the_second_hears_the_newest() {
    let mut bed = Bed::open();
    let of_the_laptop = bed.change(vec![says(ALICES_LAPTOP, new_group(1))], Vec::new(), 5);
    let of_the_phone = bed.change(vec![says(ALICES_LAPTOP, new_group(2))], Vec::new(), 5);
    bed.must(AddsAs::Member, of_the_laptop, 5);
    let (seq, hash) = bed.end.expect("a log with an entry");
    assert_eq!(
        bed.refused(AddsAs::Member, of_the_phone, 6),
        NotAdded::NotNewest { seq, hash }
    );
    assert!(!has_group(&bed, 2));

    // the right number behind another entry than the newest one: a log that went another way
    let other_way = bed.change_after(
        Some((seq, Hash48::from_bytes([9; 48]))),
        vec![says(ALICES_LAPTOP, new_group(3))],
        Vec::new(),
        7,
    );
    assert_eq!(
        bed.refused(AddsAs::Member, other_way, 7),
        NotAdded::NotNewest { seq, hash }
    );
}

#[test]
fn a_log_begins_with_its_first_entry() {
    let mut bed = Bed::empty();
    let second = bed.change_after(
        Some((ChainSeq::MIN, Hash48::from_bytes([9; 48]))),
        vec![says(ALICES_LAPTOP, new_group(1))],
        Vec::new(),
        0,
    );
    assert_eq!(bed.refused(AddsAs::Member, second, 0), NotAdded::NotBegun);
    let change = bed.first_change(0);
    bed.account = AccountId::from_bytes([0x77; 16]);
    let adding = bed.first();
    assert_eq!(bed.refused(adding, change, 0), NotAdded::NoAccount);
}

/// A device whose clock runs ahead would sign entries that stand in the log for everybody with a time that has not come yet.
#[test]
fn an_entry_of_a_clock_that_runs_ahead_is_refused() {
    let mut bed = Bed::open();
    let entry = |bed: &Bed, signed| {
        let orders = vec![says(ALICES_LAPTOP, new_group(1))];
        bed.change(orders, Vec::new(), signed)
    };
    let ahead = entry(&bed, 5 + 601);
    assert_eq!(
        bed.refused(AddsAs::Member, ahead, 5),
        NotAdded::Rules(RuleSays::SignedAhead)
    );
    let ten_minutes = entry(&bed, 5 + 600);
    bed.must(AddsAs::Member, ten_minutes, 5);
}

// ---- who may have an account ----

/// Mallory draws a number for an account and signs its first entry with her own key, all as it should be. Nobody has paid for it and nobody
/// has invited her, so there is no storage for her, whatever secret she makes up.
#[test]
fn without_a_word_of_the_operator_nobody_gets_free_storage() {
    let mut bed = Bed::empty();
    let paid = bed.account;
    let (account, change) = bed.account_of(MALLORY);
    bed.account = account;
    let before = digest(&bed);
    assert_eq!(
        bed.refused(bed.first(), change.clone(), 0),
        NotAdded::NoAccount
    );
    let made_up = AddsAs::First {
        invitation: Some(Hash48::from_bytes([7; 48])),
    };
    assert_eq!(
        bed.refused(made_up, change.clone(), 0),
        NotAdded::Invitation(InvitationSays::Unknown)
    );

    // the account that Alice has paid for: the entries say another one
    bed.account = paid;
    assert_eq!(bed.refused(bed.first(), change, 0), NotAdded::OtherAccount);
    assert_eq!(digest(&bed), before);
}

/// Alice has paid, and the number of her account came out of the key of her laptop. Mallory knows the number and signs the first entry of
/// this very account. A server that takes it would give her what Alice has paid for.
#[test]
fn a_paid_account_is_opened_by_its_own_first_device_only() {
    let mut bed = Bed::empty();
    let of_mallory = bed.first_change_of(MALLORY, 0);
    assert_eq!(
        bed.refused(bed.first(), of_mallory, 0),
        NotAdded::Rules(RuleSays::NotItsNumber)
    );
    let of_alice = bed.first_change(0);
    bed.must(bed.first(), of_alice, 0);
    assert_eq!(role(&bed, ALICE), Some((Role::Owner, MemberState::Active)));
}

// ---- the message and its entries ----

/// Somebody without a credential gets in at the door because he opens an account, or because he names an invitation. What he sends then
/// has to be that and nothing else.
#[test]
fn a_change_is_what_its_message_says() {
    let mut bed = Bed::open();
    let group = bed.change(vec![says(ALICES_LAPTOP, new_group(1))], Vec::new(), 5);
    for adding in [bed.first(), bed.invited(), AddsAs::Recovering] {
        assert_eq!(
            bed.refused(adding, group.clone(), 5),
            NotAdded::NotWhatItSays,
            "{adding:?}"
        );
    }
    let invites = bed.change(vec![says(ALICES_LAPTOP, invitation())], Vec::new(), 6);
    bed.must(AddsAs::Member, invites, 6);
    let join = bed.join(7);
    let for_another = AddsAs::Invited {
        member: member(MALLORY),
    };
    for adding in [bed.first(), for_another, AddsAs::Member, AddsAs::Recovering] {
        assert_eq!(
            bed.refused(adding, join.clone(), 7),
            NotAdded::NotWhatItSays,
            "{adding:?}"
        );
    }
    // Bob's change, and an entry of Alice's laptop behind it. The door knows only the invitation, so nobody looked at the laptop.
    let mut orders = bed.join_orders();
    orders.push(says(ALICES_LAPTOP, new_group(1)));
    let stranger = bed.change(orders, join.keys.as_slice().to_vec(), 7);
    let invited = bed.invited();
    assert_eq!(bed.refused(invited, stranger, 7), NotAdded::NotWhatItSays);
    bed.must(invited, join, 7);
    assert_eq!(role(&bed, BOB), Some((Role::Member, MemberState::Active)));
}

/// A device that may only take other devices out sends `device_remove`. A server that lets it in has to be sure that nothing else is in it.
#[test]
fn the_message_for_a_removal_takes_devices_out_and_does_nothing_else() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    let as_removal = bed.removal(AddsAs::Member, phone.clone());
    let not_that = TeamLogReply::Refused(NotAdded::NotWhatItSays);
    assert_eq!(bed.give(&as_removal, 10), not_that);
    bed.must(AddsAs::Member, phone, 10);

    let goes = bed.laptop_goes(20);
    let from_outside = bed.removal(AddsAs::Recovering, goes.clone());
    assert_eq!(bed.give(&from_outside, 20), not_that);
    let removal = bed.removal(AddsAs::Member, goes);
    assert!(matches!(bed.give(&removal, 20), TeamLogReply::Added(_)));
    assert_eq!(
        device_state(&bed, ALICES_LAPTOP),
        Some(DeviceState::Revoked)
    );

    let ops = |says: Vec<Says>| says.into_iter().map(|says| says.op).collect::<Vec<Op>>();
    let both = ops(bed.one_goes(ALICES_LAPTOP, ALICES_PHONE));
    let [out, next_key] = both.as_slice() else {
        panic!("two orders");
    };
    let lets_in = bed.phone_order().op;
    assert!(takes_out_only(&[out]));
    assert!(takes_out_only(&[out, next_key]));
    assert!(!takes_out_only(&[]));
    assert!(!takes_out_only(&[next_key]));
    // The key would be there before the device is out.
    assert!(!takes_out_only(&[next_key, out]));
    assert!(!takes_out_only(&[out, &lets_in]));
    assert!(!takes_out_only(&[out, next_key, &lets_in]));
    assert!(!takes_out_only(&[out, out]));
}

/// An entry of another log, sent to this one.
#[test]
fn an_entry_of_another_account_is_refused() {
    let mut bed = Bed::open();
    let elsewhere = AccountId::from_bytes([0x77; 16]);
    let order = says(ALICES_LAPTOP, new_group(1));
    let (entry, _, _) = bed.entry(bed.end, elsewhere, &order, 5);
    let change = TeamChange {
        entries: List::new(vec![entry]).expect("one entry"),
        keys: List::new(Vec::new()).expect("no wrap"),
        note: Setting::Unset,
    };
    assert_eq!(
        bed.refused(AddsAs::Member, change, 5),
        NotAdded::OtherAccount
    );
}

/// The log knows one account only. Two accounts with one device would mean that the second one takes the row of the first.
#[test]
fn a_device_of_another_account_is_not_taken_over() {
    let mut bed = Bed::open();
    let invites = bed.change(vec![says(ALICES_LAPTOP, invitation())], Vec::new(), 5);
    bed.must(AddsAs::Member, invites, 5);
    let elsewhere = AccountId::from_bytes([0x77; 16]);
    let other = bed.fx.account_row(elsewhere, AccountKind::Personal);
    let taken = bed.fx.device_row(
        elsewhere,
        member(MALLORY),
        device(BOBS_LAPTOP),
        DeviceState::Active,
    );
    bed.fx
        .reg
        .seed(&[Change::PutAccount(other), Change::PutDevice(taken.clone())]);
    let join = bed.join(6);
    let invited = bed.invited();
    assert_eq!(
        bed.refused(invited, join.clone(), 6),
        NotAdded::DeviceTaken(device(BOBS_LAPTOP))
    );
    let row = bed.fx.reg.device(&device(BOBS_LAPTOP));
    assert_eq!(row, Ok(Some(taken.clone())));

    // his own account, and somebody else asked with this id before him
    let mut asked = taken;
    asked.account = bed.account;
    asked.member = member(BOB);
    asked.keys = filler_keys(&[1]);
    bed.fx.reg.seed(&[Change::PutDevice(asked)]);
    assert_eq!(
        bed.refused(invited, join, 6),
        NotAdded::DeviceTaken(device(BOBS_LAPTOP))
    );
}

// ---- the account ----

/// Nobody has paid since May. Nobody new comes in then, but a stolen laptop goes out, and so does somebody who has left.
#[test]
fn a_device_and_a_person_go_out_when_nothing_else_may_be_written() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let account = bed.account;
    bed.fx.set_account(account, |row| {
        row.state = AccountState::ReadOnly;
        row.holds = Holds::empty()
            .with(ReadOnlyWhy::Unpaid)
            .expect("a reason that is kept");
    });
    let grows = bed.change(vec![says(ALICES_PHONE, new_group(1))], Vec::new(), 30);
    assert_eq!(
        bed.refused(AddsAs::Member, grows, 30),
        NotAdded::Account(AccountSays::ReadOnly(ReadOnlyWhy::Unpaid))
    );

    let laptop = bed.laptop_goes(31);
    bed.must(AddsAs::Member, laptop, 31);
    assert_eq!(
        device_state(&bed, ALICES_LAPTOP),
        Some(DeviceState::Revoked)
    );
    let out = Op::MemberRemove {
        member: member(BOB),
    };
    let bob = bed.change(vec![says(ALICES_PHONE, out)], Vec::new(), 32);
    bed.must(AddsAs::Member, bob, 32);
    assert_eq!(role(&bed, BOB), Some((Role::Member, MemberState::Removed)));
    assert_eq!(device_state(&bed, BOBS_LAPTOP), Some(DeviceState::Revoked));
    assert!(!has_way(&bed, BOB));
}

// ---- orders that wait ----

fn settles(bed: &mut Bed, now: u64) -> usize {
    let applied = bed.due(now);
    bed.fx.commit(&applied).expect("the store takes it");
    assert_eq!(applied.reply.contradictions, Vec::new());
    applied.reply.settled
}

/// Alice makes Bob an admin and has no passkey. The entry stands in the log at once, and it counts a day later, also when nobody writes
/// anything in the meantime.
#[test]
fn an_order_that_waits_counts_when_its_time_has_come() {
    let mut bed = Bed::with_bob();
    let change = bed.change(vec![says(ALICES_LAPTOP, bob_is_admin())], Vec::new(), 20);
    bed.must(AddsAs::Member, change, 20);
    assert_eq!(role(&bed, BOB), Some((Role::Member, MemberState::Active)));
    assert_eq!(mark(&bed).due, Some(at(20 + A_DAY)));

    assert_eq!(settles(&mut bed, 19 + A_DAY), 0);
    assert_eq!(role(&bed, BOB), Some((Role::Member, MemberState::Active)));
    assert_eq!(settles(&mut bed, 20 + A_DAY), 1);
    assert_eq!(role(&bed, BOB), Some((Role::Admin, MemberState::Active)));
    assert_eq!(mark(&bed).due, None);
    assert_eq!(settles(&mut bed, 21 + A_DAY), 0);
}

/// A row that somebody has damaged. The run names the account and goes on, and this account is not the first one of every run from then on.
/// As soon as the row is right again, the order counts.
#[test]
fn a_damaged_log_does_not_stop_the_run() {
    let mut bed = Bed::with_bob();
    let change = bed.change(vec![says(ALICES_LAPTOP, bob_is_admin())], Vec::new(), 20);
    bed.must(AddsAs::Member, change, 20);
    let right = mark(&bed);
    bed.fx.reg.seed(&[Change::PutLogMark(LogMark {
        run: Hash48::from_bytes([9; 48]),
        ..right.clone()
    })]);

    let applied = bed.due(20 + A_DAY);
    bed.fx.commit(&applied).expect("the store takes it");
    assert_eq!(applied.reply.settled, 0);
    let found = applied.reply.contradictions.as_slice();
    let [Contradicts { account, log, .. }] = found else {
        panic!("one damaged log, and the run says: {found:?}");
    };
    assert_eq!((*account, *log), (bed.account, LogOf::Team));
    assert_eq!(mark(&bed).due, Some(at(20 + A_DAY + 3_600)));
    assert_eq!(role(&bed, BOB), Some((Role::Member, MemberState::Active)));

    bed.fx.reg.seed(&[Change::PutLogMark(right)]);
    assert_eq!(settles(&mut bed, 21 + A_DAY), 1);
    assert_eq!(role(&bed, BOB), Some((Role::Admin, MemberState::Active)));
}

// ---- the wrapped keys ----

/// Alice's laptop is stolen. The phone makes a new key, and with it the wrap goes that the laptop could still open. The phone and the paper
/// keep theirs: when the link from the new key to the old one opens nothing, they are the only way to her old files.
#[test]
fn the_wraps_for_a_device_that_is_out_go_when_the_others_have_the_new_key() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    assert!(has_wrap(&bed, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE));

    let laptop = bed.laptop_goes(20);
    bed.must(AddsAs::Member, laptop, 20);
    assert!(!has_wrap(
        &bed,
        ALICE,
        WrapKind::MemberKey,
        1,
        ALICES_LAPTOP
    ));
    assert!(has_wrap(&bed, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE));
    assert!(has_wrap(&bed, ALICE, WrapKind::Recovery, 1, ALICES_PAPER));
    assert!(has_wrap(&bed, ALICE, WrapKind::Older, 1, ALICES_NEXT_KEY));
    assert!(has_wrap(&bed, ALICE, WrapKind::MemberKey, 2, ALICES_PHONE));
    assert!(has_wrap(&bed, ALICE, WrapKind::Recovery, 2, ALICES_PAPER));
}

/// Whoever has Alice's laptop makes a new paper with it. That waits for 30 days, and until then the wrap for it lies there, because one of
/// these days it may count. Alice takes the laptop out with her phone: the paper of the thief never counts, and its wrap goes. Her own paper
/// has the new key.
#[test]
fn the_wrap_for_a_way_back_that_never_counts_goes() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let other_paper = bed.ways_numbered(2, ALICE, ALICES_NEW_PAPER);
    let change = bed.change(
        vec![says(ALICES_LAPTOP, other_paper)],
        vec![bed.wrap(ALICE, WrapKind::Recovery, 1, ALICES_NEW_PAPER)],
        20,
    );
    bed.must(AddsAs::Member, change, 20);
    assert_eq!(mark(&bed).due, Some(at(20 + 30 * A_DAY)));
    let for_the_thief = |bed: &Bed| has_wrap(bed, ALICE, WrapKind::Recovery, 1, ALICES_NEW_PAPER);
    assert!(for_the_thief(&bed));

    let laptop = bed.laptop_goes(30);
    bed.must(AddsAs::Member, laptop, 30);
    assert!(!for_the_thief(&bed));
    assert!(has_wrap(&bed, ALICE, WrapKind::Recovery, 2, ALICES_PAPER));
    assert_eq!(mark(&bed).due, None);
}

/// Bob has agreed that the company may open his files on the day on which he leaves. His app makes a new key and forgets the wrap for the
/// company. Nobody would hear of it before he is gone, so the change is refused.
#[test]
fn a_new_key_of_somebody_who_is_managed_comes_with_a_wrap_for_the_company() {
    let mut bed = Bed::with_bob();
    let escrow = Op::EscrowSet {
        escrow_pub: bed.seal_public(COMPANY),
        holders: BTreeSet::from([member(ALICE)]),
    };
    let change = bed.change(vec![says(ALICES_LAPTOP, escrow)], Vec::new(), 20);
    bed.must(AddsAs::Member, change, 20);
    let now = 21 + A_DAY;
    let managed = Op::MemberManaged {
        member: member(BOB),
        managed: true,
    };
    let agrees = Says {
        along: vec![BOBS_LAPTOP],
        ..says(ALICES_LAPTOP, managed)
    };
    let change = bed.change(vec![agrees], Vec::new(), now);
    bed.must(AddsAs::Member, change, now);

    let next_key = |bed: &Bed, escrow: Option<WrappedKey>| {
        let mut wraps = vec![
            bed.wrap(BOB, WrapKind::MemberKey, 2, BOBS_LAPTOP),
            bed.wrap(BOB, WrapKind::Recovery, 2, BOBS_PAPER),
            bed.wrap(BOB, WrapKind::Older, 1, BOBS_NEXT_KEY),
        ];
        wraps.extend(escrow);
        let order = says(BOBS_LAPTOP, bed.next_key(BOB, BOBS_NEXT_KEY));
        bed.change(vec![order], wraps, now + 1)
    };
    let forgets = next_key(&bed, None);
    assert_eq!(
        bed.refused(AddsAs::Member, forgets, now + 1),
        NotAdded::Key(KeyRefused::LeftOut)
    );
    let has_it = next_key(&bed, Some(bed.wrap(BOB, WrapKind::Escrow, 2, COMPANY)));
    bed.must(AddsAs::Member, has_it, now + 1);
    assert!(has_wrap(&bed, BOB, WrapKind::Escrow, 2, COMPANY));
}

/// The registry cannot open a wrap, and a wrong one would shut somebody out for good. So it looks at everything that it can see.
#[test]
fn a_wrap_that_belongs_to_nothing_in_the_change_is_refused() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let right = bed.laptop_goes(20);
    let all = right.keys.as_slice().to_vec();
    let without = |kind: WrapKind| -> Vec<WrappedKey> {
        let others = all.iter().filter(|wrap| wrap.kind != kind);
        others.cloned().collect()
    };
    let and = |wrap: WrappedKey| -> Vec<WrappedKey> { all.iter().cloned().chain([wrap]).collect() };
    let space = KeyOf::Space {
        space: SpaceId::from_bytes([1; 16]),
    };
    let of_group = KeyOf::Group { group: group(1) };
    let cases = [
        // the paper is left out: on the day on which she needs it, it opens nothing
        (without(WrapKind::Recovery), KeyRefused::LeftOut),
        (without(WrapKind::MemberKey), KeyRefused::LeftOut),
        // somebody who has no claim to her key
        (
            and(bed.wrap(ALICE, WrapKind::MemberKey, 2, MALLORY)),
            KeyRefused::NoClaim,
        ),
        // the laptop that has just gone out
        (
            and(bed.wrap(ALICE, WrapKind::MemberKey, 2, ALICES_LAPTOP)),
            KeyRefused::NoClaim,
        ),
        // the key of before
        (
            and(bed.wrap(ALICE, WrapKind::MemberKey, 1, ALICES_PHONE)),
            KeyRefused::NotNewest,
        ),
        // the old key, wrapped to somebody else than her new one
        (
            and(bed.wrap(ALICE, WrapKind::Older, 1, MALLORY)),
            KeyRefused::NoClaim,
        ),
        // nothing in the change is about this group, and nothing about a space can be
        (
            and(bed.wrap_of(of_group, WrapKind::GroupKey, 1, ALICES_NEXT_KEY)),
            KeyRefused::NotNewest,
        ),
        (
            and(bed.wrap_of(space, WrapKind::SpaceKey, 1, ALICES_NEXT_KEY)),
            KeyRefused::NotOfTheTeam,
        ),
        // the admins may not open her files, so there is no key for them
        (
            and(bed.wrap(ALICE, WrapKind::Escrow, 2, MALLORY)),
            KeyRefused::NoClaim,
        ),
    ];
    let before = digest(&bed);
    for (keys, why) in cases {
        let change = TeamChange {
            keys: List::new(keys).expect("a few wraps"),
            ..right.clone()
        };
        assert_eq!(bed.refused(AddsAs::Member, change, 20), NotAdded::Key(why));
    }
    assert_eq!(digest(&bed), before);
    bed.must(AddsAs::Member, right, 20);
}

/// Anybody can seal something to the public key of a new phone. So the entry that lets the phone in has the hash of the note.
#[test]
fn a_note_is_taken_only_with_its_hash_in_the_entry() {
    let mut bed = Bed::open();
    let note = |byte: u8| SealedNote::new(vec![byte; 50]).expect("a short note");
    let phone = |bed: &Bed, hash: Option<Hash48>, note: Setting<SealedNote>| {
        let mut order = bed.phone_order();
        if let Op::DeviceAdd { note, .. } = &mut order.op {
            *note = hash;
        }
        let wrap = bed.wrap(ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
        TeamChange {
            note,
            ..bed.change(vec![order], vec![wrap], 10)
        }
    };
    let hash = note_hash(note(1).as_bytes());
    for (hash, sent, why) in [
        (None, Setting::Is(note(1)), KeyRefused::NoteWithoutHash),
        (Some(hash), Setting::Unset, KeyRefused::HashWithoutNote),
        (Some(hash), Setting::Is(note(2)), KeyRefused::OtherNote),
    ] {
        let change = phone(&bed, hash, sent);
        assert_eq!(bed.refused(AddsAs::Member, change, 10), NotAdded::Key(why));
    }
    let change = phone(&bed, Some(hash), Setting::Is(note(1)));
    bed.must(AddsAs::Member, change, 10);
    let lies_there = |bed: &Bed| {
        let key = TeamRowKey::Note(device(ALICES_PHONE));
        let row = bed.fx.reg.team_row(&bed.account, &key);
        row.expect("the store answers").is_some()
    };
    assert!(lies_there(&bed));

    // the phone goes out before it has read it
    let out = bed.phone_goes(20);
    bed.must(AddsAs::Member, out, 20);
    assert!(!lies_there(&bed));
}

// ---- the bytes of the orders and the answers ----

#[test]
fn an_order_and_its_answers_come_back_from_their_bytes() {
    let bed = Bed::empty();
    let Command::TeamLog(TeamLogCmd::Append(first)) = bed.order(bed.first(), bed.first_change(0))
    else {
        panic!("another order");
    };
    for order in [
        TeamLogCmd::Append(first.clone()),
        TeamLogCmd::DeviceRemove(first),
    ] {
        let bytes = to_vec(&order);
        assert_eq!(from_slice::<TeamLogCmd>(&bytes), Ok(order));
        let mut longer = bytes;
        longer.push(0);
        assert!(from_slice::<TeamLogCmd>(&longer).is_err());
    }
    let added = TeamLogReply::Added(EntryAdded {
        seq: ChainSeq::new(7),
        hash: Hash48::from_bytes([1; 48]),
        time: at(3),
        again: Again::Now,
    });
    let refused = refusals().into_iter().map(TeamLogReply::Refused);
    for reply in refused.chain([added]) {
        assert_eq!(from_slice::<TeamLogReply>(&to_vec(&reply)), Ok(reply));
    }
}

fn refusals() -> Vec<NotAdded> {
    vec![
        NotAdded::NoAccount,
        NotAdded::Invitation(InvitationSays::Unknown),
        NotAdded::Invitation(InvitationSays::Used),
        NotAdded::Invitation(InvitationSays::DoesNotCount(
            crate::account::AccountRefusal::KeyRevoked,
        )),
        NotAdded::Account(AccountSays::Banned),
        NotAdded::Deletion(crate::account::AccountRefusal::NotDeleting),
        NotAdded::NoEntry,
        NotAdded::OtherAccount,
        NotAdded::NotWhatItSays,
        NotAdded::NotNewest {
            seq: ChainSeq::new(4),
            hash: Hash48::from_bytes([2; 48]),
        },
        NotAdded::NotBegun,
        NotAdded::DeviceTaken(DeviceId::from_bytes([3; 16])),
        NotAdded::Key(KeyRefused::LeftOut),
        NotAdded::Together(Apart::LockWithoutNewKey),
        NotAdded::Rules(RuleSays::RoleTooNew),
    ]
}

#[test]
fn every_refusal_has_its_own_word() {
    let mut words: Vec<&str> = Vec::new();
    for why in refusals() {
        assert_eq!(refusal_defects(&why), Vec::<&str>::new(), "{why:?}");
        words.push(crate::apply::Refusal::reason(&why));
    }
    let all = words.len();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), all, "{words:?}");
}
