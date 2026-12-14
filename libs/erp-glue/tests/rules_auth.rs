//! Auth and permissions: the first administrator, the lock after wrong passwords, no password in any
//! dump, the seeded roles.
//!
//! The auth rules are lane L2's (`azul-erp/src/auth.rs`, with `azlin-crypto`) and, for the tool layer,
//! lane L3c's. They are listed here with the others so that no named test of the design is missing; the
//! lane that fills one in may move it next to its code.
//!
//! Each test is a stub: ignored, with the exact assertion of design section 10.1 above it. The body is
//! `todo!()`, so a test whose lane feature is switched on before it is filled in fails. Every test that
//! changes the books ends with the three global invariants (G1 every posted entry balances, G2 the
//! trial balance is zero, G3 the stock levels equal the movements) on the dump of the database;
//! `azul-erp-core/tests/common/mod.rs` has them over a `TableMap`. The fixture is
//! `fixtures/mustermann.json`, today is 2026-10-03, the ids come from a counter.
//!
//! lane L5: owns this file until a lane fills a test in.

/// Design 10.1: on an empty database, set-up creates one active admin with the Administrator role and
/// the seeded roles
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn auth_first_admin() {
    todo!("lane L2");
}

/// Design 10.1: three wrong passwords keep the account open; the fourth is refused with a wait time;
/// `failed_login_attempts` is stored
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn auth_wrong_password_counts() {
    todo!("lane L2");
}

/// Design 10.1: reopening the database keeps the lock
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn auth_lock_survives_restart() {
    todo!("lane L2");
}

/// Design 10.1: the database dump, the scene JSON and the captured log contain no password text
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn auth_password_never_stored_or_logged() {
    todo!("lane L2");
}

/// Design 10.1: the stored record names suite 3 and the cost for the device
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn auth_hash_is_suite_3() {
    todo!("lane L2");
}

/// Design 10.1: every view's permission key is held by a seeded role
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn perm_every_view_has_a_role() {
    todo!("lane L2");
}

/// Design 10.1: the Viewer sees no write button and a write statement through the tool layer returns
/// `Denied`
#[test]
#[cfg_attr(not(all(feature = "lane-l2", feature = "lane-l3c")), ignore = "lanes L2 and L3c are not built yet; both features switch the test on")]
fn perm_viewer_cannot_write() {
    todo!("lane L2 and L3c");
}

/// Design 10.1: an Accountant's sidebar has Accounting and no Administration
#[test]
#[cfg_attr(not(feature = "lane-l2"), ignore = "lane L2 is not built yet; the feature switches the test on")]
fn perm_sidebar_follows_role() {
    todo!("lane L2");
}
