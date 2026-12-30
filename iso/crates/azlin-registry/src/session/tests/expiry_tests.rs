//! How long a credential lives. (The same through the refresh, with the kinds of accounts and a ban, is in
//! `refresh_tests`; the ten minutes of a way back are in `recovery_tests`.)

use azlin_keys::Span;
use azlin_regbase::{AccountId, AccountKind};

use crate::session::expiry::credential_ttl;
use crate::session::{BANNED_CREDENTIAL_TTL, MAX_CREDENTIAL_TTL, MIN_CREDENTIAL_TTL};
use crate::testkit::Fixture;

use super::support::TODAY;

#[test]
fn the_constants_are_the_ones_of_the_plan() {
    assert_eq!(MAX_CREDENTIAL_TTL, Span::hours(12));
    assert_eq!(MIN_CREDENTIAL_TTL, Span::minutes(1));
    assert_eq!(BANNED_CREDENTIAL_TTL, Span::hours(1));
    // and the fixtures' day is the one these tests count from
    assert_eq!(Fixture::new().today.start().as_secs(), TODAY);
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
