//! The regular work.

use std::cell::Cell;

use azlin_keys::UnixTime;
use azlin_regbase::{DayStart, DeviceId};

use super::support::{entry, Failing, TODAY};
use crate::apply::{Applied, ApplyCtx, Sure};
use crate::dispatch::tick::{tick, TickCmd};
use crate::dispatch::{apply, Answer, Command, Entry, Stopped};
use crate::erase::EraseCmd;
use crate::error::{ApplyError, StoreError};
use crate::rows::DeviceState;
use crate::store::{Change, PageLimit, RegistryRead};
use crate::testkit::{FaultyRead, Fixture};

const ALL: TickCmd = TickCmd {
    limit: PageLimit::MAX,
};

/// The first second after the week in which somebody could have let the phone of [`waiting`] in.
const A_WEEK_LATER: u64 = 8 * 86_400;

/// An account with a new phone that nobody has let in.
fn waiting() -> (Fixture, DeviceId) {
    let mut fx = Fixture::personal();
    let phone = fx.add_device(fx.account, fx.owner, DeviceState::Pending);
    let mut row = fx.reg.device(&phone).expect("the store answers");
    let row = row.as_mut().expect("it was added");
    row.last_seen = DayStart::of(UnixTime::from_secs(TODAY));
    fx.reg.seed(&[Change::PutDevice(row.clone())]);
    (fx, phone)
}

/// When a phone counts that somebody has let in is tested in `team_log`: its list says it, and no clock.
#[test]
fn a_phone_that_nobody_lets_in_is_forgotten_after_a_week() {
    let (mut fx, phone) = waiting();
    let state = |fx: &Fixture| {
        fx.reg
            .device(&phone)
            .expect("the store answers")
            .map(|row| row.state)
    };
    for (secs, expected) in [
        (A_WEEK_LATER - 1, DeviceState::Pending),
        (A_WEEK_LATER, DeviceState::Revoked),
    ] {
        let applied =
            apply(&fx.reg, &entry(&fx, secs), &Command::Tick(ALL)).expect("the store answers");
        assert!(matches!(applied.reply, Answer::Tick(_)));
        fx.commit(&applied).expect("the store takes it");
        assert_eq!(state(&fx), Some(expected), "after {secs} seconds");
    }
}

/// Somebody cuts the servers off from the time servers. What is over by their clocks stays until they agree on the time again.
#[test]
fn the_regular_work_waits_until_the_servers_agree_on_the_time() {
    let (fx, _) = waiting();
    let sure = entry(&fx, A_WEEK_LATER);
    let unsure = Entry {
        ctx: ApplyCtx {
            sure: Sure::NotAgreed,
            ..sure.ctx
        },
        ..sure
    };
    let goes_on = Command::Erase(EraseCmd::GoOn {
        account: fx.account,
    });
    for order in [Command::Tick(ALL), goes_on] {
        let waits = Applied::nothing(Answer::Stopped(Stopped::TimeNotAgreed));
        assert_eq!(apply(&fx.reg, &unsure, &order), Ok(waits), "{order:?}");
        let done = apply(&fx.reg, &sure, &order).expect("the store answers");
        assert!(done.reply.refusal().is_none(), "{:?}", done.reply);
    }
}

#[test]
fn every_part_goes_through_on_an_account_in_order() {
    let (fx, _) = waiting();
    let done = tick(&fx.reg, &entry(&fx, A_WEEK_LATER), &ALL).expect("the store answers");
    let parts = done.reply;
    assert!(parts.teams.is_ok(), "{:?}", parts.teams);
    assert!(parts.begins.is_ok(), "{:?}", parts.begins);
    assert!(parts.revocations.is_ok(), "{:?}", parts.revocations);
    assert!(parts.invitations.is_ok(), "{:?}", parts.invitations);
    assert!(parts.accounts.is_ok(), "{:?}", parts.accounts);
    assert!(parts.keys.is_ok(), "{:?}", parts.keys);
    assert!(parts.sync.is_ok(), "{:?}", parts.sync);
}

#[test]
fn a_store_that_fails_in_any_read_ends_the_tick() {
    let (fx, _) = waiting();
    let entry = entry(&fx, A_WEEK_LATER);
    let counted = FaultyRead::new(&fx.reg, usize::MAX);
    let whole = tick(&counted, &entry, &ALL).expect("no read fails");
    assert!(!whole.changes.is_empty());
    for nth in 1..=counted.calls() {
        assert_eq!(
            tick(&FaultyRead::new(&fx.reg, nth), &entry, &ALL),
            Err(ApplyError::Store(StoreError::Unavailable)),
            "read {nth}"
        );
    }
}

/// A list that is longer than anybody reads is found again in the next run, on every server. It must not keep
/// an old key of the group alive.
#[test]
fn a_list_that_is_too_long_stops_one_part_and_the_others_go_on() {
    let (fx, _) = waiting();
    let entry = entry(&fx, A_WEEK_LATER);
    let counted = FaultyRead::new(&fx.reg, usize::MAX);
    let whole = tick(&counted, &entry, &ALL).expect("no read fails").reply;
    for nth in 0..counted.calls() {
        let store = Failing {
            reg: fx.reg.clone(),
            why: StoreError::TooLarge("a list"),
            commits: None,
            reads: Cell::new(Some(nth)),
        };
        let done = tick(&store, &entry, &ALL).expect("the disk is whole");
        let parts = done.reply;
        let stopped = [
            parts.teams.is_err(),
            parts.begins.is_err(),
            parts.revocations.is_err(),
            parts.invitations.is_err(),
            parts.accounts.is_err(),
            parts.keys.is_err(),
            parts.sync.is_err(),
        ];
        let stopped = stopped.into_iter().filter(|stopped| *stopped).count();
        assert!(stopped <= 1, "read {nth}: {stopped} parts");
        if parts.keys.is_ok() {
            assert_eq!(parts.keys, whole.keys, "read {nth}");
        }
    }
}
