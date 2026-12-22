//! S9B-07 `the_idle_rule`, the pure parts: `family_expires_at` against a table computed by hand, the
//! lapse rule at its boundary days, and the credential's lifetime. (The same boundaries through the
//! refresh are in `refresh_tests`, the sweep's in `sweep_tests`.)

use azlin_keys::{Span, UnixTime};
use azlin_regbase::{AccountId, AccountKind, DayStart, DeviceId, FamilyId, Generation, MemberId};

use crate::family;
use crate::rows::{AccountRow, AccountState, FamilyRow};
use crate::session::expiry::{credential_ttl, lapse_of, Lapse};
use crate::session::{
    family_expires_at, BANNED_CREDENTIAL_TTL, FAMILY_IDLE, JOIN_DEADLINE, MAX_CREDENTIAL_TTL,
    MIN_CREDENTIAL_TTL, SWEEP_WINDOW, WRITABLE_GRACE,
};
use crate::store::PAGE_MAX;
use crate::testkit::{Fixture, TestToken};

use super::support::{day, TODAY};

#[test]
fn the_constants_are_the_ones_of_the_plan_and_the_contract() {
    assert_eq!(FAMILY_IDLE, Span::days(90));
    assert_eq!(JOIN_DEADLINE, Span::days(7));
    assert_eq!(MAX_CREDENTIAL_TTL, Span::hours(12));
    assert_eq!(MIN_CREDENTIAL_TTL, Span::minutes(1));
    assert_eq!(BANNED_CREDENTIAL_TTL, Span::hours(1));
    // the contract's grace is a raw number of seconds: the two must agree
    assert_eq!(
        WRITABLE_GRACE.as_secs(),
        u64::try_from(azlin_contract::WRITABLE_GRACE_SECS).unwrap()
    );
    assert_eq!(WRITABLE_GRACE, Span::days(14));
    assert_eq!(SWEEP_WINDOW.get(), PAGE_MAX);
    // and the fixtures' day is the one these tests count from
    assert_eq!(Fixture::new().today.start().as_secs(), TODAY);
}

/// S9B-07: `family_expires_at` equals `max(last_used + 90 d, period_until + 14 d)` for twelve cases
/// computed by hand (day numbers count from the fixture's day).
#[test]
fn s9b_07_family_expires_at_is_the_later_of_the_idle_limit_and_the_grace() {
    // (last used, period until, expires): every number is a day
    let cases: [(i64, Option<i64>, i64); 12] = [
        (0, None, 90),
        (10, None, 100),
        (-30, None, 60),
        (0, Some(0), 90),    // the grace (14) ends long before the idle limit (90)
        (0, Some(62), 90),   // 62 + 14 = 76 < 90
        (0, Some(76), 90),   // 76 + 14 = 90: equal
        (0, Some(77), 91),   // 77 + 14 = 91 > 90
        (0, Some(200), 214), // paid far ahead: the grace after the period
        (100, Some(0), 190), // the idle limit again
        (100, Some(300), 314),
        (5, Some(5), 95),
        (30, Some(110), 124), // 110 + 14 = 124 > 120
    ];
    for (last_used, period_until, expires) in cases {
        let got = family_expires_at(day(last_used), period_until.map(day));
        assert_eq!(
            got,
            Some(day(expires)),
            "last used day {last_used}, period until {period_until:?}"
        );
    }
}

/// A date that does not fit is `None`, never a wrapped day.
#[test]
fn s9b_07_a_date_that_does_not_fit_is_none() {
    let last = DayStart::of(UnixTime::from_secs(u64::MAX));
    assert_eq!(family_expires_at(last, None), None);
    assert_eq!(family_expires_at(day(0), Some(last)), None);
    assert_eq!(family_expires_at(last, Some(day(0))), None);
}

/// A family of a fixture account, last used `last_used` and made `created`, never rotated.
fn family_made(created: DayStart, last_used: DayStart) -> FamilyRow {
    let token = TestToken::from_bytes([5; 32]);
    FamilyRow {
        last_used,
        ..family::first(
            AccountId::from_bytes([1; 16]),
            MemberId::from_bytes([2; 16]),
            DeviceId::from_bytes([3; 16]),
            FamilyId::from_bytes([4; 16]),
            token.hash,
            created,
        )
    }
}

fn account_with(period_until: Option<DayStart>, state: AccountState) -> AccountRow {
    let mut row = Fixture::new().account_row(AccountId::from_bytes([1; 16]), AccountKind::Personal);
    row.period_until = period_until;
    row.state = state;
    row
}

/// A family that was held (rotated once): only the idle rule applies.
fn held(mut family: FamilyRow) -> FamilyRow {
    family.generation = Generation::new(1);
    family
}

/// S9B-07 the idle rule at its boundary days: unused for MORE than 90 days; a paid account keeps the
/// family, and so does the grace (day 14 of it; day 15 does not).
#[test]
fn s9b_07_the_idle_rule_at_its_boundary_days() {
    let unpaid = account_with(None, AccountState::Writable);
    let at = |last_used: i64, account: &AccountRow| {
        lapse_of(
            &held(family_made(day(last_used), day(last_used))),
            account,
            day(0),
        )
        .unwrap()
    };
    assert_eq!(at(-89, &unpaid), None, "89 days idle");
    assert_eq!(at(-90, &unpaid), None, "90 days idle: not more than 90");
    assert_eq!(at(-91, &unpaid), Some(Lapse::Idle), "91 days idle");
    assert_eq!(at(-400, &unpaid), Some(Lapse::Idle));

    let paid = account_with(Some(day(10)), AccountState::Writable);
    assert_eq!(at(-400, &paid), None, "paid: the idle limit does not run");
    let last_day = account_with(Some(day(0)), AccountState::Writable);
    assert_eq!(at(-400, &last_day), None, "the period's last day");
    let grace_14 = account_with(Some(day(-14)), AccountState::Writable);
    assert_eq!(at(-400, &grace_14), None, "day 14 of the grace");
    let grace_15 = account_with(Some(day(-15)), AccountState::Writable);
    assert_eq!(
        at(-400, &grace_15),
        Some(Lapse::Idle),
        "day 15 of the grace"
    );
    // a recent family is never idle, whatever the account
    assert_eq!(at(-5, &grace_15), None);
}

/// A locked or archived account's families do not run out idle (its owner who comes back can
/// still prove it); every other state is judged by its period.
#[test]
fn s9b_07_a_locked_account_keeps_its_families() {
    for state in [AccountState::Locked, AccountState::Archived] {
        let account = account_with(Some(day(-500)), state);
        let family = held(family_made(day(-600), day(-600)));
        assert_eq!(
            lapse_of(&family, &account, day(0)).unwrap(),
            None,
            "{state:?}"
        );
    }
    for state in [
        AccountState::Writable,
        AccountState::ReadOnly,
        AccountState::Deleting,
    ] {
        let account = account_with(Some(day(-500)), state);
        let family = held(family_made(day(-600), day(-600)));
        assert_eq!(
            lapse_of(&family, &account, day(0)).unwrap(),
            Some(Lapse::Idle),
            "{state:?}"
        );
    }
}

/// S9B-08 the join deadline, pure part: a family nobody ever held lapses once 7 days have passed
/// since it was made, paid or not, locked or not; a family held once, or whose first token was
/// presented, is not subject to it; it comes before the idle rule.
#[test]
fn s9b_08_the_join_deadline_lapses_a_family_nobody_held() {
    let unpaid = account_with(None, AccountState::Writable);
    let paid = account_with(Some(day(400)), AccountState::Writable);
    let locked = account_with(None, AccountState::Locked);
    for account in [&unpaid, &paid, &locked] {
        let at = |made: i64| lapse_of(&family_made(day(made), day(made)), account, day(0)).unwrap();
        assert_eq!(at(-6), None, "6 days");
        assert_eq!(at(-7), None, "day 7: not more than 7");
        assert_eq!(at(-8), Some(Lapse::NeverOpened), "day 8");
        assert_eq!(at(-60), Some(Lapse::NeverOpened));
    }
    // held: refreshed once, or the first token was presented
    let made = family_made(day(-8), day(-8));
    let once = held(made.clone());
    assert_eq!(lapse_of(&once, &paid, day(0)).unwrap(), None);
    let presented = FamilyRow {
        current_used: true,
        ..made.clone()
    };
    assert_eq!(lapse_of(&presented, &paid, day(0)).unwrap(), None);
    // an unpaid account still ends it by the idle rule once it is old enough
    let old = FamilyRow {
        current_used: true,
        ..family_made(day(-100), day(-100))
    };
    assert_eq!(lapse_of(&old, &unpaid, day(0)).unwrap(), Some(Lapse::Idle));
    // both at once: nobody held it and it is idle: the deadline comes first
    assert_eq!(
        lapse_of(&family_made(day(-200), day(-200)), &unpaid, day(0)).unwrap(),
        Some(Lapse::NeverOpened)
    );
}

/// The credential lives as long as the policy says, at least a minute and at most 12 hours.
#[test]
fn s9b_01_the_credential_lifetime_is_clamped() {
    let mut policy = Fixture::new()
        .account_row(AccountId::from_bytes([1; 16]), AccountKind::Personal)
        .policy
        .core;
    let cases = [
        (Span::ZERO, Span::secs(60)),
        (Span::secs(1), Span::secs(60)),
        (Span::secs(59), Span::secs(60)),
        (Span::secs(60), Span::secs(60)),
        (Span::secs(61), Span::secs(61)),
        (Span::hours(1), Span::hours(1)),
        (Span::hours(12), Span::hours(12)),
        (
            Span::hours(12).checked_add(Span::secs(1)).unwrap(),
            Span::hours(12),
        ),
        (Span::hours(30), Span::hours(12)),
        (Span::days(30), Span::hours(12)),
    ];
    for (asked, lives) in cases {
        policy.credential_ttl = asked;
        assert_eq!(credential_ttl(&policy), lives, "policy asks {asked:?}");
    }
}
