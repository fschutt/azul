//! Tests of `member_resume`: somebody who was suspended comes back, who may order it, what still counts of the time in
//! which he was out, and what ends with it.
//!
//! The cast is the one of `waits_tests`: Anna is member 5 with the phone 5 and the laptop 55, the owners are 1 and 2, the
//! admins 3 and 4.
//!
//! Implements planning/architecture.md section 5.9 (`member_suspend`, `member_resume`).

use std::collections::BTreeSet;

use azlin_regbase::Way;
use azlin_seams::{AccountKind, ChainSeq, KeyId, MemberKind, Span, Stamp};

use super::kit::{delegate_key, device_add_op, group, key, member};
use super::signed::{universe, SignedKit};
use super::waits_tests::{asked, ends, everybody_reads_the_same, is_in, notes, team, waits};
use crate::admit::{Invalid, Refusal};
use crate::members::{Away, InRole, KeyStands, LogMoment, Member, MemberState, MOST_AWAY};
use crate::ops::{Op, OpName};
use crate::order::NEW_IN_THE_ROLE;
use crate::past::LostBy;
use crate::proposal::Signer;
use crate::roles::Role;
use crate::rows::{
    open, KeyIs, MemberKeyRow, MemberRow, NoRow, Row, RowId, Shown, TeamRows, ROW_MOST,
};
use crate::waiting::WaitEnd;

const ANNA: u8 = 5;
const PHONE: u8 = 5;
const LAPTOP: u8 = 55;

fn suspend(n: u8) -> Op {
    Op::MemberSuspend { member: member(n) }
}

fn resume(n: u8) -> Op {
    Op::MemberResume { member: member(n) }
}

fn row(kit: &SignedKit, n: u8) -> Member {
    kit.state.member(&member(n)).expect("a member").clone()
}

fn head(kit: &SignedKit) -> ChainSeq {
    kit.state.head().expect("a head").seq
}

fn after(time: Stamp, span: Span) -> Stamp {
    time.checked_add(span).expect("a time")
}

fn before(time: Stamp, span: Span) -> Stamp {
    Stamp::from_secs(time.as_secs() - span.as_secs())
}

/// The helpdesk suspends Anna, and it was the wrong person.
#[test]
fn a_suspended_person_comes_back_with_his_files() {
    let mut kit = team();
    kit.must(3, suspend(ANNA));
    for n in [PHONE, LAPTOP] {
        let entry = kit.entry_by(n, &[], notes());
        assert_eq!(
            kit.verdict(&entry),
            Err(Refusal::MemberNotActive {
                state: MemberState::Suspended
            })
        );
    }
    kit.advance(Span::days(2).as_secs());
    let effects = kit.send(4, resume(ANNA)).expect("admitted");
    assert_eq!(waits(&effects), None, "with a passkey it counts at once");
    // Both devices sign again, and her key is the one that she had, so she opens everything.
    for n in [PHONE, LAPTOP] {
        assert!(is_in(&kit, n));
        kit.must(n, notes());
    }
    let anna = row(&kit, ANNA);
    assert_eq!(anna.state, MemberState::Active);
    assert_eq!(anna.key_stands, KeyStands::InUse);
    assert_eq!((anna.out_from, anna.out_at), (None, None));
    everybody_reads_the_same(&kit);
}

#[test]
fn only_somebody_who_is_suspended_comes_back() {
    let mut kit = team();
    let brings_back = |kit: &SignedKit, n: u8| kit.verdict(&kit.entry_by(4, &[], resume(n)));
    let wrong = |state| Err(Refusal::Invalid(Invalid::WrongMemberState(state)));
    assert_eq!(brings_back(&kit, ANNA), wrong(MemberState::Active));
    assert_eq!(brings_back(&kit, 99), Err(Refusal::SubjectUnknown));
    kit.must(
        3,
        Op::MemberRemove {
            member: member(ANNA),
        },
    );
    assert_eq!(brings_back(&kit, ANNA), wrong(MemberState::Removed));
}

/// Nobody was at the keyboard of the admin, so it waits for a day, and everybody who sees the notice can stop it.
#[test]
fn without_a_passkey_somebody_comes_back_a_day_later() {
    let mut kit = team();
    kit.must(3, suspend(ANNA));
    let sent_at = kit.stamp();
    let effects = kit.send_unseen(4, resume(ANNA)).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    let entry = asked(&effects);
    kit.must(1, notes());
    let mut stopped = kit.clone();
    // The place and the time from which she is in again are the ones of the end of the wait.
    let next = head(&kit).next().expect("a short log");
    kit.wait(Span::days(1));
    let anna = row(&kit, ANNA);
    assert_eq!(anna.state, MemberState::Active);
    let to = anna.away.last().expect("she was away").to;
    assert_eq!(
        to,
        LogMoment {
            place: next,
            at: after(sent_at, Span::hours(24)),
        }
    );
    everybody_reads_the_same(&kit);
    // Another admin says no.
    let effects = stopped.send(3, Op::Stop { entry }).expect("admitted");
    assert_eq!(ends(&effects), [WaitEnd::Stopped]);
    stopped.wait(Span::days(2));
    assert_eq!(row(&stopped, ANNA).state, MemberState::Suspended);
    // Her laptop has read the order and not the stop. She is not in for whoever judges an entry by that place.
    let there = stopped.state.at_place(entry.seq).expect("it is read");
    assert!(!there.is_active(&member(ANNA), stopped.stamp()));
    everybody_reads_the_same(&stopped);
}

/// Somebody else may have had the laptop while she was out. She is back, and what it signed then still does not count.
#[test]
fn what_he_signed_while_suspended_counts_for_nobody() {
    let mut kit = team();
    let earlier = head(&kit);
    let from_at = kit.stamp();
    kit.must(3, suspend(ANNA));
    let from = head(&kit);
    kit.must(1, notes());
    let during = head(&kit);
    kit.advance(Span::days(2).as_secs());
    let to_at = kit.stamp();
    kit.must(3, resume(ANNA));
    let to = head(&kit);
    let anna = row(&kit, ANNA);
    let moment = |place, at| LogMoment { place, at };
    let expected = Away {
        from: moment(from, from_at),
        to: moment(to, to_at),
    };
    assert_eq!(anna.away, [expected]);
    let hour = Span::hours(1);
    for (what, place, time, is_covered) in [
        ("before it", earlier, before(from_at, hour), false),
        ("the moment in which she is out", earlier, from_at, true),
        (
            "she names an old place",
            earlier,
            after(from_at, hour),
            true,
        ),
        (
            "she names a place from then",
            during,
            after(from_at, hour),
            true,
        ),
        (
            "a time that is too early",
            during,
            before(from_at, hour),
            true,
        ),
        (
            "the last second",
            during,
            before(to_at, Span::secs(1)),
            true,
        ),
        ("the moment in which she is back", to, to_at, false),
        (
            "the laptop has not read on yet",
            during,
            after(to_at, hour),
            false,
        ),
    ] {
        assert_eq!(expected.covers(place, time), is_covered, "{what}");
    }
    // Whoever looks at a place in between finds her out, today as well.
    let today = after(to_at, hour);
    let is_there = |place: ChainSeq| {
        let then = kit.state.at_place(place).expect("it is read");
        then.is_active(&member(ANNA), today)
    };
    assert!(!is_there(from) && !is_there(during));
    assert!(is_there(earlier) && is_there(to));
    // And the keys that she knew are due, because in between she was out.
    let newest = kit.state.at_place(to).expect("it is read");
    let lost = newest.taken_out_after(earlier);
    let of_her = lost.filter(|loss| loss.by == LostBy::Member(member(ANNA)));
    assert_eq!(of_her.count(), 1);
}

#[test]
fn the_helpdesk_cannot_bring_anybody_back() {
    let mut kit = universe();
    // They suspend member 24, who belongs to them.
    kit.must(6, suspend(24));
    for (n, role) in [(6u8, Role::Helpdesk), (7, Role::Member), (8, Role::Guest)] {
        assert_eq!(
            kit.verdict(&kit.entry_by(n, &[], resume(24))),
            Err(Refusal::RoleMaySignNo {
                op: OpName::MemberResume,
                role: Some(role)
            })
        );
    }
    // He himself signs no order at all.
    assert_eq!(
        kit.verdict(&kit.entry_by(24, &[], resume(24))),
        Err(Refusal::MemberNotActive {
            state: MemberState::Suspended
        })
    );
    // And neither does the program that may suspend people.
    let may_suspend = Op::Delegate {
        key: delegate_key(40),
        ops: BTreeSet::from([OpName::MemberSuspend]),
        expires: None,
    };
    kit.must_with(1, &[4], may_suspend);
    let by_program = kit.entry(Signer::DelegateKey(key(40)), resume(24), &[], None);
    assert_eq!(
        kit.verdict(&by_program),
        Err(Refusal::DelegationDoesNotCover {
            op: OpName::MemberResume
        })
    );
    kit.must(3, resume(24));
    assert_eq!(row(&kit, 24).state, MemberState::Active);
}

/// Owner 1 suspends member 24 of group 3. A thief has the laptop of the admin of the group above it.
#[test]
fn a_group_admin_brings_nobody_back() {
    let mut kit = universe();
    kit.must(1, suspend(24));
    assert_eq!(
        kit.verdict(&kit.entry_by(5, &[], resume(24))),
        Err(Refusal::RoleMaySignNo {
            op: OpName::MemberResume,
            role: Some(Role::GroupAdmin)
        })
    );
    // An admin comes back when two people say it, as with every other order about an admin.
    kit.must_with(1, &[4], suspend(21));
    let alone = kit.entry_by(3, &[], resume(21));
    assert_eq!(
        kit.verdict(&alone),
        Err(Refusal::QuorumShort { have: 1, need: 2 })
    );
    kit.must_with(3, &[4], resume(21));
}

#[test]
fn an_owner_is_brought_back_by_another_owner_and_begins_his_first_days_again() {
    let mut kit = team();
    kit.must(1, suspend(2));
    kit.wait(Span::hours(48));
    assert_eq!(row(&kit, 2).state, MemberState::Suspended);
    assert_eq!(
        kit.verdict(&kit.entry_by(3, &[], resume(2))),
        Err(Refusal::RoleMaySignNo {
            op: OpName::MemberResume,
            role: Some(Role::Admin)
        })
    );
    let since = kit.stamp();
    kit.must(1, resume(2));
    let owner = row(&kit, 2);
    assert_eq!(owner.role, Role::Owner);
    assert_eq!(owner.in_role, InRole::Since(since));
    assert_eq!(owner.admin_since, InRole::Since(since));
    // Until then he lets nobody's device in.
    let lets_in = |kit: &SignedKit| kit.verdict(&kit.entry_by(2, &[], device_add_op(ANNA, 90)));
    let until = after(since, NEW_IN_THE_ROLE);
    assert_eq!(lets_in(&kit), Err(Refusal::TooNewInTheRole { until }));
    kit.wait(NEW_IN_THE_ROLE);
    assert_eq!(lets_in(&kit), Ok(()));
    everybody_reads_the_same(&kit);
}

/// A program on the laptop of admin 3 lets a stranger's phone in for Anna. Nobody was at the keyboard, so it waits for a day.
/// An hour later he is suspended, and at noon he is back.
#[test]
fn what_a_suspended_admin_had_begun_does_not_count_when_he_is_back() {
    let mut kit = team();
    let began = kit.send_unseen(3, device_add_op(ANNA, 90));
    assert_eq!(waits(&began.expect("admitted")), Some(Span::hours(24)));
    kit.advance(Span::hours(1).as_secs());
    let mut never_out = kit.clone();
    kit.must(1, suspend(3));
    kit.advance(Span::hours(4).as_secs());
    let back = kit.send(1, resume(3)).expect("admitted");
    assert_eq!(ends(&back), [WaitEnd::NotAllowedAnyMore]);
    kit.wait(Span::days(3));
    assert!(!is_in(&kit, 90));
    everybody_reads_the_same(&kit);
    // Without the suspension the phone is in.
    never_out.wait(Span::days(3));
    assert!(is_in(&never_out, 90));
}

/// A laptop comes in with Anna's paper and waits for two days. She is suspended for nearly all of that time.
#[test]
fn what_began_about_him_while_he_was_out_begins_again() {
    let mut kit = team();
    let entry = kit.entry_by_way(ANNA, Way::Code, device_add_op(ANNA, 90));
    assert_eq!(waits(&kit.must_push(entry)), Some(Span::hours(48)));
    kit.advance(Span::hours(1).as_secs());
    kit.must(3, suspend(ANNA));
    kit.advance(Span::hours(46).as_secs());
    let back = kit.send(4, resume(ANNA)).expect("admitted");
    assert_eq!(ends(&back), [WaitEnd::NotAllowedAnyMore]);
    kit.wait(Span::days(3));
    assert!(!is_in(&kit, 90));
    everybody_reads_the_same(&kit);
}

/// Only the owner himself, or the one who asked, stops the removal of an owner. While he was suspended he could not.
#[test]
fn an_owner_who_comes_back_can_say_no_to_his_removal() {
    let mut kit = team();
    kit.must(1, suspend(2));
    kit.advance(Span::hours(40).as_secs());
    kit.must(1, Op::MemberRemove { member: member(2) });
    kit.wait(Span::hours(47));
    assert_eq!(row(&kit, 2).state, MemberState::Suspended);
    let back = kit.send(1, resume(2)).expect("admitted");
    assert_eq!(ends(&back), [WaitEnd::NotAllowedAnyMore]);
    kit.wait(Span::days(3));
    assert_eq!(row(&kit, 2).state, MemberState::Active);
}

/// Somebody forgot the passkey and ordered it once more with it. A week later Anna's phone is stolen.
#[test]
fn an_older_order_to_bring_him_back_does_not_end_the_next_suspension() {
    let mut kit = team();
    kit.must(3, suspend(ANNA));
    kit.send_unseen(4, resume(ANNA)).expect("admitted");
    let back = kit.send(4, resume(ANNA)).expect("admitted");
    assert_eq!(ends(&back), [WaitEnd::Replaced]);
    kit.must(3, suspend(ANNA));
    kit.wait(Span::days(3));
    assert_eq!(row(&kit, ANNA).state, MemberState::Suspended);
    // And whoever is removed does not come back either.
    kit.send_unseen(4, resume(ANNA)).expect("admitted");
    let removed = kit.send(
        3,
        Op::MemberRemove {
            member: member(ANNA),
        },
    );
    assert_eq!(
        ends(&removed.expect("admitted")),
        [WaitEnd::NotAllowedAnyMore]
    );
    kit.wait(Span::days(3));
    assert_eq!(row(&kit, ANNA).state, MemberState::Removed);
    everybody_reads_the_same(&kit);
}

#[test]
fn after_sixteen_times_he_is_invited_anew() {
    let mut kit = team();
    for _ in 0..MOST_AWAY {
        kit.must(3, suspend(ANNA));
        kit.must(4, resume(ANNA));
    }
    kit.must(3, suspend(ANNA));
    assert_eq!(
        kit.verdict(&kit.entry_by(4, &[], resume(ANNA))),
        Err(Refusal::Invalid(Invalid::Limit(
            "times that one person was suspended and came back"
        )))
    );
    // Whoever has nothing but the signed head reads all sixteen times in his row.
    let rows = kit.state.rows().expect("a tree");
    let his = kit.state.member_row(&member(ANNA)).expect("a row");
    assert_eq!(his.away.len(), MOST_AWAY);
    assert_eq!(read_back(&rows, ANNA), Ok(Row::Member(his)));
    everybody_reads_the_same(&kit);
}

/// The row of this member, as somebody reads it who trusts only the root.
fn read_back(rows: &TeamRows, n: u8) -> Result<Row, NoRow> {
    let Shown::There(way) = rows.show(&RowId::Member(member(n)))? else {
        panic!("member {n} is there");
    };
    let bytes = way.row.len();
    assert!(bytes <= ROW_MOST as usize, "the row has {bytes} bytes");
    open(&way, rows.size(), &rows.root())
}

/// A member with these times in his row, and with the largest numbers everywhere.
fn row_with(away: Vec<Away>) -> MemberRow {
    MemberRow {
        id: member(ANNA),
        kind: MemberKind::Person,
        role: Role::Owner,
        role_from: ChainSeq::new(u64::MAX),
        state: MemberState::Suspended,
        ends: Some(Stamp::from_secs(u64::MAX)),
        out_from: Some(ChainSeq::new(u64::MAX)),
        out_at: Some(Stamp::from_secs(u64::MAX)),
        away,
        key: Some(MemberKeyRow {
            from: ChainSeq::new(u64::MAX),
            id: KeyId::from_bytes([0xFF; KeyId::LEN]),
            state: KeyIs::Due,
        }),
    }
}

#[test]
fn a_row_has_room_for_sixteen_times_and_takes_them_only_in_their_order() {
    let moment = |n: u64| LogMoment {
        place: ChainSeq::new(u64::MAX - n),
        at: Stamp::from_secs(u64::MAX - n),
    };
    let time = |from: u64, to: u64| Away {
        from: moment(from),
        to: moment(to),
    };
    // The oldest one first: the numbers count down to the largest one.
    let times = |many: u64| -> Vec<Away> {
        let all = (0..many).rev();
        all.map(|n| time(2 * n + 1, 2 * n)).collect()
    };
    let there_and_back = |away: Vec<Away>| -> Result<(), NoRow> {
        let row = Row::Member(row_with(away));
        let rows = TeamRows::of([row.clone()])?;
        let read = read_back(&rows, ANNA)?;
        assert_eq!(read, row);
        Ok(())
    };
    assert_eq!(there_and_back(Vec::new()), Ok(()));
    assert_eq!(there_and_back(times(16)), Ok(()));
    for (what, away) in [
        ("one more than there can be", times(17)),
        ("it ends before it begins", vec![time(1, 2)]),
        ("the later one first", vec![time(3, 2), time(7, 6)]),
        ("one inside the other", vec![time(9, 2), time(7, 6)]),
    ] {
        let refused = there_and_back(away);
        assert!(
            matches!(refused, Err(NoRow::Bytes(_))),
            "{what}: {refused:?}"
        );
    }
}

/// Rob is in a group, and after his suspension he still is.
#[test]
fn whoever_comes_back_is_in_the_groups_that_he_had() {
    let mut kit = SignedKit::new(AccountKind::Team);
    kit.make_group(1, None);
    kit.enrol(3, Role::Admin, &[], None);
    kit.enrol(7, Role::Member, &[1], None);
    kit.wait(NEW_IN_THE_ROLE);
    let his_groups = |kit: &SignedKit| {
        let then = kit.state.at_place(head(kit)).expect("it is read");
        then.groups_of(&member(7), kit.stamp())
    };
    assert_eq!(his_groups(&kit), [group(1)]);
    kit.must(3, suspend(7));
    assert!(his_groups(&kit).is_empty());
    kit.must(3, resume(7));
    assert_eq!(his_groups(&kit), [group(1)]);
}
