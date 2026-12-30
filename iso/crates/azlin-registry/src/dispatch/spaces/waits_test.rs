//! What happens when an order that waited begins to count.

use azlin_contract::ReadOnlyWhy;
use azlin_regbase::AccountKind;
use azlin_spaces::{GrantRole, HistoryMode, SpaceOp, WaitEnd};
use azlin_wire::refuse::{Refusal as WireRefusal, WhyWait};
use azlin_wire::verbs::{MissingWrap, Rest, WrapKind};

use super::super::bed::*;
use super::super::fetch::{missing, space_head_of, NoRight};
use super::super::lists::NoMemory;
use super::super::Refused;
use super::*;
use crate::apply::{Sure, TimeNotAgreed};
use crate::digest::registry_digest;
use crate::error::StoreError;
use crate::rows::{AccountState, Holds};
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::testkit::{FaultyRead, Fixture};

/// Alice makes Carol a manager, and no passkey signed it. Nobody has touched the space since.
fn carol_waits() -> Bed {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.does(ALICE, grant(person(CAROL), GrantRole::Manager), Vec::new());
    bed
}

fn her_right(bed: &Bed) -> Option<GrantRole> {
    let key = SpaceRowKey::Of(SPACE, SpacePart::Grant(person(CAROL)));
    match bed.row(key) {
        Some(SpaceFact::Grant(_, grant)) => Some(grant.role),
        Some(other) => panic!("no right: {other:?}"),
        None => None,
    }
}

fn how_it_ended(bed: &Bed) -> Option<WaitEnd> {
    let entry = azlin_seams::ChainSeq::new(1);
    let key = SpaceRowKey::Of(SPACE, SpacePart::Took(entry));
    match bed.row(key) {
        Some(SpaceFact::Took(_, took)) => took.judged.wait,
        other => panic!("no such entry: {other:?}"),
    }
}

/// Until the day is over she has no right, however often the regular work comes. Then she has it, and somebody can wrap the key to her.
#[test]
fn an_order_that_waited_counts_when_its_time_has_come() {
    let mut bed = carol_waits();
    let begins = bed
        .list()
        .waiting()
        .map(|waiting| waiting.counts_from)
        .min();
    let begins = begins.expect("an order that waits").as_secs();
    for now in [begins - 3_600, begins - 1] {
        bed.now = now;
        let applied = bed.ends_waits(&bed.reg, &NoMemory);
        assert_eq!(applied, Ok(Applied::nothing(())));
        assert_eq!((her_right(&bed), how_it_ended(&bed)), (None, None));
        assert!(matches!(bed.may_fetch(CAROL), Err(NoRight)));
    }
    bed.now = begins;
    // The key for her is still missing. Somebody who can bring it has to hear of it, and no entry comes.
    let applied = bed.ends_waits(&bed.reg, &NoMemory);
    let hears = |event: &DerivedEvent| {
        event.subject == EventSubject::Space(SPACE)
            && event.audience == Audience::AllDevicesOfAccount
    };
    assert!(applied.is_ok_and(|applied| applied.events.iter().any(hears)));
    bed.does_the_regular_work();
    assert_eq!(her_right(&bed), Some(GrantRole::Manager));
    assert_eq!(how_it_ended(&bed), Some(WaitEnd::Counts));
    assert!(bed.may_fetch(CAROL).is_ok());

    let team = bed.team();
    let keys = team.keys_now(at(bed.now)).expect("the whole log");
    let hers = MissingWrap {
        kind: WrapKind::SpaceKey,
        recipient: bed.key_of(&person(CAROL)).expect("her key"),
    };
    let who = missing(&bed.reg, &bed.list(), &keys, None, None, 10);
    assert_eq!(who, Ok((vec![hers], Rest::End)));

    // It ended once. The next round has nothing to do, and a server without a memory reads the same list.
    let again = bed.ends_waits(&bed.reg, &NoMemory);
    assert_eq!(again, Ok(Applied::nothing(())));
}

/// A program on Anna's computer made Carol a manager. Anna sees it and stops it, and nobody has paid for the account meanwhile. The order that
/// does that comes with the message that takes a right away.
#[test]
fn an_order_that_waits_can_be_stopped() {
    let mut bed = carol_waits();
    let entry = bed.places().space.expect("a space");
    let mut row = Fixture::new().account_row(account(), AccountKind::Team);
    row.state = AccountState::ReadOnly;
    let unpaid = Holds::empty().with(ReadOnlyWhy::Unpaid);
    row.holds = unpaid.expect("a reason that can be held");
    bed.commits(&[Change::PutAccount(row)]);
    bed.does(ALICE, SpaceOp::Stop { entry }, Vec::new());
    assert_eq!(how_it_ended(&bed), Some(WaitEnd::Stopped));
    bed.now += A_DAY;
    let nothing_waits = bed.ends_waits(&bed.reg, &NoMemory);
    assert_eq!(nothing_waits, Ok(Applied::nothing(())));
    assert_eq!(her_right(&bed), None);
}

/// Mallory's program made Carol a manager. She leaves the team in the evening, and her right never begins.
#[test]
fn whoever_left_before_the_time_came_gets_nothing() {
    let mut bed = carol_waits();
    bed.leaves(CAROL);
    bed.now += A_DAY;
    bed.does_the_regular_work();
    assert_eq!(her_right(&bed), None);
    assert_eq!(how_it_ended(&bed), Some(WaitEnd::NotAllowedAnyMore));
}

/// The next entry of the list ends the wait too, when it comes before the regular work. Afterwards the rows are the same.
#[test]
fn an_entry_ends_the_wait_like_the_regular_work() {
    let rows_after = |regular_work_first: bool| {
        let mut bed = carol_waits();
        bed.now += A_DAY;
        if regular_work_first {
            bed.does_the_regular_work();
        } else {
            bed.now += 10;
        }
        bed.lets_in(person(DAVE), GrantRole::Viewer);
        assert_eq!(her_right(&bed), Some(GrantRole::Manager));
        bed.rows()
    };
    assert_eq!(rows_after(true), rows_after(false));
}

/// A server whose disk fails says nothing about the wait, whichever row it was.
#[test]
fn a_read_that_fails_ends_no_wait() {
    let mut bed = carol_waits();
    bed.now += A_DAY;
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = bed.ends_waits(&rows, &NoMemory);
        if rows.calls() < nth {
            assert!(said.is_ok_and(|applied| !applied.changes.is_empty()));
            break;
        }
        assert_eq!(
            said,
            Err(ApplyError::Store(StoreError::Unavailable)),
            "read {nth}"
        );
        nth += 1;
    }
    assert!(nth > 3, "{nth} reads");
}

/// The servers have lost the time servers, and the clock of the group stands still. When it is known again it jumps by hours, and a day that began
/// before would be a short one. So nobody becomes a manager without a passkey now. Whoever counts at once is let in and taken out as always.
#[test]
fn no_wait_begins_while_the_time_stands_still() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.sure = Sure::NotAgreed;
    let before = registry_digest(&bed.reg);
    let manager = grant(person(CAROL), GrantRole::Manager);
    let refused = bed.is_refused(ALICE, manager.clone(), Vec::new());
    assert_eq!(refused, Refused::TimeNotAgreed(TimeNotAgreed));
    assert_eq!(registry_digest(&bed.reg), before);
    let WireRefusal::RetryAfter(says) = refused.told().0 else {
        panic!("she can try again later");
    };
    assert_eq!(says.why, WhyWait::Time);

    bed.lets_in(person(BOB), GrantRole::Viewer);
    assert!(bed.may_fetch(BOB).is_ok());
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
    assert!(bed.may_fetch(BOB).is_err());

    bed.sure = Sure::Agreed;
    bed.does(ALICE, manager, Vec::new());
    assert_eq!(bed.list().waiting().count(), 1);
}

/// Carol becomes a manager at noon. The servers have not agreed on the time since the morning, and Anna stops the order at three. It has not begun to
/// count, and the stop stands before noon in the list. So whoever reads the list later, and a server that starts anew, sees that it was stopped.
#[test]
fn a_stop_without_agreed_time_still_stops() {
    let mut bed = carol_waits();
    let entry = bed.places().space.expect("a space");
    let waiting = bed.list();
    let begins = waiting.waiting().map(|waiting| waiting.counts_from).min();
    let begins = begins.expect("an order that waits");
    bed.reg.agree_until(at(begins.as_secs() - 6 * 3_600));
    bed.sure = Sure::NotAgreed;
    bed.now = begins.as_secs() + 3 * 3_600;
    let nothing_ends = bed.ends_waits(&bed.reg, &NoMemory);
    assert_eq!(nothing_ends, Ok(Applied::nothing(())));

    // Another entry comes first. It does not end the wait either.
    bed.lets_in(person(BOB), GrantRole::Viewer);
    assert_eq!((her_right(&bed), how_it_ended(&bed)), (None, None));
    bed.does(ALICE, SpaceOp::Stop { entry }, Vec::new());
    assert_eq!(how_it_ended(&bed), Some(WaitEnd::Stopped));
    let log = LogOf::Space(SPACE);
    let stop = bed.reg.log_end(&account(), &log).expect("a registry");
    assert!(stop.expect("the entry").time < begins);

    // The time is known again, and it is far behind the end of the wait.
    bed.reg.agree_until(at(bed.now + A_DAY));
    bed.sure = Sure::Agreed;
    bed.now += A_DAY;
    let nothing_waits = bed.ends_waits(&bed.reg, &NoMemory);
    assert_eq!(nothing_waits, Ok(Applied::nothing(())));
    assert_eq!(bed.list().waiting().count(), 0);
    assert_eq!(her_right(&bed), None);
    assert!(bed.may_fetch(CAROL).is_err());
}

/// The same hours, and a phone reads the list before Anna stops the order. The head that it gets says the last second before noon, and so does the entry
/// that follows. A head with the time of three o'clock would be newer than an honest entry that it does not know of, and the phone would take the
/// servers for liars.
#[test]
fn a_stop_after_a_head_without_agreed_time_counts() {
    let mut bed = carol_waits();
    let entry = bed.places().space.expect("a space");
    let list = bed.list();
    let begins = list.waiting().map(|waiting| waiting.counts_from).min();
    let begins = begins.expect("an order that waits");
    let head = |bed: &Bed| {
        let checks = checks(bed.teams, &NoMemory);
        let head = space_head_of(&bed.reg, &checks, &account(), &SPACE, at(bed.now));
        let head = head.expect("a registry that answers").expect("a space");
        head.signed
    };
    let last = at(begins.as_secs() - 1);
    bed.now = begins.as_secs() + 3 * 3_600;
    assert_eq!(
        head(&bed),
        at(bed.now),
        "the time is known, and the wait is over"
    );

    bed.reg.agree_until(at(begins.as_secs() - 6 * 3_600));
    bed.sure = Sure::NotAgreed;
    assert_eq!(head(&bed), last);
    bed.does(ALICE, SpaceOp::Stop { entry }, Vec::new());
    assert_eq!(how_it_ended(&bed), Some(WaitEnd::Stopped));
    let log = LogOf::Space(SPACE);
    let stop = bed.reg.log_end(&account(), &log).expect("a registry");
    assert_eq!(stop.expect("the entry").time, last);
    assert_eq!(head(&bed), at(bed.now), "nothing waits any more");
}

/// Carol becomes a manager at noon, and Dave ten seconds later. The rows contradicted each other, so the mark names a time an hour later, and the servers
/// do not agree on the time since eleven. A head of half past twelve would let every device count Carol as a manager, and the servers do not.
/// Then they agreed on a time between the two, and the regular work has not come yet. Now the end of Dave's wait is the next one.
#[test]
fn a_head_ends_before_a_wait_that_the_mark_does_not_name() {
    let mut bed = carol_waits();
    bed.does(ALICE, grant(person(DAVE), GrantRole::Manager), Vec::new());
    let mut ends: Vec<u64> = bed
        .list()
        .waiting()
        .map(|w| w.counts_from.as_secs())
        .collect();
    ends.sort_unstable();
    let [carol, dave] = ends[..] else {
        panic!("two orders that wait: {ends:?}");
    };
    let mark = bed.reg.log_mark(&account(), &LogOf::Space(SPACE));
    let mark = LogMark {
        due: Some(at(carol + 3_600)),
        ..mark.expect("a registry that answers").expect("a list")
    };
    bed.commits(&[Change::PutLogMark(mark)]);
    let head = |bed: &Bed| {
        let checks = checks(bed.teams, &NoMemory);
        let head = space_head_of(&bed.reg, &checks, &account(), &SPACE, at(bed.now));
        head.expect("a registry that answers")
            .expect("a space")
            .signed
    };
    bed.sure = Sure::NotAgreed;
    bed.now = carol + 1_800;
    bed.reg.agree_until(at(carol - 3_600));
    assert_eq!(head(&bed), at(carol - 1));
    bed.reg.agree_until(at(carol));
    assert_eq!(head(&bed), at(dave - 1));
    // An entry gets the same time, so no device sees one that is older than a head without it.
    bed.lets_in(person(BOB), GrantRole::Viewer);
    let log = LogOf::Space(SPACE);
    let newest = bed.reg.log_end(&account(), &log).expect("a registry");
    assert_eq!(newest.expect("the entry").time, at(dave - 1));
}
