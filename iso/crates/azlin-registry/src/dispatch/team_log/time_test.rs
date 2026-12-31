//! What the team log does while the servers cannot agree how late it is. Example: they come up after a power cut, and somebody has cut them off
//! from every time server. No wait begins then and none ends, and whatever takes a right away goes on.

use azlin_chain::list_times;
use azlin_regbase::{LeaderTime, Place};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use azlin_teamlog::{InRole, MemberState, Op, Role, TeamState};

use super::bed::*;
use super::state::{team_as_it_stands, team_at};
use super::{AddsAs, NotAdded};
use crate::digest::registry_digest;
use crate::dispatch::guests::{team_to_sign, TeamToSign};
use crate::entries::{EntryKey, LogMark, LogOf};
use crate::store::{Change, Overlay, RegistryRead};

const AN_HOUR: u64 = 3_600;

fn mark(bed: &Bed) -> LogMark {
    let mark = bed.fx.reg.log_mark(&bed.account, &LogOf::Team);
    mark.expect("the store answers")
        .expect("a log with an entry")
}

/// The time that the newest entry has in the log.
fn newest(bed: &Bed) -> LeaderTime {
    let row = bed.fx.reg.log_end(&bed.account, &LogOf::Team);
    let row = row.expect("the store answers");
    row.expect("a log with an entry").time
}

/// The state that somebody signs, and the time up to which it is right.
fn stands(bed: &Bed, now: u64) -> (bool, LeaderTime) {
    let stands = team_as_it_stands(&bed.fx.reg, &Forgets, &bed.account, at(now));
    let (team, right_until) = stands.expect("a team with an entry");
    (phone_is_in(&team, right_until), right_until)
}

fn phone_is_in(team: &TeamState, now: LeaderTime) -> bool {
    team.device_is_active_at(&device(ALICES_PHONE), now)
}

/// The place of the newest entry, as a stop names it.
fn place(bed: &Bed) -> Place {
    let (seq, hash) = bed.end.expect("a log with an entry");
    Place {
        seq,
        hash,
        restores: RestoreEpoch::ZERO,
    }
}

/// Alice makes Bob an admin without a passkey, so it would wait for a day. The time in the log stands still, and it can jump by a day when the
/// servers know it again. So the wait does not begin. A new group waits for nothing, and it is there at once.
#[test]
fn no_wait_begins_while_the_time_stands_still() {
    let mut bed = Bed::with_bob();
    bed.loses_the_time(20);
    let before = registry_digest(&bed.fx.reg).expect("the store answers");
    let admin = bed.change(vec![says(ALICES_LAPTOP, bob_is_admin())], Vec::new(), 30);
    let refused = bed.refused(AddsAs::Member, admin.clone(), 30);
    assert_eq!(refused, NotAdded::TimeNotAgreed);
    let after = registry_digest(&bed.fx.reg).expect("the store answers");
    assert_eq!(before, after);

    // Together with an order that waits, one that counts at once does not go in either.
    let both = vec![
        says(ALICES_LAPTOP, new_group(1)),
        says(ALICES_LAPTOP, bob_is_admin()),
    ];
    let both = bed.change(both, Vec::new(), 30);
    let refused = bed.refused(AddsAs::Member, both, 30);
    assert_eq!(refused, NotAdded::TimeNotAgreed);
    let after = registry_digest(&bed.fx.reg).expect("the store answers");
    assert_eq!(before, after);

    let group = bed.change(vec![says(ALICES_LAPTOP, new_group(1))], Vec::new(), 30);
    bed.must(AddsAs::Member, group, 30);
    assert_eq!(newest(&bed), at(30));

    bed.knows_the_time();
    let admin = bed.change(vec![says(ALICES_LAPTOP, bob_is_admin())], Vec::new(), 40);
    bed.must(AddsAs::Member, admin, 40);
    assert_eq!(mark(&bed).due, Some(at(40 + A_DAY)));
}

/// Alice makes Bob an admin with her finger on the passkey, so no day has to go by. But for seven days he takes nobody out who was an admin before
/// him, and these days are a wait too: when the servers know the time again, it can be a week later at once. A guest has no such days, and a role
/// that goes takes a right away.
#[test]
fn nobody_becomes_admin_without_agreed_time() {
    let mut bed = Bed::with_bob();
    bed.alice_gets_a_passkey(20);
    let becomes = |bed: &Bed, role, now| {
        let order = Op::MemberRole {
            member: member(BOB),
            role,
            admin_scope: None,
        };
        bed.change(vec![alice_says(order)], Vec::new(), now)
    };
    let role = |bed: &Bed, now| bed.team(now).member(&member(BOB)).map(|bob| bob.role);
    let refused = |bed: &mut Bed, wanted, now| {
        let before = registry_digest(&bed.fx.reg).expect("the store answers");
        let change = becomes(bed, wanted, now);
        let why = bed.refused(AddsAs::Member, change, now);
        assert_eq!(why, NotAdded::TimeNotAgreed);
        let after = registry_digest(&bed.fx.reg).expect("the store answers");
        assert_eq!(before, after);
    };

    let now = 20 + A_DAY;
    bed.loses_the_time(now);
    refused(&mut bed, Role::Admin, now + 10);
    refused(&mut bed, Role::Owner, now + 10);
    let guest = becomes(&bed, Role::Guest, now + 20);
    bed.must(AddsAs::Member, guest, now + 20);
    assert_eq!(role(&bed, now + 20), Some(Role::Guest));

    bed.knows_the_time();
    let admin = becomes(&bed, Role::Admin, now + 30);
    bed.must(AddsAs::Member, admin, now + 30);
    assert_eq!(role(&bed, now + 30), Some(Role::Admin));

    // An admin who becomes an owner begins such days against the other owners.
    bed.loses_the_time(now + 30);
    refused(&mut bed, Role::Owner, now + 40);
    let down = becomes(&bed, Role::Member, now + 50);
    bed.must(AddsAs::Member, down, now + 50);
    assert_eq!(role(&bed, now + 50), Some(Role::Member));
}

/// Bob is an admin and suspended. When he comes back, his first seven days begin again, and that has to wait until the servers agree on the time.
/// Alice needs him today, so she brings him back as a member.
#[test]
fn a_suspended_admin_comes_back_only_as_a_member_without_agreed_time() {
    let mut bed = Bed::with_bob();
    bed.alice_gets_a_passkey(20);
    let now = 20 + A_DAY;
    let bob = member(BOB);
    let is = |bed: &Bed, now| {
        let team = bed.team(now);
        team.member(&bob).map(|bob| (bob.role, bob.state))
    };
    for order in [bob_is_admin(), Op::MemberSuspend { member: bob }] {
        let change = bed.change(vec![alice_says(order)], Vec::new(), now);
        bed.must(AddsAs::Member, change, now);
    }
    let suspended = Some((Role::Admin, MemberState::Suspended));
    assert_eq!(is(&bed, now), suspended);

    bed.loses_the_time(now);
    let later = now + 10;
    let back = || alice_says(Op::MemberResume { member: bob });
    let as_admin = bed.change(vec![back()], Vec::new(), later);
    let refused = bed.refused(AddsAs::Member, as_admin, later);
    assert_eq!(refused, NotAdded::TimeNotAgreed);
    assert_eq!(is(&bed, later), suspended);

    let down = Op::MemberRole {
        member: bob,
        role: Role::Member,
        admin_scope: None,
    };
    for order in [alice_says(down), back()] {
        let change = bed.change(vec![order], Vec::new(), later);
        bed.must(AddsAs::Member, change, later);
    }
    assert_eq!(is(&bed, later), Some((Role::Member, MemberState::Active)));
}

/// The servers have just come up and do not agree how late it is, and Alice opens her account. She is its owner from the first entry on and
/// not since some time, so no days begin that could be over at once.
#[test]
fn an_account_opens_without_agreed_time() {
    let mut bed = Bed::empty();
    bed.loses_the_time(0);
    let first = bed.first_change(10);
    bed.must(bed.first(), first, 10);
    let team = bed.team(10);
    let alice = team.member(&member(ALICE)).expect("the owner");
    assert_eq!(alice.role, Role::Owner);
    assert_eq!(alice.in_role, InRole::FromTheStart);
}

/// A thief has found Alice's paper and brings his phone in with it. It counts after two days. One hour before that the servers lose the time,
/// and three hours after it Alice stops the phone. For the servers and for each device that reads the log later, the stop came in time.
#[test]
fn a_stop_without_agreed_time_still_stops() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes_with_the_paper(20);
    bed.must(AddsAs::Recovering, phone, 20);
    let (thief, end) = (place(&bed), 20 + 2 * A_DAY);
    assert_eq!(mark(&bed).due, Some(at(end)));

    bed.loses_the_time(end - AN_HOUR);
    let now = end + 3 * AN_HOUR;
    let stop = says(ALICES_LAPTOP, Op::Stop { entry: thief });
    let stop = bed.change(vec![stop], Vec::new(), now);
    bed.must(AddsAs::Member, stop, now);
    assert_eq!(newest(&bed), at(end - 1));
    assert_eq!(mark(&bed).due, None);

    // The time is known again, and it is far behind the end of the wait. A server that starts anew reads the log from its first entry.
    bed.knows_the_time();
    let later = now + A_DAY;
    let read_anew = team_at(&bed.fx.reg, &Forgets, &mark(&bed)).expect("a log that can be read");
    for team in [&*bed.team(later), &*read_anew] {
        assert_eq!(team.waiting().count(), 0);
        assert!(!phone_is_in(team, at(later)));
    }
}

/// Alice's laptop has read a signed end of the log before it sends the stop. A device refuses a new entry whose time lies more than a minute before
/// such an end that it has seen without the entry. So both get their time from the same rule, and not one of them from the clock.
#[test]
fn a_stop_after_a_head_without_agreed_time_counts() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes_with_the_paper(20);
    bed.must(AddsAs::Recovering, phone, 20);
    let (thief, end) = (place(&bed), 20 + 2 * A_DAY);
    bed.loses_the_time(end - AN_HOUR);
    for now in [end - 60, end + 3 * AN_HOUR] {
        let (_, signed) = stands(&bed, now);
        let stop = says(ALICES_LAPTOP, Op::Stop { entry: thief });
        let stop = bed.order(AddsAs::Member, bed.change(vec![stop], Vec::new(), now));
        let applied = bed.applied(&bed.fx.reg, &stop, now);
        let mut after = Overlay::new(&bed.fx.reg);
        after.push(&applied.expect("the store answers").changes);
        let entry = after.log_end(&bed.account, &LogOf::Team);
        let entry = entry.expect("the store answers").expect("the stop");
        assert_ne!(entry.hash, thief.hash, "the stop stands there");
        assert_eq!(entry.time, signed);
    }
}

/// Nobody stops the phone, and somebody asks for the team three hours after the end of its wait. While the time is lost the phone is not in, for
/// whoever asks with his own clock too. What is signed then says the last second before the end, so a device that lets the orders count up to
/// that time comes to the same state. When the servers know the time again, the phone is in.
#[test]
fn a_wait_does_not_end_while_the_time_stands_still() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes_with_the_paper(20);
    bed.must(AddsAs::Recovering, phone, 20);
    let end = 20 + 2 * A_DAY;
    let now = end + 3 * AN_HOUR;
    bed.loses_the_time(end - AN_HOUR);
    assert!(!phone_is_in(&bed.team(now), at(now)));
    assert_eq!(stands(&bed, now), (false, at(end - 1)));
    // Before the end of the wait it is no question what counts.
    let before = end - AN_HOUR / 2;
    assert_eq!(stands(&bed, before), (false, at(before)));

    bed.knows_the_time();
    assert!(phone_is_in(&bed.team(now), at(now)));
    assert_eq!(stands(&bed, now), (true, at(now)));
}

/// Alice's laptop takes her phone out in the same hour. That needs no time that everybody agrees on.
#[test]
fn a_device_goes_out_while_the_time_stands_still() {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    assert!(phone_is_in(&bed.team(30), at(30)));
    bed.loses_the_time(30);
    let goes = bed.phone_goes(40);
    bed.must(AddsAs::Member, goes, 40);
    assert!(!phone_is_in(&bed.team(41), at(41)));
}

/// The tables of the account contradict its list, so the regular work looks again an hour later and writes that into the mark. Whoever asks meanwhile
/// goes by the list: Bob is an admin from his day on, and the head says so with the time of today. Every device comes to the same state.
#[test]
fn a_wait_ends_on_its_day_also_after_a_contradiction() {
    let mut bed = Bed::with_bob();
    let change = bed.change(vec![says(ALICES_LAPTOP, bob_is_admin())], Vec::new(), 20);
    bed.must(AddsAs::Member, change, 20);
    let its_day = 20 + A_DAY;
    let looks_again = LogMark {
        due: Some(at(its_day + AN_HOUR)),
        ..mark(&bed)
    };
    bed.fx.reg.seed(&[Change::PutLogMark(looks_again)]);

    let role_at = |now: u64| {
        let stands = team_as_it_stands(&bed.fx.reg, &Forgets, &bed.account, at(now));
        let (team, right_until) = stands.expect("a team with an entry");
        assert_eq!(right_until, at(now));
        team.member(&member(BOB)).map(|bob| bob.role)
    };
    assert_eq!(role_at(its_day - 1), Some(Role::Member));
    assert_eq!(role_at(its_day), Some(Role::Admin));
}

/// What a device works out from the times that stand beside the entries. That is what it gets when it asks for the log.
fn times_beside_the_entries(bed: &Bed) -> Option<Hash48> {
    let (newest, _) = bed.end.expect("a log with an entry");
    let mut times = None;
    for seq in ChainSeq::MIN.get()..=newest.get() {
        let seq = ChainSeq::new(seq);
        let key = EntryKey {
            log: LogOf::Team,
            seq,
        };
        let row = bed.fx.reg.log_entry(&bed.account, &key);
        let row = row.expect("the store answers").expect("an entry");
        times = Some(list_times(times.as_ref(), seq, &row.hash, row.time));
    }
    times
}

/// Alice's laptop reads the log and compares the times in it with the signed head, so nobody can tell it that her phone came a week earlier. An entry
/// that comes while the servers do not know the time gets an earlier one. That one has to stand in both places too, for a server that has read the
/// whole log anew as well.
#[test]
fn the_head_signs_the_times_that_stand_beside_the_entries() {
    let mut bed = Bed::open();
    let same = |bed: &Bed, now| {
        let read_anew = team_to_sign(&bed.fx.reg, &Forgets, &bed.account, at(now));
        let kept = TeamToSign {
            team: bed.team(now),
            at: at(now),
        };
        let beside = times_beside_the_entries(bed);
        assert!(beside.is_some());
        for to_sign in [read_anew.expect("a log that can be read"), kept] {
            let head = to_sign.head(Hash48::ZERO);
            assert_eq!(head.map(|head| head.times), beside);
        }
        beside
    };
    let opened = same(&bed, 10);
    let phone = bed.phone_comes_with_the_paper(20);
    bed.must(AddsAs::Recovering, phone, 20);
    let (thief, end) = (place(&bed), 20 + 2 * A_DAY);
    let with_phone = same(&bed, 30);
    assert_ne!(opened, with_phone);

    bed.loses_the_time(end - AN_HOUR);
    let now = end + 3 * AN_HOUR;
    let stop = says(ALICES_LAPTOP, Op::Stop { entry: thief });
    let stop = bed.change(vec![stop], Vec::new(), now);
    bed.must(AddsAs::Member, stop, now);
    assert_eq!(newest(&bed), at(end - 1));
    assert_ne!(with_phone, same(&bed, now));
}
