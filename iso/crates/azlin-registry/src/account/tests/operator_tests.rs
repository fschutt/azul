//! S9D-10 to S9D-14: the operator's rows: the ban, the unban, the signature and the order, lock and
//! unlock, the links and the archive mark.

use azlin_cluster_map::keys::MapTrust;
use azlin_contract::ReadOnlyWhy;
use azlin_links::PublicLinkId;
use azlin_regbase::{AccountId, AccountKind};
use azlin_wire::verbs::{Audience, LinkKind};

use super::support::{
    account_id, at, ctx_at, day, done, holds_of, op_facts, paid_row, signed, signed_on,
    with_map_keys, World,
};
use crate::account::{
    apply_operator, AccountOutcome, AccountRefusal, AccountWrite, OperatorAction, OperatorError,
    OperatorRowCmd, MAX_BAN_GRACE,
};
use crate::digest::registry_digest;
use crate::rows::{AccountDoor, AccountState, Holds, LogAction, LogActor};
use crate::said::Said;
use crate::share_rows::example::{self, link_id};
use crate::share_rows::{
    block_of, each_share_row, BlockRow, LinkBlock, LinkNow, Replaced, ShareFact, ShareRowOf,
};
use crate::space_rows::Further;
use crate::store::{Change, Overlay};

/// A world with one account paid until day 100 (writable).
fn world_with(account: AccountId) -> World {
    World::with_account(&paid_row(account, AccountKind::Personal, day(100)))
}

/// The refusal as an outcome.
fn refusal(refusal: AccountRefusal) -> AccountOutcome {
    AccountOutcome::Refused(refusal)
}

/// S9D-10 `a_ban_with_a_grace` [M]: `Ban` sets `ban_until` and clears nothing else; the stored state is
/// unchanged until the end; at the end the tick locks the account with the operator's hold and writes
/// one `ban_locked` line; nothing is scheduled for a purge.
#[test]
fn s9d_10_a_ban_with_a_grace() {
    let account = account_id(1);
    let row = paid_row(account, AccountKind::Personal, day(100));
    let mut world = World::with_account(&row);
    let applied = world.op_applied(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(20) }, 1),
        at(10, 3_600),
    );
    assert_eq!(
        applied.reply,
        done(
            account,
            AccountWrite::Updated,
            AccountState::Writable,
            Holds::empty()
        )
    );
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    let mut expected = row.clone();
    expected.ban_until = Some(day(20));
    expected.operator_seq = 1;
    expected.step_due = Some(day(20));
    assert_eq!(world.account(&account), expected);
    assert_eq!(
        world
            .log(&account)
            .first()
            .map(|line| (line.action, line.by)),
        Some((LogAction::Ban, Some(LogActor::Operator)))
    );

    // in the grace the stored state is unchanged and nothing is due
    let early = world.sweep_applied(at(19, 86_399), 20);
    assert_eq!(early.reply.stepped, 0);
    assert!(early.changes.is_empty());

    // at the end: locked with the operator's hold, one line, no purge
    let end = world.sweep_applied(at(20, 0), 20);
    assert_eq!(end.reply.stepped, 1);
    assert!(end.reply.purge_due.is_empty());
    let locked = world.account(&account);
    assert_eq!(locked.state, AccountState::Locked);
    assert_eq!(locked.holds, holds_of(&[ReadOnlyWhy::Operator]));
    assert_eq!(locked.ban_until, Some(day(20)));
    // the lapse is the only step ahead: no deletion and no purge is scheduled by a ban
    assert_eq!(locked.step_due, Some(day(114)));
    assert_eq!(
        world.lines(&account),
        vec![
            (LogAction::Ban, String::new()),
            (LogAction::BanLocked, "ban_ended".to_string())
        ]
    );
    assert!(world.sweep(at(500, 0), 20).purge_due.is_empty());
}

/// S9D-10: the end of a ban must lie behind the day of signing and within the longest grace of that
/// day; of a refused row the account keeps the sequence number and nothing else.
#[test]
fn s9d_10_a_ban_that_is_in_the_past_or_too_long_is_refused() {
    let account = account_id(1);
    let mut world = world_with(account);
    let today = 10;
    let now = at(today, 3_600);
    assert_eq!(MAX_BAN_GRACE.as_secs(), 30 * 86_400);
    for (n, until, expected) in [
        (1, day(9), refusal(AccountRefusal::BanInThePast)),
        // the grace would be over before it began
        (2, day(10), refusal(AccountRefusal::BanInThePast)),
        (3, day(41), refusal(AccountRefusal::GraceTooLong)),
        (4, day(1_000), refusal(AccountRefusal::GraceTooLong)),
    ] {
        let applied = world.op_applied(
            "ban",
            signed_on(
                op_facts(account, OperatorAction::Ban { until }, n),
                day(today),
            ),
            now,
        );
        assert_eq!(applied.reply, expected, "until {until:?}");
        assert_eq!(world.account(&account).operator_seq, n);
    }
    // the first day after today and the last day of the grace are fine
    for (n, until) in [(5, day(11)), (6, day(40))] {
        let outcome = world.op(
            "ban",
            signed_on(
                op_facts(account, OperatorAction::Ban { until }, n),
                day(today),
            ),
            now,
        );
        assert!(
            matches!(outcome, AccountOutcome::Done(_)),
            "until {until:?}"
        );
        assert_eq!(world.account(&account).ban_until, Some(until));
    }
}

/// Emil was banned on day 1, until day 10. On day 40 all servers burn, and the copy is from before the ban. The order comes to the registry again.
/// RED when it is refused as a ban of the past: then he is in again, for good.
#[test]
fn a_ban_that_comes_after_its_last_day_locks_at_once() {
    let account = account_id(1);
    let mut world = world_with(account);
    let ban = OperatorAction::Ban { until: day(10) };
    let ban = signed_on(op_facts(account, ban, 1), day(1));
    let outcome = world.op("ban", ban, at(40, 0));
    let locked = holds_of(&[ReadOnlyWhy::Operator]);
    assert_eq!(
        outcome,
        done(account, AccountWrite::Updated, AccountState::Locked, locked)
    );
    let row = world.account(&account);
    assert_eq!((row.ban_until, row.operator_seq), (Some(day(10)), 1));
    // the next order of the table took the ban away at that time, and it does so now
    world.op(
        "unban",
        op_facts(account, OperatorAction::Unban, 2),
        at(40, 1),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds, row.ban_until),
        (AccountState::Writable, Holds::empty(), None)
    );
}

/// Somebody has a map key for an hour. He signs an order with the highest number, or with one of next year. RED when it counts: then no order of
/// the operator comes after it.
#[test]
fn an_order_from_the_future_is_refused_and_uses_no_number() {
    let account = account_id(1);
    let mut world = world_with(account);
    let before = world.account(&account);
    let now = at(1, 0);
    let last = now.as_secs() + 86_400;
    let lock = |number| op_facts(account, OperatorAction::Lock, number);
    for (tag, facts) in [
        ("highest", lock(u64::MAX)),
        ("too high", lock(last + 1)),
        ("day after tomorrow", signed_on(lock(1), day(3))),
    ] {
        let applied = world.op_applied(tag, facts, now);
        let expected = refusal(AccountRefusal::IssuedInTheFuture);
        assert_eq!(applied.reply, expected, "{tag}");
        assert!(applied.changes.is_empty(), "{tag}");
    }
    assert_eq!(world.account(&account), before);

    // the operator goes on, also behind the highest number that counts
    let outcome = world.op("lock", signed_on(lock(last), day(2)), now);
    assert!(matches!(outcome, AccountOutcome::Done(_)), "{outcome:?}");
    let unlock = op_facts(account, OperatorAction::Unlock, last + 1);
    let outcome = world.op("unlock", unlock, at(1, 1));
    assert!(matches!(outcome, AccountOutcome::Done(_)), "{outcome:?}");
    assert_eq!(world.account(&account).state, AccountState::Writable);
}

/// A new `Ban` moves the end of a ban that is still in its grace; the same end again is a repeat; a
/// ban whose grace is over keeps the account locked and a new `Ban` gives it no new grace.
#[test]
fn s9d_10_a_second_ban() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(20) }, 1),
        at(1, 0),
    );
    // later end, then the same end again
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(25) }, 2),
        at(2, 0),
    );
    assert_eq!(world.account(&account).ban_until, Some(day(25)));
    let repeat = world.op_applied(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(25) }, 3),
        at(3, 0),
    );
    assert_eq!(
        repeat.reply,
        done(
            account,
            AccountWrite::Unchanged,
            AccountState::Writable,
            Holds::empty()
        )
    );
    assert_eq!(world.account(&account).operator_seq, 3);
    // the grace is over: locked; a new ban changes nothing
    world.sweep(at(26, 0), 20);
    assert_eq!(world.account(&account).state, AccountState::Locked);
    let again = world.op_applied(
        "ban",
        signed_on(
            op_facts(account, OperatorAction::Ban { until: day(50) }, 4),
            day(27),
        ),
        at(27, 0),
    );
    assert!(
        matches!(again.reply, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged)
    );
    assert_eq!(world.account(&account).operator_seq, 4);
    assert_eq!(world.account(&account).ban_until, Some(day(25)));
    assert_eq!(world.account(&account).state, AccountState::Locked);
}

/// S9D-11 `unban`: it clears `ban_until` and the lock the ban's end made; the account is then in the
/// state its entitlement implies: writable or read-only. Unban with no ban changes nothing.
#[test]
fn s9d_11_unban() {
    let account = account_id(1);
    for (unban_day, state, holds) in [
        (30, AccountState::Writable, Holds::empty()),
        (
            120,
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Unpaid]),
        ),
        (
            300,
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Unpaid]),
        ),
    ] {
        let mut world = world_with(account);
        world.op(
            "ban",
            op_facts(account, OperatorAction::Ban { until: day(10) }, 1),
            at(1, 0),
        );
        world.sweep(at(10, 0), 20);
        let banned = world.account(&account);
        assert_eq!(
            (banned.state, banned.holds),
            (AccountState::Locked, holds_of(&[ReadOnlyWhy::Operator]))
        );
        let outcome = world.op(
            "unban",
            op_facts(account, OperatorAction::Unban, 2),
            at(unban_day, 0),
        );
        assert_eq!(
            outcome,
            done(account, AccountWrite::Updated, state, holds),
            "day {unban_day}"
        );
        let row = world.account(&account);
        assert_eq!(row.ban_until, None);
        assert_eq!((row.state, row.holds), (state, holds));
        assert_eq!(row.operator_seq, 2);
        let lines = world.lines(&account);
        assert_eq!(lines.last(), Some(&(LogAction::Unban, String::new())));
    }
}

/// S9D-11: an `Unban` with no ban changes nothing; one in the grace clears only the ban (a lock the
/// operator set before stays).
#[test]
fn s9d_11_unban_without_a_ban_and_in_the_grace() {
    let account = account_id(1);
    let mut world = world_with(account);
    let nothing = world.op_applied(
        "unban",
        op_facts(account, OperatorAction::Unban, 1),
        at(1, 0),
    );
    assert_eq!(
        nothing.reply,
        done(
            account,
            AccountWrite::Unchanged,
            AccountState::Writable,
            Holds::empty()
        )
    );
    assert_eq!(world.account(&account).operator_seq, 1);

    world.op("lock", op_facts(account, OperatorAction::Lock, 2), at(2, 0));
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(20) }, 3),
        at(3, 0),
    );
    let outcome = world.op(
        "unban",
        op_facts(account, OperatorAction::Unban, 4),
        at(4, 0),
    );
    assert!(matches!(outcome, AccountOutcome::Done(_)));
    let row = world.account(&account);
    assert_eq!(row.ban_until, None);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::ReadOnly, holds_of(&[ReadOnlyWhy::Operator]))
    );
}

/// S9D-12 `operator_rows_are_signed_and_ordered` [M]: a row that does not verify is `forbidden` and
/// changes nothing (also for an account that does not exist); the sequence number decides; a replayed
/// old `Ban` after an `Unban` changes nothing; a row for an unknown account is `not_found`.
#[test]
fn s9d_12_operator_rows_are_signed_and_ordered() {
    let account = account_id(1);
    let mut world = world_with(account);
    let before = registry_digest(&world.reg).unwrap();

    // a row that does not verify: forbidden, no change; it says nothing about which accounts exist
    for error in [
        OperatorError::BadSignature,
        OperatorError::UnknownKey,
        OperatorError::KeyWindow,
        OperatorError::KeyRevoked,
        OperatorError::Malformed,
    ] {
        let signed_row = world.ops.refuse("bad", error);
        let applied = world.op_signed(signed_row, at(1, 0));
        assert_eq!(
            applied.reply,
            refusal(AccountRefusal::BadOperatorRow),
            "{error:?}"
        );
        assert!(applied.changes.is_empty());
    }
    let unknown_bytes = world.op_signed(signed("never taught"), at(1, 0));
    assert_eq!(unknown_bytes.reply, refusal(AccountRefusal::BadOperatorRow));
    assert_eq!(registry_digest(&world.reg).unwrap(), before);

    // a row for an unknown account
    let nobody = account_id(9);
    let missing = world.op_applied("lock", op_facts(nobody, OperatorAction::Lock, 1), at(1, 0));
    assert_eq!(missing.reply, refusal(AccountRefusal::NoSuchAccount));
    assert!(missing.changes.is_empty());

    // the replay: Ban(1), Unban(2), then the old Ban again: stale, and nothing changes
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(20) }, 1),
        at(1, 0),
    );
    world.op(
        "unban",
        op_facts(account, OperatorAction::Unban, 2),
        at(2, 0),
    );
    let settled = world.account(&account);
    assert_eq!(settled.ban_until, None);
    assert_eq!(settled.operator_seq, 2);
    let replay = world.op_signed(signed("ban"), at(3, 0));
    assert_eq!(replay.reply, AccountOutcome::Stale { current: 2 });
    assert!(replay.changes.is_empty());
    assert_eq!(world.account(&account), settled);
    // the same number is stale too, a lower one and zero as well
    for (tag, seq) in [("same", 2), ("lower", 1), ("zero", 0)] {
        let applied = world.op_applied(tag, op_facts(account, OperatorAction::Lock, seq), at(3, 0));
        assert_eq!(applied.reply, AccountOutcome::Stale { current: 2 }, "{tag}");
        assert!(applied.changes.is_empty());
    }
    // a higher number applies and is stored
    let higher = world.op("lock", op_facts(account, OperatorAction::Lock, 7), at(3, 0));
    assert!(matches!(higher, AccountOutcome::Done(reply) if reply.write == AccountWrite::Updated));
    assert_eq!(world.account(&account).operator_seq, 7);
}

/// S9D-12: two rows with the same sequence number in one batch: the first applies, the second is
/// stale (the batch's later entry sees the earlier one).
#[test]
fn s9d_12_two_rows_with_one_number_in_a_batch() {
    let account = account_id(1);
    let world = world_with(account);
    let first = world
        .ops
        .teach("lock", op_facts(account, OperatorAction::Lock, 5));
    let second = world.ops.teach(
        "links",
        op_facts(account, OperatorAction::LinksDisabled(true), 5),
    );
    let applied = apply_operator(
        &world.reg,
        &world.ops,
        &ctx_at(1, at(1, 0)),
        &OperatorRowCmd { signed: first },
    )
    .unwrap();
    assert!(matches!(applied.reply, AccountOutcome::Done(_)));
    let mut overlay = Overlay::new(&world.reg);
    overlay.push(&applied.changes);
    let stale = apply_operator(
        &overlay,
        &world.ops,
        &ctx_at(2, at(1, 0)),
        &OperatorRowCmd { signed: second },
    )
    .unwrap();
    assert_eq!(stale.reply, AccountOutcome::Stale { current: 5 });
    assert!(stale.changes.is_empty());
    // the base was never written: the dry run is a scratch view
    assert_eq!(world.account(&account).operator_seq, 0);
    assert!(!world.account(&account).links_disabled);
}

/// The check of an order gets the map keys that the registry holds and the leader's stamp, once for each order.
#[test]
fn s9d_12_the_verifier_gets_the_map_keys_and_the_stamp() {
    let account = account_id(1);
    let mut world = world_with(account);
    let trust = with_map_keys(&mut world.reg);
    world.op("lock", op_facts(account, OperatorAction::Lock, 1), at(4, 9));
    assert_eq!(world.ops.calls(), vec![(trust, at(4, 9))]);
}

/// A group that has taken no map yet knows no root key. The check gets no key then, so no real order passes it.
#[test]
fn a_group_without_a_map_trusts_no_key() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.op("lock", op_facts(account, OperatorAction::Lock, 1), at(4, 9));
    assert_eq!(world.ops.calls(), vec![(MapTrust::default(), at(4, 9))]);
}

/// S9D-13 `lock_and_unlock`: `Lock` is the operator's hold (read-only); `Unlock` takes only that hold
/// away; neither touches the lapse's holds; a lock on a locked account adds the hold and changes no
/// state; a repeat changes nothing.
#[test]
fn s9d_13_lock_and_unlock() {
    let account = account_id(1);
    let mut world = world_with(account);
    let applied = world.op_applied("lock", op_facts(account, OperatorAction::Lock, 1), at(1, 0));
    assert_eq!(
        applied.reply,
        done(
            account,
            AccountWrite::Updated,
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Operator])
        )
    );
    assert_eq!(
        world.lines(&account),
        vec![(LogAction::OperatorHold, "set".to_string())]
    );
    // a repeat leaves its number, and no line in the log
    let repeat = world.op_applied(
        "lock again",
        op_facts(account, OperatorAction::Lock, 2),
        at(2, 0),
    );
    assert!(
        matches!(repeat.reply, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged)
    );
    assert_eq!(world.account(&account).operator_seq, 2);

    let unlocked = world.op_applied(
        "unlock",
        op_facts(account, OperatorAction::Unlock, 3),
        at(3, 0),
    );
    assert_eq!(
        unlocked.reply,
        done(
            account,
            AccountWrite::Updated,
            AccountState::Writable,
            Holds::empty()
        )
    );
    assert_eq!(
        world.lines(&account),
        vec![
            (LogAction::OperatorHold, "set".to_string()),
            (LogAction::OperatorHold, "cleared".to_string())
        ]
    );
    let again = world.op_applied(
        "unlock again",
        op_facts(account, OperatorAction::Unlock, 4),
        at(4, 0),
    );
    assert!(
        matches!(again.reply, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged)
    );
}

/// S9D-13: the lock and the unlock leave the other holds alone: on an unpaid account the `Unpaid`
/// hold stays, on an archived one the `Archived` hold and the state; and an unlock does not lift a ban.
#[test]
fn s9d_13_lock_and_unlock_leave_the_other_holds_alone() {
    let account = account_id(1);
    // read-only by the lapse
    let mut world = world_with(account);
    world.sweep(at(120, 0), 20);
    world.op(
        "lock",
        op_facts(account, OperatorAction::Lock, 1),
        at(121, 0),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Unpaid, ReadOnlyWhy::Operator])
        )
    );
    world.op(
        "unlock",
        op_facts(account, OperatorAction::Unlock, 2),
        at(122, 0),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::ReadOnly, holds_of(&[ReadOnlyWhy::Unpaid]))
    );

    // archived: the lock adds the hold and changes no state
    let mut world = world_with(account);
    world.op(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(300, 0),
    );
    world.op(
        "lock",
        op_facts(account, OperatorAction::Lock, 2),
        at(301, 0),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (
            AccountState::Archived,
            holds_of(&[ReadOnlyWhy::Archived, ReadOnlyWhy::Operator])
        )
    );
    world.op(
        "unlock",
        op_facts(account, OperatorAction::Unlock, 3),
        at(302, 0),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Archived, holds_of(&[ReadOnlyWhy::Archived]))
    );

    // a finished ban: only an unban lifts it
    let mut world = world_with(account);
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(10) }, 1),
        at(1, 0),
    );
    world.sweep(at(10, 0), 20);
    let mut locked = world.account(&account);
    world.op(
        "unlock",
        op_facts(account, OperatorAction::Unlock, 2),
        at(11, 0),
    );
    locked.operator_seq = 2;
    assert_eq!(world.account(&account), locked);
}

/// S9D-14 `links_disabled_and_archive_marks`: `LinksDisabled` sets only its column.
#[test]
fn s9d_14_links_disabled() {
    let account = account_id(1);
    let row = paid_row(account, AccountKind::Personal, day(100));
    let mut world = World::with_account(&row);
    world.op(
        "off",
        op_facts(account, OperatorAction::LinksDisabled(true), 1),
        at(1, 0),
    );
    let mut expected = row.clone();
    expected.links_disabled = true;
    expected.operator_seq = 1;
    assert_eq!(world.account(&account), expected);
    // the same value again is a repeat
    world.op(
        "off again",
        op_facts(account, OperatorAction::LinksDisabled(true), 2),
        at(2, 0),
    );
    expected.operator_seq = 2;
    assert_eq!(world.account(&account), expected);
    world.op(
        "on",
        op_facts(account, OperatorAction::LinksDisabled(false), 3),
        at(3, 0),
    );
    let mut expected = row;
    expected.operator_seq = 3;
    assert_eq!(world.account(&account), expected);
    assert_eq!(
        world.lines(&account),
        vec![
            (LogAction::OperatorHold, "links_off".to_string()),
            (LogAction::OperatorHold, "links_on".to_string())
        ]
    );
}

/// A thief has Emil's laptop. The operator closes the account, and opens it again when Emil is back. His plan, his files and his ban stay as they
/// were, so the account is afterwards what it was before.
#[test]
fn an_account_is_closed_and_opened_again_and_keeps_all_it_has() {
    let account = account_id(1);
    let row = paid_row(account, AccountKind::Personal, day(100));
    let mut world = World::with_account(&row);
    let close = OperatorAction::Door(AccountDoor::Closed);
    let done = world.op_applied("close", op_facts(account, close, 1), at(1, 0));
    assert!(done.events.is_empty() && done.effects.is_empty());
    let mut expected = row.clone();
    expected.door = AccountDoor::Closed;
    expected.operator_seq = 1;
    assert_eq!(world.account(&account), expected);

    let again = world.op("close again", op_facts(account, close, 2), at(2, 0));
    assert!(
        matches!(again, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged),
        "{again:?}"
    );

    let reopen = OperatorAction::Door(AccountDoor::Open);
    world.op("reopen", op_facts(account, reopen, 3), at(3, 0));
    let mut expected = row;
    expected.operator_seq = 3;
    assert_eq!(world.account(&account), expected);
    assert_eq!(
        world.lines(&account),
        [
            (LogAction::OperatorHold, "closed".to_string()),
            (LogAction::OperatorHold, "reopened".to_string())
        ]
    );
}

/// Whoever closed the account keeps the signed order of last year that opened it.
#[test]
fn an_old_order_opens_no_closed_account() {
    let account = account_id(1);
    let mut world = world_with(account);
    let orders = [
        ("close", AccountDoor::Closed),
        ("reopen", AccountDoor::Open),
        ("close for good", AccountDoor::Closed),
    ];
    for (number, (tag, door)) in (1..).zip(orders) {
        let order = op_facts(account, OperatorAction::Door(door), number);
        world.op(tag, order, at(number, 0));
    }
    let again = world.op_signed(signed("reopen"), at(300, 0));
    assert_eq!(again.reply, AccountOutcome::Stale { current: 3 });
    assert_eq!(world.account(&account).door, AccountDoor::Closed);
}

/// A payment, the end of a paid time and the end of a ban change the state of an account. None of them opens it.
#[test]
fn a_payment_opens_no_closed_account() {
    let account = account_id(1);
    let mut world = world_with(account);
    let close = OperatorAction::Door(AccountDoor::Closed);
    world.op("close", op_facts(account, close, 1), at(1, 0));
    world.sweep(at(300, 0), 20);
    assert_eq!(world.account(&account).state, AccountState::ReadOnly);
    let mut paid = super::support::facts(account, 1);
    paid.period_until = Some(day(900));
    world.put("v1", paid, at(301, 0));
    let row = world.account(&account);
    assert_eq!(row.state, AccountState::Writable);
    assert_eq!(row.door, AccountDoor::Closed);
}

fn block(n: u8) -> OperatorAction {
    OperatorAction::Link {
        link: link_id(n),
        is: LinkBlock::Blocked,
    }
}

fn unblock(n: u8) -> OperatorAction {
    OperatorAction::Link {
        link: link_id(n),
        is: LinkBlock::NotBlocked,
    }
}

/// The row of the link `n`.
fn link(n: u8) -> LinkNow {
    let options = example::none_set(Audience::Anyone);
    let mut now = example::link(options, LinkKind::File, example::parts(Vec::new()));
    let mut what = now.what.header().clone();
    what.link = link_id(n);
    now.what = Said::new(what).unwrap();
    now
}

fn seed(world: &mut World, account: AccountId, fact: ShareFact) {
    let row = Change::PutShareRow(ShareRowOf { account, fact });
    world.reg.seed(&[row]);
}

fn is(world: &World, account: AccountId, link: PublicLinkId) -> LinkBlock {
    block_of(&world.reg, &account, &link).unwrap()
}

/// Every row of the links of an account, but for the ones of the operator.
fn rows_of_the_maker(world: &World, account: AccountId) -> Vec<ShareFact> {
    let mut rows = Vec::new();
    each_share_row(&world.reg, &account, std::ops::Bound::Unbounded, |row| {
        match row.fact {
            ShareFact::Block(_) => {}
            other => rows.push(other),
        }
        Ok::<_, crate::error::StoreError>(Further::Yes)
    })
    .unwrap();
    rows
}

/// Somebody reports one of two links. The order writes a row beside that one, and takes it back later. The rows that the maker writes stay as
/// they are, so nobody loses the count of the downloads.
#[test]
fn a_block_writes_beside_its_link_and_into_no_other_row() {
    let account = account_id(1);
    let mut world = world_with(account);
    for n in [7, 8] {
        seed(&mut world, account, ShareFact::Link(link(n)));
    }
    let before = rows_of_the_maker(&world, account);
    let row = world.account(&account);

    let done = world.op_applied("block", op_facts(account, block(8), 1), at(1, 0));
    let mut expected = row.clone();
    expected.operator_seq = 1;
    let beside = ShareFact::Block(BlockRow {
        link: link_id(8),
        is: LinkBlock::Blocked,
        at: at(1, 0),
    });
    assert_eq!(
        done.changes[..2],
        [
            Change::PutAccount(expected),
            Change::PutShareRow(ShareRowOf {
                account,
                fact: beside
            }),
        ]
    );
    assert_eq!(is(&world, account, link_id(8)), LinkBlock::Blocked);
    assert_eq!(is(&world, account, link_id(7)), LinkBlock::NotBlocked);

    let again = world.op("block again", op_facts(account, block(8), 2), at(2, 0));
    assert!(
        matches!(again, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged),
        "{again:?}"
    );
    world.op("unblock", op_facts(account, unblock(8), 3), at(3, 0));
    assert_eq!(is(&world, account, link_id(8)), LinkBlock::NotBlocked);
    assert_eq!(rows_of_the_maker(&world, account), before);
    assert_eq!(
        world.lines(&account),
        [
            (LogAction::OperatorHold, "link_blocked".to_string()),
            (LogAction::OperatorHold, "link_unblocked".to_string())
        ]
    );
}

/// The operator mistypes the account, or the link. RED when an order about Anna's account shuts a link of Bob.
#[test]
fn a_block_finds_only_a_link_of_the_account_that_it_names() {
    let (anna, bob) = (account_id(1), account_id(2));
    let mut world = world_with(anna);
    let bobs = paid_row(bob, AccountKind::Personal, day(100));
    world.reg.seed(&[Change::PutAccount(bobs)]);
    seed(&mut world, bob, ShareFact::Link(link(8)));
    for (number, action) in (1..).zip([block(8), block(9), unblock(9)]) {
        let tag = format!("order {number}");
        let refused = world.op(&tag, op_facts(anna, action, number), at(1, 0));
        assert_eq!(refused, refusal(AccountRefusal::NoSuchLink));
    }
    assert_eq!(is(&world, bob, link_id(8)), LinkBlock::NotBlocked);
}

/// Somebody reports a poster. Before the operator reads it, its maker has given the link a new key twice, and each time it has got another
/// address.
#[test]
fn a_block_goes_to_the_address_that_the_link_has_by_now() {
    let account = account_id(1);
    let mut world = world_with(account);
    for (old, new) in [(6, 7), (7, 8)] {
        let replaced = Replaced {
            link: link_id(old),
            to: link_id(new),
            at: at(0, 1),
        };
        seed(&mut world, account, ShareFact::Replaced(replaced));
    }
    seed(&mut world, account, ShareFact::Link(link(8)));
    world.op("block", op_facts(account, block(6), 1), at(1, 0));
    assert_eq!(is(&world, account, link_id(8)), LinkBlock::Blocked);
    // the operator takes it back with the address that he has in his mail
    world.op("unblock", op_facts(account, unblock(7), 2), at(2, 0));
    assert_eq!(is(&world, account, link_id(8)), LinkBlock::NotBlocked);
}

/// S9D-14: `ArchiveMark` sets the state `Archived` when nobody pays for the account, else it is a conflict;
/// `ArchiveRelease` gives the state back to the derivation.
#[test]
fn s9d_14_archive_marks() {
    let account = account_id(1);

    // somebody pays: a conflict, also when the operator has locked the account
    let mut world = world_with(account);
    let refused = world.op_applied(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(1, 0),
    );
    assert_eq!(refused.reply, refusal(AccountRefusal::StillPaid));
    world.op("lock", op_facts(account, OperatorAction::Lock, 2), at(2, 0));
    let refused = world.op_applied(
        "mark again",
        op_facts(account, OperatorAction::ArchiveMark, 3),
        at(3, 0),
    );
    assert_eq!(refused.reply, refusal(AccountRefusal::StillPaid));
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::ReadOnly, holds_of(&[ReadOnlyWhy::Operator]))
    );

    // the period is over and the two weeks after it are not: whoever pays three days late finds his files where they were
    let mut world = world_with(account);
    for (number, now) in [(1, at(103, 0)), (2, at(114, 0))] {
        let early = op_facts(account, OperatorAction::ArchiveMark, number);
        let refused = world.op_applied("mark in the two weeks", early, now);
        assert_eq!(refused.reply, refusal(AccountRefusal::StillPaid));
    }
    // one second after the two weeks
    let applied = world.op_applied(
        "mark after the two weeks",
        op_facts(account, OperatorAction::ArchiveMark, 3),
        at(114, 1),
    );
    assert_eq!(
        applied.reply,
        done(
            account,
            AccountWrite::Updated,
            AccountState::Archived,
            holds_of(&[ReadOnlyWhy::Archived])
        )
    );

    // nobody has paid (the tick has not written it yet: the state it derives counts)
    let mut world = world_with(account);
    let applied = world.op_applied(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(300, 0),
    );
    assert_eq!(
        applied.reply,
        done(
            account,
            AccountWrite::Updated,
            AccountState::Archived,
            holds_of(&[ReadOnlyWhy::Archived])
        )
    );
    assert_eq!(world.account(&account).step_due, None);
    assert_eq!(
        world.lines(&account),
        vec![(LogAction::Archived, "marked".to_string())]
    );
    // a repeat
    let repeat = world.op_applied(
        "mark again",
        op_facts(account, OperatorAction::ArchiveMark, 2),
        at(301, 0),
    );
    assert_eq!(
        repeat.reply,
        done(
            account,
            AccountWrite::Unchanged,
            AccountState::Archived,
            holds_of(&[ReadOnlyWhy::Archived])
        )
    );

    // release: still not paid for, the account is read again
    let released = world.op(
        "release",
        op_facts(account, OperatorAction::ArchiveRelease, 3),
        at(302, 0),
    );
    assert_eq!(
        released,
        done(
            account,
            AccountWrite::Updated,
            AccountState::ReadOnly,
            holds_of(&[ReadOnlyWhy::Unpaid])
        )
    );
    assert_eq!(
        world.lines(&account),
        [
            (LogAction::Archived, "marked".to_string()),
            (LogAction::ArchiveRestored, "released".to_string())
        ],
        "nobody has paid, and nobody reads that somebody has"
    );
    // a release of an account that is not archived is a repeat
    let again = world.op_applied(
        "release again",
        op_facts(account, OperatorAction::ArchiveRelease, 4),
        at(303, 0),
    );
    assert!(
        matches!(again.reply, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged)
    );
}

/// The operator marks an account as archived, and the mark is refused because somebody pays for the
/// account. A year later nobody pays, and the order would be right. Whoever kept the signed row sends it again.
#[test]
fn a_refused_row_does_not_come_back_a_year_later() {
    let account = account_id(1);
    let mut world = world_with(account);
    let archive = op_facts(account, OperatorAction::ArchiveMark, 7);
    let refused = world.op("mark", archive, at(1, 0));
    assert_eq!(refused, refusal(AccountRefusal::StillPaid));
    world.sweep(at(300, 0), 20);
    let unpaid = world.account(&account);
    assert_eq!(unpaid.state, AccountState::ReadOnly);
    let again = world.op_signed(signed("mark"), at(300, 0));
    assert_eq!(again.reply, AccountOutcome::Stale { current: 7 });
    assert_eq!(world.account(&account), unpaid);
}

/// S9D-14: a release after a payment hands the account back as writable; a mark on an account whose ban is
/// over is allowed.
#[test]
fn s9d_14_release_after_a_payment_and_a_marked_ban() {
    let account = account_id(1);
    let mut world = world_with(account);
    world.sweep(at(300, 0), 20);
    world.op(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 1),
        at(300, 5),
    );
    // a payment while archived leaves the mark (S9D-07); the release brings the account back
    let mut paid = super::support::facts(account, 1);
    paid.period_until = Some(day(900));
    world.put("v1", paid, at(301, 0));
    assert_eq!(world.account(&account).state, AccountState::Archived);
    world.op(
        "release",
        op_facts(account, OperatorAction::ArchiveRelease, 2),
        at(302, 0),
    );
    let row = world.account(&account);
    assert_eq!(
        (row.state, row.holds),
        (AccountState::Writable, Holds::empty())
    );
    assert_eq!(row.step_due, Some(day(914)));

    // a ban's lock may be marked too
    let mut world = world_with(account);
    world.op(
        "ban",
        op_facts(account, OperatorAction::Ban { until: day(10) }, 1),
        at(1, 0),
    );
    world.sweep(at(10, 0), 20);
    let marked = world.op(
        "mark",
        op_facts(account, OperatorAction::ArchiveMark, 2),
        at(11, 0),
    );
    assert!(matches!(marked, AccountOutcome::Done(reply) if reply.state == AccountState::Archived));
}

/// S9D-14: every action needs its signed row: the double refuses it and nothing changes.
#[test]
fn s9d_14_every_action_needs_its_signed_row() {
    let account = account_id(1);
    let mut world = world_with(account);
    let before = registry_digest(&world.reg).unwrap();
    for action in [
        OperatorAction::Lock,
        OperatorAction::Unlock,
        OperatorAction::Ban { until: day(20) },
        OperatorAction::Unban,
        OperatorAction::Door(AccountDoor::Closed),
        OperatorAction::Door(AccountDoor::Open),
        OperatorAction::LinksDisabled(true),
        block(8),
        unblock(8),
        OperatorAction::ArchiveMark,
        OperatorAction::ArchiveRelease,
    ] {
        let unsigned = world
            .ops
            .refuse(&format!("{action:?}"), OperatorError::BadSignature);
        let applied = world.op_signed(unsigned, at(1, 0));
        assert_eq!(
            applied.reply,
            refusal(AccountRefusal::BadOperatorRow),
            "{action:?}"
        );
        assert!(applied.changes.is_empty());
    }
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
}

/// An operator row emits no event and no effect, and every line it writes names the operator.
#[test]
fn s9d_14_an_operator_row_writes_only_the_account() {
    let account = account_id(1);
    let mut world = world_with(account);
    let applied = world.op_applied("lock", op_facts(account, OperatorAction::Lock, 1), at(1, 0));
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    for change in &applied.changes {
        match change {
            Change::PutAccount(_) => {}
            Change::AppendLog(line) => assert_eq!(line.by, Some(LogActor::Operator)),
            other => panic!("a row wrote {other:?}"),
        }
    }
}
