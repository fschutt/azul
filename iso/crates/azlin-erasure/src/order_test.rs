//! Which order erases an account. That only a signed order gets as far as this, and that one person can stop it for 14 days, is tested in
//! `libs/teamlog`.

use azlin_regbase::AccountKind;

use super::*;
use crate::testing::{account, at_day, order_of, place, OTHER_ORDER};

const NEVER: LeaderTime = LeaderTime::from_secs(u64::MAX);

#[test]
fn an_order_that_counts_is_due() {
    let found = due_in(
        account(1),
        Some((place(7), at_day(14))),
        [].into_iter(),
        at_day(14),
    );
    let found = found.unwrap();
    assert_eq!(found.account(), account(1));
    assert_eq!(found.order(), place(7));
    assert_eq!(found.since(), at_day(14));
}

#[test]
fn an_account_without_an_order_is_never_due() {
    let empty = TeamState::empty(account(1), AccountKind::Business);
    for now in [at_day(0), at_day(4_000), NEVER] {
        assert_eq!(due_order(&empty, now), Err(NotDue::NoOrder));
    }
}

#[test]
fn an_order_that_waits_erases_no_account() {
    let order = order_of(1, at_day(0));
    let due = |now| due_in(account(1), None, [&order].into_iter(), now);
    let waits = Err(NotDue::Waits { until: at_day(14) });
    assert_eq!(due(at_day(0)), waits);
    assert_eq!(due(at_day(13)), waits);
    // The time alone is not enough: the team log has to count it.
    assert_eq!(due(at_day(14)), Err(NotDue::NotCountedYet));
    assert_eq!(due(NEVER), Err(NotDue::NotCountedYet));
}

/// The time of the entry decides, not the time with which somebody made the state.
#[test]
fn a_state_from_the_future_erases_no_account() {
    let counts = Some((place(7), at_day(14)));
    let due = due_in(account(1), counts, [].into_iter(), at_day(13));
    assert_eq!(due, Err(NotDue::Waits { until: at_day(14) }));
}

#[test]
fn other_orders_that_wait_erase_no_account() {
    let mut other = order_of(1, at_day(0));
    other.order = OTHER_ORDER;
    let due = due_in(account(1), None, [&other].into_iter(), at_day(100));
    assert_eq!(due, Err(NotDue::NoOrder));
}
