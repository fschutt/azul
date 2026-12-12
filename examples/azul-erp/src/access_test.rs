//! The gate, the session and the drafts. No window.

use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime};

use super::{wipe, Access, Gate, Problem};
use crate::auth::{millis, LoginInput, Opened};

fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 12).and_then(|d| d.and_hms_opt(9, 30, 0)).expect("a date")
}

fn keys() -> BTreeSet<String> {
    ["assets:asset:read", "sales:order:read"].iter().map(|k| (*k).to_string()).collect()
}

fn open(access: &mut Access) {
    access.signed_in(Opened {
        session: azul_erp_glue::ctx::Session::new("usr-1", "viewer", keys(), millis(now())),
        email: "erika@example.test".to_string(),
        name: "Erika".to_string(),
    });
}

#[test]
fn a_window_starts_in_front_of_the_database_and_holds_nothing() {
    let access = Access::new();
    assert_eq!(access.gate, Gate::Opening);
    assert!(access.session.is_none());
    assert!(access.permissions().is_empty());
    assert!(!access.holds("assets:asset:read"));
}

#[test]
fn signing_in_opens_the_erp_and_wipes_what_was_typed() {
    let mut access = Access::new();
    access.gate = Gate::Login;
    access.login = LoginInput { email: "erika@example.test".into(), password: "a long secret phrase".into() };
    access.setup.password = "another long secret".into();
    access.problem = Some(Problem::Idle(15));
    access.busy = true;
    open(&mut access);
    assert_eq!(access.gate, Gate::Open);
    assert!(access.holds("assets:asset:read"));
    assert!(!access.holds("hr:employee:read"));
    assert_eq!(access.login, LoginInput::default());
    assert!(access.setup.password.is_empty());
    assert_eq!(access.problem, None);
    assert!(!access.busy);
    assert_eq!(access.name, "Erika");
}

#[test]
fn signing_out_shows_an_empty_login() {
    let mut access = Access::new();
    open(&mut access);
    access.sign_out();
    assert_eq!(access.gate, Gate::Login);
    assert!(access.session.is_none());
    assert!(access.email.is_empty());
    assert!(access.login.email.is_empty());
    assert!(access.permissions().is_empty());
}

#[test]
fn an_idle_session_locks_with_the_email_kept_and_a_sentence() {
    let mut access = Access::new();
    open(&mut access);
    let started = access.session.as_ref().map(|s| s.last_activity).expect("a session");
    let limit = access.session.as_ref().map(|s| i64::from(s.idle_limit_s) * 1000).expect("a session");
    assert!(!access.check_idle(started + limit));
    assert_eq!(access.gate, Gate::Open);
    // a touch moves the end
    access.touch(started + limit);
    assert!(!access.check_idle(started + limit + limit));
    assert!(access.check_idle(started + limit + limit + 1));
    assert_eq!(access.gate, Gate::Login);
    assert_eq!(access.login.email, "erika@example.test");
    assert!(access.login.password.is_empty());
    assert_eq!(access.problem, Some(Problem::Idle(15)));
    assert!(access.session.is_none());
    // nobody to lock
    assert!(!access.check_idle(i64::MAX));
}

#[test]
fn the_fixture_administrator_holds_every_key_it_is_given() {
    let mut access = Access::new();
    access.fixture_admin(keys(), now());
    assert_eq!(access.gate, Gate::Open);
    assert_eq!(access.permissions(), &keys());
    assert_eq!(access.session.as_ref().map(|s| s.role_id.as_str()), Some("administrator"));
}

#[test]
fn a_password_is_overwritten_before_it_is_cleared() {
    let mut text = String::from("a long secret phrase");
    wipe(&mut text);
    assert!(text.is_empty());
    let mut empty = String::new();
    wipe(&mut empty);
    assert!(empty.is_empty());
}

#[test]
fn the_debug_of_the_access_hides_every_password() {
    let mut access = Access::new();
    access.setup.password = "a long secret phrase".into();
    access.setup.again = "a long secret phrase".into();
    access.login.password = "another long secret".into();
    let shown = format!("{access:?}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(shown.contains("<hidden>"));
}
