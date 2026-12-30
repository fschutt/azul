//! The regular work.

use azlin_keys::UnixTime;
use azlin_regbase::DeviceId;

use super::support::{entry, TODAY};
use crate::dispatch::tick::{tick, TickCmd};
use crate::dispatch::{apply, Answer, Command};
use crate::error::{ApplyError, StoreError};
use crate::rows::DeviceState;
use crate::store::{PageLimit, RegistryRead};
use crate::testkit::{settled_log, FaultyRead, Fixture};

const ALL: TickCmd = TickCmd {
    limit: PageLimit::MAX,
};

/// An account with a new phone that waits for one hour.
fn waiting() -> (Fixture, DeviceId) {
    let mut fx = Fixture::personal();
    let end = UnixTime::from_secs(TODAY + 3_600);
    let phone = fx.pending_device(fx.account, fx.owner, end);
    fx.reg.seed(&[settled_log(fx.account, end)]);
    (fx, phone)
}

#[test]
fn a_new_phone_counts_when_its_waiting_time_is_over() {
    let (mut fx, phone) = waiting();
    let state = |fx: &Fixture| {
        fx.reg
            .device(&phone)
            .expect("the store answers")
            .map(|row| row.state)
    };
    for (secs, expected) in [(3_599, DeviceState::Pending), (3_600, DeviceState::Active)] {
        let applied =
            apply(&fx.reg, &entry(&fx, secs), &Command::Tick(ALL)).expect("the store answers");
        assert!(matches!(applied.reply, Answer::Tick(_)));
        fx.commit(&applied).expect("the store takes it");
        assert_eq!(state(&fx), Some(expected), "after {secs} seconds");
    }
}

#[test]
fn every_part_goes_through_on_an_account_in_order() {
    let (fx, _) = waiting();
    let done = tick(&fx.reg, &entry(&fx, 3_600), &ALL).expect("the store answers");
    let parts = done.reply;
    assert!(parts.teams.is_ok(), "{:?}", parts.teams);
    assert!(parts.holds.is_ok(), "{:?}", parts.holds);
    assert!(parts.families.is_ok(), "{:?}", parts.families);
    assert!(parts.revocations.is_ok(), "{:?}", parts.revocations);
    assert!(parts.accounts.is_ok(), "{:?}", parts.accounts);
    assert!(parts.keys.is_ok(), "{:?}", parts.keys);
}

#[test]
fn a_store_that_fails_in_any_read_ends_the_tick() {
    let (fx, _) = waiting();
    let entry = entry(&fx, 3_600);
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
