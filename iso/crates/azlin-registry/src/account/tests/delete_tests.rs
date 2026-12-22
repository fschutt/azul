//! S9D-15: the deletion's cool-off.

use azlin_contract::ReadOnlyWhy;
use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, AccountKind, DayStart};

use super::support::{account_id, at, day, done, facts, holds_of, op_facts, paid_row, World, BASE};
use crate::account::{
    purge_day, purge_is_due, AccountOutcome, AccountRefusal, AccountWrite, DeleteFacts,
    OperatorAction, DELETE_COOLOFF,
};
use crate::digest::registry_digest;
use crate::rows::{AccountState, Holds, LogAction};

fn request(account: AccountId) -> DeleteFacts {
    DeleteFacts::Requested {
        account,
        entry_hash: [7; 32],
    }
}

fn cancel(account: AccountId) -> DeleteFacts {
    DeleteFacts::Cancelled {
        account,
        entry_hash: [8; 32],
    }
}

/// A world with one account paid until day 100.
fn world_with(account: AccountId) -> World {
    World::with_account(&paid_row(account, AccountKind::Personal, day(100)))
}

/// S9D-15 `the_delete_cooloff` [M], steps 1 to 3 of section 5.17: a request moves a writable, a
/// read-only and a locked account to `deleting` and sets the day the purge is due; before that day the
/// tick lists nothing; on it the tick lists the account and changes nothing else; a cancel before the
/// end brings the account back to the state it derives.
#[test]
fn s9d_15_the_delete_cooloff() {
    let account = account_id(1);
    // (the lapse before the request, the request's stamp, the day the purge is due, the state a cancel
    // brings back, its holds)
    for (sweep_at, requested, due_day, back, back_holds) in [
        (
            None,
            at(5, 7_200),
            day(20),
            AccountState::Writable,
            Holds::empty(),
        ),
        (
            Some(at(120, 0)),
            at(121, 0),
            day(135),
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Unpaid]),
        ),
        (
            Some(at(300, 0)),
            at(301, 0),
            day(315),
            AccountState::Locked,
            holds_of(&[ReadOnlyWhy::Archived]),
        ),
    ] {
        let mut world = world_with(account);
        if let Some(when) = sweep_at {
            world.sweep(when, 20);
        }
        let applied = world.delete_applied(request(account), requested);
        assert_eq!(
            applied.reply,
            done(
                account,
                AccountWrite::Updated,
                AccountState::Deleting,
                Holds::empty()
            ),
            "{due_day:?}"
        );
        assert!(applied.events.is_empty() && applied.effects.is_empty());
        let row = world.account(&account);
        assert_eq!(
            (row.state, row.holds),
            (AccountState::Deleting, Holds::empty())
        );
        assert_eq!(row.step_due, Some(due_day));
        // the request day is in the log, and nothing more than that
        let log = world.log(&account);
        let line = log.last().unwrap();
        assert_eq!(line.action, LogAction::DeleteRequested);
        assert_eq!(line.at, DayStart::of(requested));
        assert_eq!(line.by, None);
        assert!(line.detail.is_empty());

        // before the day: nothing is due; on it: listed, and nothing else changes
        let digest = registry_digest(&world.reg).unwrap();
        let before_end = UnixTime::from_secs(due_day.start().as_secs() - 1);
        assert!(!purge_is_due(&row, before_end));
        assert!(world.sweep(before_end, 20).purge_due.is_empty());
        let on_the_day = world.sweep_applied(due_day.start(), 20);
        assert_eq!(on_the_day.reply.purge_due, vec![account]);
        assert_eq!(on_the_day.reply.stepped, 0);
        assert!(on_the_day.changes.is_empty());
        assert!(purge_is_due(&row, due_day.start()));
        assert_eq!(registry_digest(&world.reg).unwrap(), digest);
        // and it stays listed until it is purged
        let later = world.sweep(at(10_000, 0), 20);
        assert_eq!(later.purge_due, vec![account]);

        // a cancel: back to the derived state, with its line
        let mut world = world_with(account);
        if let Some(when) = sweep_at {
            world.sweep(when, 20);
        }
        world.delete(request(account), requested);
        let cancelled = world.delete_applied(cancel(account), requested);
        assert_eq!(
            cancelled.reply,
            done(account, AccountWrite::Updated, back, back_holds),
            "{due_day:?}"
        );
        let row = world.account(&account);
        assert_eq!((row.state, row.holds), (back, back_holds));
        assert!(world
            .lines(&account)
            .contains(&(LogAction::DeleteCancelled, String::new())));
        assert!(world.sweep(due_day.start(), 20).purge_due.is_empty());
    }
}

/// The purge day is the first day start at or after the request plus the cool-off: never fewer than 14
/// times 24 hours.
#[test]
fn s9d_15_the_purge_day_is_never_shorter_than_the_cooloff() {
    assert_eq!(DELETE_COOLOFF.as_secs(), 14 * 86_400);
    for (now, expected) in [
        (at(5, 0), Some(day(19))),
        (at(5, 1), Some(day(20))),
        (at(5, 86_399), Some(day(20))),
        (at(6, 0), Some(day(20))),
    ] {
        assert_eq!(purge_day(now), expected, "{now:?}");
        // never shorter than the cool-off
        let due = purge_day(now).unwrap().start().as_secs();
        assert!(due >= now.as_secs() + DELETE_COOLOFF.as_secs());
        assert!(due < now.as_secs() + DELETE_COOLOFF.as_secs() + 86_400);
    }
    assert_eq!(purge_day(UnixTime::from_secs(u64::MAX)), None);
    assert_eq!(BASE % 86_400, 0);
}

/// A repeat of the request is a repeat: nothing changes, the day does not move.
#[test]
fn s9d_15_a_request_is_idempotent() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.delete(request(account), at(5, 0));
    let held = world.account(&account);
    let again = world.delete_applied(request(account), at(9, 0));
    assert_eq!(
        again.reply,
        done(
            account,
            AccountWrite::Unchanged,
            AccountState::Deleting,
            Holds::empty()
        )
    );
    assert!(again.changes.is_empty());
    assert_eq!(world.account(&account), held);
}

/// `Cancelled` on an account that is not being deleted is `Conflict(not_deleting)`; both facts for an
/// account that does not exist are `not_found`.
#[test]
fn s9d_15_a_cancel_needs_a_deletion() {
    let account = account_id(1);
    let mut world = world_with(account);
    let before = registry_digest(&world.reg).unwrap();
    let refused = world.delete_applied(cancel(account), at(1, 0));
    assert_eq!(
        refused.reply,
        AccountOutcome::Refused(AccountRefusal::NotDeleting)
    );
    assert!(refused.changes.is_empty());
    for facts in [request(account_id(9)), cancel(account_id(9))] {
        let missing = world.delete_applied(facts, at(1, 0));
        assert_eq!(
            missing.reply,
            AccountOutcome::Refused(AccountRefusal::NoSuchAccount)
        );
        assert!(missing.changes.is_empty());
    }
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
}

/// S9D-15: an entitlement or a payment during `deleting` does not leave it, and does not move the day
/// the purge is due.
#[test]
fn s9d_15_a_payment_during_deleting_does_not_leave_it() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.put("v1", facts(account, 1), at(0, 0));
    world.delete(request(account), at(5, 0));
    let due = world.account(&account).step_due;
    assert_eq!(due, Some(day(19)));
    let mut paid = facts(account, 2);
    paid.period_until = Some(day(900));
    paid.seats = 12;
    world.put("v2", paid, at(6, 0));
    let row = world.account(&account);
    assert_eq!(row.state, AccountState::Deleting);
    assert_eq!(row.step_due, due);
    assert_eq!(row.seats, 12);
    // the lapse does not leave it either
    world.sweep(at(1_000, 0), 20);
    assert_eq!(world.account(&account).state, AccountState::Deleting);
}

/// A cancel after the cool-off and before the purge is accepted: it only ever keeps data.
#[test]
fn s9d_15_a_late_cancel_is_accepted() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.delete(request(account), at(5, 0));
    assert_eq!(world.sweep(at(30, 0), 20).purge_due, vec![account]);
    let outcome = world.delete(cancel(account), at(30, 5));
    assert!(
        matches!(outcome, AccountOutcome::Done(reply) if reply.state == AccountState::Writable)
    );
    assert!(world.sweep(at(31, 0), 20).purge_due.is_empty());
}

/// A ban holds the account: a request on a banned account is refused; a ban set on an account being
/// deleted ends the deletion; the deletion does not come back with the unban.
#[test]
fn s9d_15_a_ban_and_a_deletion() {
    let account = account_id(1);
    // a request on a banned account (in the grace, and after it)
    let mut world = world_with(account);
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(10) }, 1),
        at(1, 0),
    );
    let before = registry_digest(&world.reg).unwrap();
    let refused = world.delete_applied(request(account), at(2, 0));
    assert_eq!(
        refused.reply,
        AccountOutcome::Refused(AccountRefusal::AccountBanned)
    );
    assert!(refused.changes.is_empty());
    world.sweep(at(10, 0), 20);
    let locked = world.account(&account);
    let refused = world.delete_applied(request(account), at(11, 0));
    assert_eq!(
        refused.reply,
        AccountOutcome::Refused(AccountRefusal::AccountBanned)
    );
    assert_eq!(world.account(&account), locked);
    assert_ne!(registry_digest(&world.reg).unwrap(), before);

    // a ban on a deletion ends it
    let mut world = world_with(account);
    world.delete(request(account), at(5, 0));
    assert_eq!(world.account(&account).state, AccountState::Deleting);
    let banned = world.op_applied(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(20) }, 1),
        at(6, 0),
    );
    assert_eq!(
        banned.reply,
        done(
            account,
            AccountWrite::Updated,
            AccountState::Writable,
            Holds::empty()
        )
    );
    let row = world.account(&account);
    assert_eq!(row.ban_until, Some(day(20)));
    assert_eq!(row.step_due, Some(day(20)));
    assert!(world
        .lines(&account)
        .contains(&(LogAction::DeleteCancelled, "banned".to_string())));
    // no purge, ever, while the ban holds; after its end the account is locked
    assert!(world.sweep(at(25, 0), 20).purge_due.is_empty());
    assert_eq!(world.account(&account).state, AccountState::Locked);
    // the unban does not bring the deletion back
    world.op(
        "unban",
        op_facts(account, OperatorAction::Unban, 2),
        at(26, 0),
    );
    assert_eq!(world.account(&account).state, AccountState::Writable);
    assert!(world.sweep(at(60, 0), 20).purge_due.is_empty());
}

/// An account the operator marked archived keeps its mark through a deletion: a cancel brings it back
/// as archived, not as writable; a lapse-locked account that is deleted comes back as the lapse says.
#[test]
fn s9d_15_an_archived_account_keeps_its_mark() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.sweep(at(300, 0), 20);
    world.op(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(300, 5),
    );
    let marked = world.account(&account);
    assert_eq!(marked.state, AccountState::Archived);
    world.delete(request(account), at(301, 0));
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Deleting, holds_of(&[ReadOnlyWhy::Archived]))
    );
    // a payment meanwhile does not lift it
    let mut paid = facts(account, 1);
    paid.period_until = Some(day(900));
    world.put("v1", paid, at(302, 0));
    let outcome = world.delete(cancel(account), at(303, 0));
    assert!(
        matches!(outcome, AccountOutcome::Done(reply) if reply.state == AccountState::Archived)
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Archived, holds_of(&[ReadOnlyWhy::Archived]))
    );
    assert_eq!(row.step_due, None);
}

/// A deletion keeps the operator's hold, and an operator's release of the archive mark during the
/// deletion takes the carried mark away.
#[test]
fn s9d_15_the_holds_a_deletion_carries() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.op("lock", op_facts(account, OperatorAction::Lock, 1), at(1, 0));
    world.delete(request(account), at(2, 0));
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Deleting, holds_of(&[ReadOnlyWhy::Operator]))
    );
    let cancelled = world.delete(cancel(account), at(3, 0));
    assert!(matches!(
        cancelled,
        AccountOutcome::Done(reply)
            if reply.state == AccountState::ReadOnly && reply.holds == holds_of(&[ReadOnlyWhy::Operator])
    ));

    // the release of a carried mark
    let mut world = world_with(account);
    world.sweep(at(300, 0), 20);
    world.op(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(300, 5),
    );
    world.delete(request(account), at(301, 0));
    world.op(
        "release",
        op_facts(account, OperatorAction::ArchiveRelease, 2),
        at(302, 0),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Deleting, Holds::empty())
    );
    let cancelled = world.delete(cancel(account), at(303, 0));
    assert!(matches!(
        cancelled,
        AccountOutcome::Done(reply)
            if reply.state == AccountState::Locked && reply.holds == holds_of(&[ReadOnlyWhy::Archived])
    ));
}
