//! What a change of the team log writes, and when nothing of it is written.

use std::collections::{BTreeMap, BTreeSet};

use azlin_cluster_map::map::{FreeAccount, SignUp};
use azlin_contract::ReadOnlyWhy;
use azlin_erasure::Erased;
use azlin_regbase::{
    AccountId, AccountRole, Again, DayStart, DeviceId, LeaderTime, MemberId, Place, SealedBlob,
    SpaceId, Way,
};
use azlin_seams::{AccountKind, ChainSeq, Epoch, Hash48, RestoreEpoch};
use azlin_spaces::{GrantRole, HistoryMode};
use azlin_teamlog::{note_hash, EntitlementVersion, NameOf, Op, Role, Which, Wipe};
use azlin_wire::ids::Voucher;
use azlin_wire::values::{List, SealedNote, Setting};
use azlin_wire::verbs::{EntryAdded, KeyOf, TeamChange, WrapKind, WrapPlace, WrappedKey};

use super::door::Stays;
use super::due::{settle_due, Contradicts};
use super::keys::KeyRefused;
use super::refused::{Apart, InvitationSays, RuleSays};
use super::state::TeamStates;
use super::{
    locked_at, takes_out_only, team_now, AddsAs, Append, NotAdded, RecentTeams, TeamLogCmd,
    TeamLogReply,
};
use crate::apply::refusal_defects;
use crate::canon::{from_slice, to_vec};
use crate::check::AccountSays;
use crate::digest::registry_digest;
use crate::dispatch::tests::support::CHECKS;
use crate::dispatch::{Checks, Command, Entry};
use crate::entries::{EntryKey, LogMark, LogOf};
use crate::erase_rows::EraseRow;
use crate::error::{ApplyError, StoreError};
use crate::rows::{AccountState, DeviceRow, DeviceState, Holds, MemberState};
use crate::store::{Change, PageLimit, RegistryRead};
use crate::team_rows::{TeamKeyOf, TeamRowKey};
use crate::testkit::{filler_keys, FaultyRead, Fixture};

use super::bed::*;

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
        invitation: Some(Voucher::from_bytes([7; 32])),
    };
    assert_eq!(
        bed.refused(made_up, change.clone(), 0),
        NotAdded::Invitation(InvitationSays::Unknown)
    );
    // The server that she talks to says it before the group hears of it.
    for (by, says) in [
        (bed.first(), NotAdded::NoAccount),
        (made_up, NotAdded::Invitation(InvitationSays::Unknown)),
    ] {
        let heard = bed.at_the_door(by, change.clone(), 0);
        assert_eq!(heard, Err(Stays::Refused(says)));
    }

    // the account that Alice has paid for: the entries say another one
    bed.account = paid;
    assert_eq!(bed.refused(bed.first(), change, 0), NotAdded::OtherAccount);
    assert_eq!(digest(&bed), before);
}

/// The operator gives everybody 5 GB, and Emil's laptop opens an account without a paper and without a link. He gets what the map says and no
/// more, and from the day on which the operator stops it nobody else gets anything.
#[test]
fn where_the_operator_gives_storage_away_the_first_entry_opens_the_account() {
    let mut bed = Bed::empty();
    let free = FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    };
    let (of_emil, first) = bed.account_of(ALICES_PHONE);
    let (of_mallory, second) = bed.account_of(MALLORY);
    bed.account = of_emil;
    for not_free in [SignUp::Paid, SignUp::Invited] {
        bed.map_says(not_free);
        let door = bed.at_the_door(bed.first(), first.clone(), 0);
        assert_eq!(door, Err(Stays::Refused(NotAdded::NoAccount)));
        assert_eq!(
            bed.refused(bed.first(), first.clone(), 0),
            NotAdded::NoAccount
        );
    }

    bed.map_says(SignUp::Free(free));
    assert_eq!(bed.at_the_door(bed.first(), first.clone(), 0), Ok(()));
    bed.must(bed.first(), first, 0);
    let account = bed.fx.reg.account(&of_emil).expect("the store answers");
    let account = account.expect("the account is there with its first entry");
    assert_eq!(
        (account.kind, account.quota.get(), account.seats),
        (free.kind, free.bytes, free.seats)
    );
    assert_eq!(account.state, AccountState::Writable);
    assert_eq!((account.entitlement, account.period_until), (None, None));

    // Somebody who breaks into the leader has the number and the entry of Mallory, and the map says no again.
    bed.map_says(SignUp::Invited);
    (bed.account, bed.end) = (of_mallory, None);
    let before = digest(&bed);
    assert_eq!(bed.refused(bed.first(), second, 1), NotAdded::NoAccount);
    assert_eq!(digest(&bed), before);
}

/// Emil has deleted his free account, and it is erased. His old laptop still has the first entry and sends it once more.
#[test]
fn a_free_account_that_was_erased_is_not_opened_again() {
    let mut bed = Bed::empty();
    bed.map_says(SignUp::Free(FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    }));
    let (account, first) = bed.account_of(ALICES_PHONE);
    bed.account = account;
    bed.fx
        .reg
        .seed(&[Change::PutEraseRow(EraseRow::Line(Erased {
            account,
            paper: EntitlementVersion(0),
            day: DayStart::of(at(0)),
        }))]);
    let closed = NotAdded::Account(AccountSays::Closed);
    let door = bed.at_the_door(bed.first(), first.clone(), 0);
    assert_eq!(door, Err(Stays::Refused(closed)));
    assert_eq!(bed.refused(bed.first(), first, 0), closed);
    let row = bed.fx.reg.account(&account).expect("the store answers");
    assert_eq!(row, None);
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

/// The operator has invited one team. Anna opens an account with the link, and then a friend tries the same link for his. Two people would
/// have the storage of one.
#[test]
fn an_invitation_opens_one_account_and_not_two() {
    let mut bed = Bed::empty();
    let waits = bed.invite_for_an_account();
    let invited = AddsAs::First {
        invitation: Some(LINK),
    };
    let (of_alice, first) = bed.account_of(ALICES_PHONE);
    bed.account = of_alice;
    let door = bed.at_the_door(invited, first.clone(), 5);
    assert_eq!(door, Ok(()));
    bed.must(invited, first, 5);
    let account = bed.fx.reg.account(&of_alice).expect("the store answers");
    let account = account.expect("the account is there with its first entry");
    assert_eq!((account.kind, account.seats), (AccountKind::Team, 5));
    assert_eq!(account.state, AccountState::Writable);
    let used = bed.fx.reg.invitation(&waits.secret_hash);
    let used = used.expect("the store answers").expect("it stays");
    assert_eq!(used.used_by, Some(of_alice));

    let before = digest(&bed);
    let (of_mallory, second) = bed.account_of(MALLORY);
    (bed.account, bed.end) = (of_mallory, None);
    let says = NotAdded::Invitation(InvitationSays::Used);
    let door = bed.at_the_door(invited, second.clone(), 6);
    assert_eq!(door, Err(Stays::Refused(says)));
    assert_eq!(bed.refused(invited, second, 6), says);
    assert_eq!(digest(&bed), before);
}

/// A company is invited, pays, or gets free storage, and the app draws the account of a private person. In such an account one admin would be
/// enough for everything, and nobody would write down what he does. The server says which kind it is, so the app draws it again, and the link
/// of the invitation is still good. A person who wants the stricter rules of a team gets them.
#[test]
fn a_company_never_begins_with_the_rules_of_a_private_person() {
    let softer = |kind| NotAdded::SofterRules { kind };
    let (team, business) = (AccountKind::Team, AccountKind::Business);
    let invited = AddsAs::First {
        invitation: Some(LINK),
    };
    let refused = |bed: &mut Bed, by, kind| {
        bed.draws = AccountKind::Personal;
        let soft = bed.first_change(0);
        let door = bed.at_the_door(by, soft.clone(), 0);
        assert_eq!(door, Err(Stays::Refused(softer(kind))));
        assert_eq!(bed.refused(by, soft, 0), softer(kind));
        bed.draws = kind;
        let right = bed.first_change(0);
        assert_eq!(bed.at_the_door(by, right.clone(), 0), Ok(()));
        bed.must(by, right, 0);
    };

    let mut paid = Bed::empty();
    let row = paid.fx.account_row(paid.account, business);
    paid.fx.reg.seed(&[Change::PutAccount(row)]);
    paid.draws = team;
    let of_a_team = paid.first_change(0);
    assert_eq!(paid.refused(paid.first(), of_a_team, 0), softer(business));
    let first = paid.first();
    refused(&mut paid, first, business);

    // Nobody has paid for these two.
    let mut bed = Bed::without_a_row();
    bed.invite_for_an_account();
    refused(&mut bed, invited, team);
    let mut bed = Bed::without_a_row();
    let free = |kind| {
        SignUp::Free(FreeAccount {
            kind,
            bytes: 5_000_000_000,
            seats: 1,
        })
    };
    bed.map_says(free(team));
    let first = bed.first();
    refused(&mut bed, first, team);

    let mut bed = Bed::without_a_row();
    bed.map_says(free(AccountKind::Personal));
    bed.draws = team;
    let stricter = bed.first_change(0);
    bed.must(first, stricter, 0);
}

/// The hash of the secret stands in the row of the invitation, and every server has the row. Somebody has broken into the leader and writes
/// an order of his own with all that he can find there. The others hash what he shows, and no invitation lies under that.
#[test]
fn a_leader_who_knows_only_the_hash_opens_no_invitation() {
    let mut bed = Bed::empty();
    let waits = bed.invite_for_an_account();
    let (account, change) = bed.account_of(MALLORY);
    bed.account = account;
    let before = digest(&bed);
    let hash = waits.secret_hash.as_bytes();
    for shows in [&hash[..32], &hash[16..]] {
        let shows = <[u8; 32]>::try_from(shows).expect("32 bytes of the hash");
        let by = AddsAs::First {
            invitation: Some(Voucher::from_bytes(shows)),
        };
        assert_eq!(
            bed.refused(by, change.clone(), 0),
            NotAdded::Invitation(InvitationSays::Unknown)
        );
    }
    assert_eq!(digest(&bed), before);
    let row = bed.fx.reg.invitation(&waits.secret_hash);
    assert_eq!(row.expect("the store answers"), Some(waits));
}

/// Anna's app has a fault, and the number of the account does not come out of the key that signs. Her secret goes into no order, because
/// the orders lie in the log of every server.
#[test]
fn the_secret_of_an_invitation_goes_into_no_order_that_opens_nothing() {
    let mut bed = Bed::empty();
    bed.invite_for_an_account();
    let (account, _) = bed.account_of(ALICES_PHONE);
    bed.account = account;
    let of_another_key = bed.first_change_of(MALLORY, 0);
    let invited = AddsAs::First {
        invitation: Some(LINK),
    };
    assert_eq!(
        bed.at_the_door(invited, of_another_key, 0),
        Err(Stays::Refused(NotAdded::Rules(RuleSays::NotItsNumber)))
    );
    let right = bed.first_change_of(ALICES_PHONE, 0);
    let too_late = 30 * A_DAY;
    let over = InvitationSays::DoesNotCount(crate::account::AccountRefusal::InvitationOver);
    assert_eq!(
        bed.at_the_door(invited, right.clone(), too_late),
        Err(Stays::Refused(NotAdded::Invitation(over)))
    );
    assert_eq!(
        bed.refused(invited, right.clone(), too_late),
        NotAdded::Invitation(over)
    );
    bed.must(invited, right, 0);
}

/// The storage burnt down and came back from a copy. Then Anna opens her account with the link. Her first entry names the restore, as every
/// entry does from then on, and one that names none is from a time that is gone.
#[test]
fn after_a_restore_of_the_storage_a_new_account_can_be_opened() {
    let mut bed = Bed::open();
    let (store, restore) = crate::restore::bed::comes_back(&bed.fx.reg, at(A_DAY).as_secs());
    bed.fx.reg = store;
    bed.invite_for_an_account();
    let invited = AddsAs::First {
        invitation: Some(LINK),
    };
    let (account, from_before) = bed.account_of(ALICES_PHONE);
    (bed.account, bed.end) = (account, None);
    let now = A_DAY + 60;
    let says = NotAdded::Rules(RuleSays::NotInPlace);
    let door = bed.at_the_door(invited, from_before.clone(), now);
    assert_eq!(door, Err(Stays::Refused(says)));
    assert_eq!(bed.refused(invited, from_before, now), says);

    bed.restores = restore;
    let first = bed.first_change_of(ALICES_PHONE, now);
    let door = bed.at_the_door(invited, first.clone(), now);
    assert_eq!(door, Ok(()));
    bed.must(invited, first, now);
    assert_eq!(bed.team(now).tip().epoch(), restore);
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

/// Alice calls her phone "phone in the office". The row of the phone gets the new name and nothing else: it still says with which entry the phone came
/// in, and the list of changes does not say that a device was let in. Bob gets another name, and no row has one of a person.
#[test]
fn a_new_name_changes_the_name_alone() {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let row = |bed: &Bed| {
        let row = bed.fx.reg.device(&device(ALICES_PHONE));
        row.expect("the store answers").expect("her phone")
    };
    let before = row(&bed);
    let name = b"the sealed name of her phone".to_vec();
    let called = |who, name: &[u8]| Says {
        called: Some(name.to_vec()),
        ..says(ALICES_LAPTOP, Op::Rename { who })
    };
    let phone = NameOf::Device {
        device: device(ALICES_PHONE),
    };
    let change = bed.change(vec![called(phone, &name)], Vec::new(), 30);
    let order = bed.order(AddsAs::Member, change);
    let applied = bed.applied(&bed.fx.reg, &order, 30);
    let applied = applied.expect("the store answers");
    let mut lines = applied.changes.iter();
    assert!(!lines.any(|change| matches!(change, Change::AppendLog(_))));
    bed.give(&order, 30);
    let label_sealed = Some(SealedBlob::from_slice(&name).expect("a short name"));
    assert_ne!(before.label_sealed, label_sealed);
    let renamed = DeviceRow {
        label_sealed,
        ..before
    };
    assert_eq!(row(&bed), renamed);

    let of_bob = NameOf::Member {
        member: member(BOB),
    };
    let held = bed.fx.reg.member(&bed.account, &member(BOB));
    let change = bed.change(
        vec![called(of_bob, b"the sealed name of Bob")],
        Vec::new(),
        40,
    );
    bed.must(AddsAs::Member, change, 40);
    assert_eq!(bed.fx.reg.member(&bed.account, &member(BOB)), held);
    assert_eq!(row(&bed), renamed);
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

/// Alice has suspended the wrong person and brings him back. His laptop is in as before, without a new invitation. A program on her laptop has to
/// wait for a day with this, so somebody who was stopped is not in again a second later.
#[test]
fn a_suspended_person_comes_back_with_his_devices() {
    let mut bed = Bed::with_bob();
    bed.alice_gets_a_passkey(20);
    let bob = member(BOB);
    // Something that his laptop may sign alone and that counts at once: he has no passkey.
    let signs = |bed: &Bed, now| {
        let order = Op::PasskeysSet {
            member: bob,
            passkeys: BTreeMap::new(),
        };
        bed.change(vec![says(BOBS_LAPTOP, order)], Vec::new(), now)
    };
    let now = 20 + A_DAY;
    let out = says(ALICES_LAPTOP, Op::MemberSuspend { member: bob });
    let out = bed.change(vec![out], Vec::new(), now);
    bed.must(AddsAs::Member, out, now);
    let suspended = Some((Role::Member, MemberState::Suspended));
    assert_eq!(role(&bed, BOB), suspended);
    let stopped = signs(&bed, now);
    assert_eq!(
        bed.refused(AddsAs::Member, stopped, now),
        NotAdded::Rules(RuleSays::SignerNotActive)
    );

    let program = says(ALICES_LAPTOP, Op::MemberResume { member: bob });
    let program = bed.change(vec![program], Vec::new(), now + 10);
    bed.must(AddsAs::Member, program, now + 10);
    assert_eq!(role(&bed, BOB), suspended);
    assert_eq!(mark(&bed).due, Some(at(now + 10 + A_DAY)));

    let back = alice_says(Op::MemberResume { member: bob });
    let back = bed.change(vec![back], Vec::new(), now + 20);
    bed.must(AddsAs::Member, back, now + 20);
    assert_eq!(role(&bed, BOB), Some((Role::Member, MemberState::Active)));
    assert_eq!(device_state(&bed, BOBS_LAPTOP), Some(DeviceState::Active));
    let signed = signs(&bed, now + 20);
    bed.must(AddsAs::Member, signed, now + 20);
    // The order of the program has ended, else it would end the next suspension.
    assert_eq!(mark(&bed).due, None);
}

/// Alice deletes the account with her finger on the passkey, and it counts after two weeks. Until then nothing new comes in. A week later she
/// thinks better of it, and the account is as it was. A program on her laptop cannot begin it, because it has no finger.
#[test]
fn a_deletion_that_waits_is_stopped() {
    let mut bed = Bed::open();
    bed.alice_gets_a_passkey(20);
    let state = |bed: &Bed| {
        let row = bed.fx.reg.account(&bed.account);
        row.expect("the store answers").map(|row| row.state)
    };
    let a_group = |bed: &Bed, now| {
        let order = says(ALICES_LAPTOP, new_group(1));
        bed.change(vec![order], Vec::new(), now)
    };

    let now = 20 + A_DAY;
    let program = says(ALICES_LAPTOP, Op::AccountDelete);
    let program = bed.change(vec![program], Vec::new(), now);
    assert_eq!(
        bed.refused(AddsAs::Member, program, now),
        NotAdded::Rules(RuleSays::PersonMissing)
    );
    assert_eq!(state(&bed), Some(AccountState::Writable));
    let deletes = bed.change(vec![alice_says(Op::AccountDelete)], Vec::new(), now);
    bed.must(AddsAs::Member, deletes, now);
    assert_eq!(state(&bed), Some(AccountState::Deleting));
    assert_eq!(mark(&bed).due, Some(at(now + 14 * A_DAY)));
    let (seq, hash) = bed.end.expect("a log with an entry");

    let later = now + 7 * A_DAY;
    let group = a_group(&bed, later);
    assert_eq!(
        bed.refused(AddsAs::Member, group, later),
        NotAdded::Account(AccountSays::ReadOnly(ReadOnlyWhy::Closing))
    );
    let entry = Place {
        seq,
        hash,
        restores: RestoreEpoch::ZERO,
    };
    let stop = says(ALICES_LAPTOP, Op::Stop { entry });
    let stop = bed.change(vec![stop], Vec::new(), later);
    bed.must(AddsAs::Member, stop, later);
    assert_eq!(state(&bed), Some(AccountState::Writable));
    assert_eq!(mark(&bed).due, None);
    let group = a_group(&bed, later);
    bed.must(AddsAs::Member, group, later);
    assert_eq!(settles(&mut bed, now + 15 * A_DAY), 0);
    assert_eq!(state(&bed), Some(AccountState::Writable));
}

/// Nobody has paid for years, and the operator has marked the account as archived. Alice deletes it, and a week later she thinks better of
/// it. The mark stays through both, and the account takes nothing else: no group, and also no new phone. Next month a thief deletes it with
/// her laptop. Her paper is enough for the stop.
#[test]
fn an_archived_account_takes_its_deletion_and_the_stop_of_it() {
    let mut bed = Bed::open();
    bed.alice_gets_a_passkey(20);
    let mark = Holds::empty()
        .with(ReadOnlyWhy::Archived)
        .expect("a reason that is kept");
    assert!(bed.fx.set_account(bed.account, |row| {
        row.state = AccountState::Archived;
        row.holds = mark;
    }));
    let is = |bed: &Bed| {
        let row = bed.fx.reg.account(&bed.account);
        row.expect("the store answers")
            .map(|row| (row.state, row.holds))
    };
    let takes_nothing_else = |bed: &mut Bed, now| {
        let group = bed.change(vec![says(ALICES_LAPTOP, new_group(1))], Vec::new(), now);
        for change in [group, bed.phone_comes(now)] {
            assert_eq!(
                bed.refused(AddsAs::Member, change, now),
                NotAdded::Account(AccountSays::Closed)
            );
        }
    };

    let now = 20 + A_DAY;
    takes_nothing_else(&mut bed, now);
    let deletes = bed.change(vec![alice_says(Op::AccountDelete)], Vec::new(), now);
    bed.must(AddsAs::Member, deletes, now);
    assert_eq!(is(&bed), Some((AccountState::Deleting, mark)));
    let (seq, hash) = bed.end.expect("a log with an entry");

    let later = now + 7 * A_DAY;
    takes_nothing_else(&mut bed, later);
    let entry = Place {
        seq,
        hash,
        restores: RestoreEpoch::ZERO,
    };
    let stop = says(ALICES_LAPTOP, Op::Stop { entry });
    let stop = bed.change(vec![stop], Vec::new(), later);
    bed.must(AddsAs::Member, stop, later);
    assert_eq!(is(&bed), Some((AccountState::Archived, mark)));
    assert_eq!(settles(&mut bed, now + 15 * A_DAY), 0);

    let next_month = now + 30 * A_DAY;
    let deletes = bed.change(vec![alice_says(Op::AccountDelete)], Vec::new(), next_month);
    bed.must(AddsAs::Member, deletes, next_month);
    assert_eq!(is(&bed), Some((AccountState::Deleting, mark)));
    let (seq, hash) = bed.end.expect("a log with an entry");
    let entry = Place {
        seq,
        hash,
        restores: RestoreEpoch::ZERO,
    };
    let stop = says(ALICES_PAPER, Op::Stop { entry });
    let stop = bed.change(vec![stop], Vec::new(), next_month + 60);
    bed.must(AddsAs::Recovering, stop, next_month + 60);
    assert_eq!(is(&bed), Some((AccountState::Archived, mark)));
    assert_eq!(settles(&mut bed, next_month + 15 * A_DAY), 0);
}

/// Alice makes Bob an admin and Carol a manager of the photos on the same afternoon, both without a passkey. The next day one run lets both count.
#[test]
fn a_team_and_a_space_of_it_come_out_of_one_run() {
    use crate::dispatch::spaces::bed as photos;

    let mut bed = photos::Bed::new(HistoryMode::Full);
    let (bob, carol) = (photos::member(photos::BOB), photos::person(photos::CAROL));
    let manager = photos::grant(carol, GrantRole::Manager);
    bed.does(photos::ALICE, manager, Vec::new());
    let admin = Op::MemberRole {
        member: bob,
        role: Role::Admin,
        admin_scope: None,
    };
    bed.team_adds(photos::ALICE, &[], admin);
    let counts_from = bed
        .team()
        .waiting()
        .map(|waiting| waiting.counts_from)
        .min();
    let counts_from = counts_from.expect("an order that waits");

    // The bed writes the log and not the tables, so the row of Bob and the day on which the regular work has to come are put there by hand.
    let base = Fixture::new();
    let account = photos::account();
    let row = base.member_row(account, bob, AccountRole::Member, MemberState::Active);
    let mark = bed.reg.log_mark(&account, &LogOf::Team);
    let mark = mark.expect("the store answers").expect("a log");
    let due = Some(counts_from);
    bed.commits(&[
        Change::PutMember(row),
        Change::PutLogMark(LogMark { due, ..mark }),
    ]);

    let run = |bed: &photos::Bed, now: LeaderTime| {
        let checks = Checks {
            teams: bed.teams,
            spaces: &bed.memory,
            ..CHECKS
        };
        let entry = Entry {
            ctx: base.ctx(1_000, now.as_secs()),
            checks: &checks,
        };
        settle_due(&bed.reg, &entry, PageLimit::MAX).expect("the store answers")
    };
    let done = run(&bed, counts_from);
    assert_eq!(done.reply.contradictions, Vec::new());
    assert_eq!(done.reply.settled, 2);
    bed.commits(&done.changes);
    bed.now = counts_from.as_secs();
    let role = bed.team().member(&bob).map(|bob| bob.role);
    assert_eq!(role, Some(Role::Admin));
    let list = bed.list();
    let mut waiting = list.waiting();
    assert!(waiting.next().is_none(), "Carol's right still waits");
    assert_eq!(run(&bed, counts_from).reply.settled, 0);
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

/// The tables of two accounts contradict their lists, and a new device waits in each of them. They are the first ones that are due, and one
/// run looks at two lists. Alice has lost her laptop and lets her phone in with her paper: it counts on its day all the same. The two others
/// go on waiting, because only their lists could say that nobody has said no.
#[test]
fn a_damaged_log_holds_up_only_its_own_devices() {
    let mut bed = Bed::open();
    let mut held_up = Vec::new();
    for number in [0xd1, 0xd2] {
        let account = AccountId::from_bytes([number; 16]);
        let person = MemberId::from_bytes([number; 16]);
        let row = bed.fx.account_row(account, AccountKind::Personal);
        let owner = bed
            .fx
            .member_row(account, person, AccountRole::Owner, MemberState::Active);
        bed.fx.reg.seed(&[
            Change::PutAccount(row),
            Change::PutMember(owner),
            Change::PutLogMark(LogMark {
                account,
                log: LogOf::Team,
                run: Hash48::from_bytes([number; 48]),
                settled: at(0),
                due: Some(at(1)),
            }),
        ]);
        held_up.push(bed.fx.pending_device(account, person, at(1)));
    }
    let phone = bed.phone_comes_with_the_paper(10);
    bed.must(AddsAs::Recovering, phone, 10);
    let its_day = 10 + 2 * A_DAY;
    assert_eq!(mark(&bed).due, Some(at(its_day)));
    let waits = Some(DeviceState::Pending);
    assert_eq!(device_state(&bed, ALICES_PHONE), waits);

    let two = PageLimit::new(2).expect("a page of two");
    let first = bed.tick(its_day, two).teams.expect("the run goes on");
    assert_eq!((first.settled, first.contradictions.len()), (0, 2));
    assert_eq!(device_state(&bed, ALICES_PHONE), waits);
    let second = bed.tick(its_day + 60, two).teams.expect("the run goes on");
    assert_eq!((second.settled, second.contradictions.len()), (1, 0));
    assert_eq!(device_state(&bed, ALICES_PHONE), Some(DeviceState::Active));
    for device in held_up {
        let row = bed.fx.reg.device(&device).expect("the store answers");
        assert_eq!(row.map(|row| row.state), waits);
    }
}

/// A thief has Alice's phone and its PIN. He takes out all of her devices but this one, and that counts at once. Her paper lies at home.
/// With it she takes the phone out, at once too, and lets another laptop in, which counts after two days. So she never stands before
/// the door with the thief inside.
#[test]
fn the_owner_is_never_locked_out_by_all_but_one() {
    const HER_OTHER_LAPTOP: u8 = 7;
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let lock = Op::DeviceRemove {
        which: Which::AllBut {
            member: member(ALICE),
            device: device(ALICES_PHONE),
        },
        wipe: Wipe::Keep,
    };
    let lock = bed.change(vec![says(ALICES_PHONE, lock)], Vec::new(), 20);
    bed.must(AddsAs::Member, lock, 20);
    let out = Some(DeviceState::Revoked);
    assert_eq!(device_state(&bed, ALICES_LAPTOP), out);

    let laptop = Op::DeviceAdd {
        member: member(ALICE),
        device: device(HER_OTHER_LAPTOP),
        keys: bed.public(HER_OTHER_LAPTOP),
        note: None,
    };
    let phone_out = Op::DeviceRemove {
        which: Which::One {
            device: device(ALICES_PHONE),
        },
        wipe: Wipe::Keep,
    };
    let orders = vec![says(ALICES_PAPER, phone_out), says(ALICES_PAPER, laptop)];
    let back = bed.change(orders, Vec::new(), 30);
    bed.must(AddsAs::Recovering, back, 30);
    assert_eq!(device_state(&bed, ALICES_PHONE), out, "he is out at once");
    let waits = Some(DeviceState::Pending);
    assert_eq!(device_state(&bed, HER_OTHER_LAPTOP), waits);

    let its_day = 30 + 2 * A_DAY;
    let all = PageLimit::MAX;
    bed.tick(its_day - 1, all).teams.expect("the run goes on");
    assert_eq!(device_state(&bed, HER_OTHER_LAPTOP), waits);
    bed.tick(its_day, all).teams.expect("the run goes on");
    assert_eq!(
        device_state(&bed, HER_OTHER_LAPTOP),
        Some(DeviceState::Active)
    );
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
        vec![bed.wrap(
            ALICES_LAPTOP,
            ALICE,
            WrapKind::Recovery,
            1,
            ALICES_NEW_PAPER,
        )],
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

/// The refusal of a change that has no wrap for this one.
fn left_out(bed: &Bed, of: u8, kind: WrapKind, epoch: u32, to: u8) -> NotAdded {
    NotAdded::LeftOut {
        member: member(of),
        place: WrapPlace {
            epoch: Epoch::new(epoch).expect("a number from 1 on"),
            kind,
            recipient: bed.id_of(to),
        },
    }
}

/// Alice's app has a fault: it opens the account and keeps the key of the names for itself, or sends another one than the first entry says.
/// The account has one such key for life. When the laptop is gone, no name of a colleague could ever be read again, so the change is refused
/// while the laptop is still there.
#[test]
fn an_account_begins_with_the_key_of_its_names() {
    let mut bed = Bed::empty();
    let right = bed.first_change(0);
    let of_a_person = |key: &&WrappedKey| key.of != KeyOf::Names;
    let keys: Vec<WrappedKey> = right
        .keys
        .as_slice()
        .iter()
        .filter(of_a_person)
        .cloned()
        .collect();
    assert_eq!(keys.len() + 1, right.keys.as_slice().len());
    let with = |keys: Vec<WrappedKey>| TeamChange {
        keys: List::new(keys).expect("a short list"),
        ..right.clone()
    };
    let place = WrapPlace {
        epoch: Epoch::FIRST,
        kind: WrapKind::Names,
        recipient: bed.id_of(ALICE),
    };
    let before = digest(&bed);
    assert_eq!(
        bed.refused(bed.first(), with(keys.clone()), 0),
        NotAdded::LeftOut {
            member: member(ALICE),
            place
        }
    );
    let mut wrong = keys;
    wrong.push(bed.wrap_of_names(ALICES_LAPTOP, &bed.wrong_names_key(), ALICE));
    assert_eq!(
        bed.refused(bed.first(), with(wrong), 0),
        NotAdded::Key(KeyRefused::SaysAnother)
    );
    assert_eq!(digest(&bed), before);
    bed.must(bed.first(), right, 0);
    let of = TeamKeyOf::Names;
    let row = bed
        .fx
        .reg
        .team_row(&bed.account, &TeamRowKey::Key { of, place });
    assert!(row.expect("the store answers").is_some());
}

/// Bob has agreed that the company may open his files on the day on which he leaves. His app makes a new key and forgets the wrap for the
/// company. Nobody would hear of it before he is gone, so the change is refused.
#[test]
fn a_managed_person_makes_no_key_without_the_company() {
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
            bed.wrap(BOBS_LAPTOP, BOB, WrapKind::MemberKey, 2, BOBS_LAPTOP),
            bed.wrap(BOBS_LAPTOP, BOB, WrapKind::Recovery, 2, BOBS_PAPER),
            bed.wrap(BOBS_LAPTOP, BOB, WrapKind::Older, 1, BOBS_NEXT_KEY),
        ];
        wraps.extend(escrow);
        let order = says(BOBS_LAPTOP, bed.next_key(BOB, BOBS_NEXT_KEY));
        bed.change(vec![order], wraps, now + 1)
    };
    let forgets = next_key(&bed, None);
    assert_eq!(
        bed.refused(AddsAs::Member, forgets, now + 1),
        left_out(&bed, BOB, WrapKind::Escrow, 2, COMPANY)
    );
    let for_the_company = bed.wrap(BOBS_LAPTOP, BOB, WrapKind::Escrow, 2, COMPANY);
    let has_it = next_key(&bed, Some(for_the_company));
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
    let instead = |wrap: WrappedKey| -> Vec<WrappedKey> {
        without(wrap.kind).into_iter().chain([wrap]).collect()
    };
    let and = |wrap: WrappedKey| -> Vec<WrappedKey> { all.iter().cloned().chain([wrap]).collect() };
    let by_the_phone = |kind, epoch, to| bed.wrap(ALICES_PHONE, ALICE, kind, epoch, to);
    let refused = NotAdded::Key;
    let space = KeyOf::Space {
        space: SpaceId::from_bytes([1; 16]),
    };
    // It has the number of the new key on the message, and "key 1" on the envelope itself.
    let mut old_one = by_the_phone(WrapKind::MemberKey, 1, ALICES_PHONE);
    old_one.epoch = Epoch::new(2).expect("a number from 1 on");
    let cases = [
        // the paper is left out: on the day on which she needs it, it opens nothing
        (
            without(WrapKind::Recovery),
            left_out(&bed, ALICE, WrapKind::Recovery, 2, ALICES_PAPER),
        ),
        (
            without(WrapKind::MemberKey),
            left_out(&bed, ALICE, WrapKind::MemberKey, 2, ALICES_PHONE),
        ),
        // somebody who has no claim to her key
        (
            and(by_the_phone(WrapKind::MemberKey, 2, MALLORY)),
            refused(KeyRefused::NoClaim),
        ),
        // the laptop that has just gone out
        (
            and(by_the_phone(WrapKind::MemberKey, 2, ALICES_LAPTOP)),
            refused(KeyRefused::NoClaim),
        ),
        // the key of before
        (
            and(by_the_phone(WrapKind::MemberKey, 1, ALICES_PHONE)),
            refused(KeyRefused::NotNewest),
        ),
        (instead(old_one), refused(KeyRefused::SaysAnother)),
        // the new key, sealed by the laptop that goes out with this change
        (
            instead(bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 2, ALICES_PHONE)),
            refused(KeyRefused::SaysAnother),
        ),
        // the old key, wrapped to somebody else than her new one
        (
            and(by_the_phone(WrapKind::Older, 1, MALLORY)),
            refused(KeyRefused::NoClaim),
        ),
        // nothing in the change is about this group, and nothing about a space can be
        (
            and(bed.wrap_of_group(ALICES_PHONE, group(1), SALES, ALICES_NEXT_KEY)),
            refused(KeyRefused::NotNewest),
        ),
        (
            and(bed.no_envelope(space, WrapKind::SpaceKey, ALICES_NEXT_KEY)),
            refused(KeyRefused::NotOfTheTeam),
        ),
        // the admins may not open her files, so there is no key for them
        (
            and(by_the_phone(WrapKind::Escrow, 2, MALLORY)),
            refused(KeyRefused::NoClaim),
        ),
    ];
    let before = digest(&bed);
    for (keys, why) in cases {
        let change = TeamChange {
            keys: List::new(keys).expect("a few wraps"),
            ..right.clone()
        };
        assert_eq!(bed.refused(AddsAs::Member, change, 20), why);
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
        let wrap = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE);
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

/// Alice sells her phone, and her links go on. When it is stolen instead, she locks everything but her laptop, and whoever opens a link asks when
/// that was. A server that starts again reads the log from its first entry on and says the same.
#[test]
fn when_somebody_has_locked_everything_else_is_known_after_a_start_too() {
    let locked = |bed: &Bed| {
        let alice = member(ALICE);
        let after_a_start = team_now(&bed.fx.reg, &RecentTeams::new(1), &bed.account, at(30));
        let after_a_start = after_a_start.expect("a team with an entry");
        let known = locked_at(&bed.team(30), &alice);
        assert_eq!(locked_at(&after_a_start, &alice), known);
        known
    };
    let with_a_phone = || {
        let mut bed = Bed::open();
        let phone = bed.phone_comes(10);
        bed.must(AddsAs::Member, phone, 10);
        bed
    };
    let mut bed = with_a_phone();
    let sold = bed.phone_goes(20);
    bed.must(AddsAs::Member, sold, 20);
    assert_eq!(locked(&bed), None);

    let mut bed = with_a_phone();
    let keys = bed.phone_goes(20).keys;
    let mut orders = bed.one_goes(ALICES_PHONE, ALICES_LAPTOP);
    orders[0].op = Op::DeviceRemove {
        which: Which::AllBut {
            member: member(ALICE),
            device: device(ALICES_LAPTOP),
        },
        wipe: Wipe::Keep,
    };
    let lock = bed.change(orders, keys.as_slice().to_vec(), 20);
    bed.must(AddsAs::Member, lock, 20);
    assert_eq!(device_state(&bed, ALICES_PHONE), Some(DeviceState::Revoked));
    assert_eq!(locked(&bed), Some(at(20)));
}

// ---- the bytes of the orders and the answers ----

#[test]
fn an_order_and_its_answers_come_back_from_their_bytes() {
    let bed = Bed::empty();
    let Command::TeamLog(TeamLogCmd::Append(first)) = bed.order(bed.first(), bed.first_change(0))
    else {
        panic!("another order");
    };
    let invited = Append {
        by: AddsAs::First {
            invitation: Some(LINK),
        },
        ..first.clone()
    };
    for order in [
        TeamLogCmd::Append(first.clone()),
        TeamLogCmd::Append(invited),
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
        NotAdded::Key(KeyRefused::SaysAnother),
        NotAdded::LeftOut {
            member: member(ALICE),
            place: WrapPlace {
                epoch: Epoch::FIRST,
                kind: WrapKind::Recovery,
                recipient: azlin_keys::KeyId::from_bytes([4; 32]),
            },
        },
        NotAdded::Together(Apart::LockWithoutNewKey),
        NotAdded::Rules(RuleSays::RoleTooNew),
        NotAdded::TimeNotAgreed,
        NotAdded::SofterRules {
            kind: AccountKind::Business,
        },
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
