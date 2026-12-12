//! The set-up, the sign-in, the lock and the log: against an in-memory database (`fake_db_test`),
//! with the light password cost. No window.

use std::collections::BTreeSet;

use azul_crypto::{pwhash::PasswordRecord, rng::testing::SeqRng};
use azul_erp_core::{ErpDb, Val};
use chrono::{Duration, NaiveDate, NaiveDateTime};

use super::{
    idle_expired, lock_seconds, login, needs_setup, seed_permissions, set_up, LoginInput, LoginProblem, Passwords,
    SetUpInput, SetUpProblem, SEED_ROLES,
};
use crate::{catalog::Catalog, fake_db_test::FakeDb};

const PASSWORD: &str = "correct horse battery staple";

fn now() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 12).and_then(|d| d.and_hms_opt(9, 30, 0)).expect("a date")
}

fn keys() -> BTreeSet<String> {
    Catalog::embedded().0.all_permissions()
}

/// The random source of the set-up of a test.
fn rng() -> SeqRng {
    SeqRng::counting(7, 4096)
}

/// The random source of what a test does after the set-up: another seed, so that no id repeats one
/// of the set-up's, and one stream for the whole test, so that no id repeats itself.
fn stream() -> SeqRng {
    SeqRng::counting(100, 1 << 16)
}

fn input() -> SetUpInput {
    SetUpInput {
        company: "Mustermann GmbH".into(),
        language: "en".into(),
        name: "Erika Musterfrau".into(),
        email: "Erika.Musterfrau@example.test".into(),
        password: PASSWORD.into(),
        again: PASSWORD.into(),
    }
}

fn login_as(password: &str) -> LoginInput {
    LoginInput { email: "erika.musterfrau@example.test".into(), password: password.into() }
}

/// A database with the first administrator.
fn set_up_db() -> (FakeDb, Passwords) {
    let db = FakeDb::new();
    let pw = Passwords::light();
    let mut log = Vec::new();
    set_up(&db, &input(), &pw, &keys(), &mut rng(), now(), &mut log).expect("the set-up");
    (db, pw)
}

fn try_login(
    db: &FakeDb,
    pw: &Passwords,
    random: &mut SeqRng,
    password: &str,
    at: NaiveDateTime,
) -> Result<super::Opened, LoginProblem> {
    login(db, &login_as(password), pw, &keys(), random, at, &mut Vec::new())
}

#[test]
fn the_lock_follows_the_schedule_of_the_design() {
    let seconds: Vec<i64> = (0..=10).map(lock_seconds).collect();
    assert_eq!(seconds, vec![0, 0, 0, 0, 30, 60, 120, 240, 300, 300, 300]);
    assert_eq!(lock_seconds(i64::MAX), 300);
    assert_eq!(lock_seconds(-5), 0);
}

#[test]
fn a_role_holds_what_its_prefixes_say() {
    let all = keys();
    assert_eq!(seed_permissions("administrator", &all), all);
    let viewer = seed_permissions("viewer", &all);
    assert!(viewer.contains("assets:asset:read"));
    assert!(viewer.iter().all(|k| k.ends_with(":read") || k.ends_with(":read_own") || k.starts_with("self:")), "{viewer:?}");
    assert!(!viewer.contains("assets:asset:create"));
    let accountant = seed_permissions("accountant", &all);
    assert!(accountant.contains("accounting:journal:post"));
    assert!(accountant.contains("assets:asset:update"));
    assert!(!accountant.iter().any(|k| k.starts_with("hr:")));
    let sales = seed_permissions("sales", &all);
    assert!(sales.iter().any(|k| k.starts_with("sales:")));
    assert!(sales.iter().filter(|k| k.starts_with("ar:")).all(|k| k.ends_with(":read")));
    let purchasing = seed_permissions("purchasing", &all);
    assert!(purchasing.iter().any(|k| k.starts_with("procurement:")));
    assert!(!purchasing.iter().any(|k| k.starts_with("sales:")));
    let warehouse = seed_permissions("warehouse", &all);
    assert!(warehouse.iter().any(|k| k.starts_with("logistics:")));
    assert!(!warehouse.iter().any(|k| k.starts_with("accounting:")));
    for (role, _) in SEED_ROLES {
        let held = seed_permissions(role, &all);
        assert!(held.is_subset(&all));
        assert!(held.iter().filter(|k| k.starts_with("self:")).count() == all.iter().filter(|k| k.starts_with("self:")).count(), "{role} lacks a self: key");
    }
    assert!(seed_permissions("nobody", &all).iter().all(|k| k.starts_with("self:")));
}

#[test]
fn the_texts_of_the_set_up_are_checked_in_the_order_of_the_screen() {
    let check = |change: &dyn Fn(&mut SetUpInput)| {
        let mut i = input();
        change(&mut i);
        super::check_setup(&i, &mut Vec::new())
    };
    assert_eq!(check(&|_| {}), Ok(()));
    assert_eq!(check(&|i| i.company = "  ".into()), Err(SetUpProblem::Empty));
    assert_eq!(check(&|i| i.name.clear()), Err(SetUpProblem::Empty));
    assert_eq!(check(&|i| i.email = "erika".into()), Err(SetUpProblem::Email));
    assert_eq!(check(&|i| i.email = "a@b@c.de".into()), Err(SetUpProblem::Email));
    assert_eq!(check(&|i| i.email = "erika@example".into()), Err(SetUpProblem::Email));
    assert_eq!(check(&|i| i.email = "er ika@example.test".into()), Err(SetUpProblem::Email));
    assert_eq!(check(&|i| { i.password = "short".into(); i.again = "short".into(); }), Err(SetUpProblem::Short(12)));
    assert_eq!(check(&|i| { i.password = "x".repeat(1025); i.again = "x".repeat(1025); }), Err(SetUpProblem::Long(1024)));
    assert_eq!(check(&|i| i.again = "another password".into()), Err(SetUpProblem::Same));
}

#[test]
fn a_text_over_its_cap_is_cut_with_a_line_in_the_log() {
    let db = FakeDb::new();
    let mut i = input();
    i.company = "C".repeat(250);
    let mut log = Vec::new();
    set_up(&db, &i, &Passwords::light(), &keys(), &mut rng(), now(), &mut log).expect("the set-up");
    assert!(log.iter().any(|l| l == "AZERP_CAPPED company 250 200"), "{log:?}");
    let stored = db.cell("tenant_settings", "key", "company_name", "value");
    assert_eq!(stored, Some(Val::Text("C".repeat(200))));
}

#[test]
fn the_first_run_makes_exactly_one_administrator_with_six_roles() {
    let db = FakeDb::new();
    assert_eq!(needs_setup(&db), Ok(true));
    let pw = Passwords::light();
    let all = keys();
    let mut log = Vec::new();
    let opened = set_up(&db, &input(), &pw, &all, &mut rng(), now(), &mut log).expect("the set-up");
    assert_eq!(needs_setup(&db), Ok(false));
    assert_eq!(opened.session.role_id, "administrator");
    assert_eq!(opened.session.permissions, all);
    assert_eq!(opened.email, "erika.musterfrau@example.test");
    let users = db.rows("users");
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].get("role_id"), Some(&Val::from("administrator")));
    assert_eq!(db.rows("roles").len(), 6);
    let admin_rows = db.rows("role_permissions").iter().filter(|r| r.get("role_id") == Some(&Val::from("administrator"))).count();
    assert_eq!(admin_rows, all.len());
    assert_eq!(db.cell("tenant_settings", "key", "company_name", "value"), Some(Val::from("Mustermann GmbH")));
    assert_eq!(db.cell("tenant_settings", "key", "language", "value"), Some(Val::from("en")));
    assert_eq!(db.rows("audit_logs").len(), 1);
    // the stored hash is a record of suite 3 that reads
    let Some(Val::Text(hash)) = db.cell("users", "id", &opened.session.user_id, "password_hash") else {
        panic!("no hash");
    };
    assert!(hash.starts_with("azp1.3."), "{hash}");
    PasswordRecord::parse(&hash).expect("a record");
    // a second set-up does nothing
    let again = set_up(&db, &input(), &pw, &all, &mut rng(), now(), &mut Vec::new());
    assert_eq!(again, Err(SetUpProblem::Done));
    assert_eq!(db.rows("users").len(), 1);
    assert_eq!(db.rows("roles").len(), 6);
}

#[test]
fn a_set_up_that_fails_leaves_nothing_behind() {
    let db = FakeDb::new();
    // a random source that runs dry after the record's salt and the two ids: the user's id is the
    // second draw, so the set-up fails before the transaction
    let mut dry = SeqRng::counting(1, 16 + 8);
    let result = set_up(&db, &input(), &Passwords::light(), &keys(), &mut dry, now(), &mut Vec::new());
    assert_eq!(result, Err(SetUpProblem::Failed));
    assert_eq!(needs_setup(&db), Ok(true));
    assert!(db.rows("roles").is_empty());
    assert!(db.rows("tenant_settings").is_empty());
}

#[test]
fn the_right_password_signs_in_and_the_session_holds_the_roles_permissions() {
    let (db, pw) = set_up_db();
    let at = now() + Duration::minutes(5);
    let mut log = Vec::new();
    let opened = login(&db, &login_as(PASSWORD), &pw, &keys(), &mut stream(), at, &mut log).expect("signed in");
    assert_eq!(opened.name, "Erika Musterfrau");
    assert_eq!(opened.session.permissions, keys());
    assert_eq!(opened.session.started, super::millis(at));
    assert!(log.iter().any(|l| l == "AZERP_LOGIN ok"), "{log:?}");
    let id = opened.session.user_id;
    assert_eq!(db.cell("users", "id", &id, "last_login_at"), Some(Val::Text(super::stamp(at))));
    assert_eq!(db.cell("users", "id", &id, "failed_login_attempts"), Some(Val::Int(0)));
    assert_eq!(db.rows("audit_logs").len(), 2);
}

#[test]
fn a_role_with_fewer_keys_signs_in_with_fewer_keys() {
    let (db, pw) = set_up_db();
    // an accountant: the role's rows are what the session holds
    let all = keys();
    let mut tx_log = Vec::new();
    db.run(
        "users__insert",
        &[
            ("id", Val::from("usr-anna")),
            ("email", Val::from("anna@example.test")),
            ("full_name", Val::from("Anna")),
            ("password_hash", Val::Text(record_of(&pw, "an accountant's password"))),
            ("role_id", Val::from("accountant")),
        ],
    )
    .expect("the user");
    let opened = login(
        &db,
        &LoginInput { email: "anna@example.test".into(), password: "an accountant's password".into() },
        &pw,
        &all,
        &mut stream(),
        now(),
        &mut tx_log,
    )
    .expect("signed in");
    assert_eq!(opened.session.permissions, seed_permissions("accountant", &all));
    assert!(opened.session.permissions.len() < all.len());
}

/// The text of the record of `password` under the light cost.
fn record_of(pw: &Passwords, password: &str) -> String {
    azul_crypto::pwhash::password_record_new(&pw.policy, password.as_bytes(), &pw.cost, &mut rng())
        .expect("a record")
        .to_text()
}

#[test]
fn every_wrong_signin_is_the_same_answer() {
    let (db, pw) = set_up_db();
    let mut random = stream();
    let wrong_password = try_login(&db, &pw, &mut random, "not the password at all", now());
    let unknown = login(
        &db,
        &LoginInput { email: "nobody@example.test".into(), password: PASSWORD.into() },
        &pw,
        &keys(),
        &mut random,
        now(),
        &mut Vec::new(),
    );
    assert_eq!(wrong_password, Err(LoginProblem::Wrong));
    assert_eq!(unknown, Err(LoginProblem::Wrong));
    // a switched-off user with the right password
    let Some(Val::Text(id)) = db.rows("users")[0].get("id").cloned() else {
        panic!("no user");
    };
    db.run("users__update", &[("id", Val::Text(id)), ("is_active", Val::Int(0))]).expect("switched off");
    assert_eq!(try_login(&db, &pw, &mut random, PASSWORD, now()), Err(LoginProblem::Wrong));
}

#[test]
fn three_wrong_passwords_are_free_the_fourth_locks_and_the_lock_grows() {
    let (db, pw) = set_up_db();
    let mut random = stream();
    let mut at = now();
    for _ in 0..3 {
        assert_eq!(try_login(&db, &pw, &mut random, "wrong wrong wrong", at), Err(LoginProblem::Wrong));
    }
    assert_eq!(try_login(&db, &pw, &mut random, "wrong wrong wrong", at), Err(LoginProblem::Locked(30)));
    // while locked even the right password is refused, with the time left
    at += Duration::seconds(10);
    assert_eq!(try_login(&db, &pw, &mut random, PASSWORD, at), Err(LoginProblem::Locked(20)));
    // the lock ends; a wrong password then locks for 60
    at += Duration::seconds(25);
    assert_eq!(try_login(&db, &pw, &mut random, "wrong wrong wrong", at), Err(LoginProblem::Locked(60)));
    at += Duration::seconds(61);
    assert_eq!(try_login(&db, &pw, &mut random, "wrong wrong wrong", at), Err(LoginProblem::Locked(120)));
    // the right password after the lock signs in and the count starts again
    at += Duration::seconds(121);
    let opened = try_login(&db, &pw, &mut random, PASSWORD, at).expect("signed in");
    assert_eq!(db.cell("users", "id", &opened.session.user_id, "failed_login_attempts"), Some(Val::Int(0)));
    assert_eq!(try_login(&db, &pw, &mut random, "wrong wrong wrong", at), Err(LoginProblem::Wrong));
}

#[test]
fn a_record_under_the_floor_opens_and_is_made_new() {
    let (db, light) = set_up_db();
    // this device's floor is 128 KiB now and its cost 128 KiB; the record has 64 KiB
    let better = Passwords::with_cost(128, 128);
    let mut log = Vec::new();
    let mut random = stream();
    let opened = login(&db, &login_as(PASSWORD), &better, &keys(), &mut random, now(), &mut log).expect("signed in");
    assert!(log.iter().any(|l| l == "AZERP_REHASHED"), "{log:?}");
    let Some(Val::Text(hash)) = db.cell("users", "id", &opened.session.user_id, "password_hash") else {
        panic!("no hash");
    };
    assert_eq!(PasswordRecord::parse(&hash).expect("a record").cost().memory_kib, 128);
    // the new record opens, and no second rehash happens
    let mut again = Vec::new();
    login(&db, &login_as(PASSWORD), &better, &keys(), &mut random, now(), &mut again).expect("signed in again");
    assert!(!again.iter().any(|l| l == "AZERP_REHASHED"));
    // the light device reads the new record too (the caps apply, not the floor)
    assert!(try_login(&db, &light, &mut random, PASSWORD, now()).is_ok());
}

#[test]
fn a_password_over_the_cap_is_a_wrong_password_with_a_line_in_the_log() {
    let (db, pw) = set_up_db();
    let mut log = Vec::new();
    let long = "x".repeat(1025);
    let result = login(&db, &login_as(&long), &pw, &keys(), &mut stream(), now(), &mut log);
    assert_eq!(result, Err(LoginProblem::Wrong));
    assert!(log.iter().any(|l| l == "AZERP_CAPPED password 1025 1024"), "{log:?}");
}

#[test]
fn neither_the_password_nor_the_hash_is_in_any_log_line_error_or_row_but_the_users_column() {
    let db = FakeDb::new();
    let pw = Passwords::light();
    let mut log = Vec::new();
    let i = input();
    let set = set_up(&db, &i, &pw, &keys(), &mut rng(), now(), &mut log);
    let mut seen = format!("{i:?} {set:?}");
    let mut random = stream();
    for password in ["not the password at all", PASSWORD, "not the password at all", "not the password at all", "not the password at all"] {
        let l = login_as(password);
        let result = login(&db, &l, &pw, &keys(), &mut random, now(), &mut log);
        seen.push_str(&format!(" {l:?} {result:?}"));
    }
    let Some(Val::Text(hash)) = db.rows("users")[0].get("password_hash").cloned() else {
        panic!("no hash");
    };
    let salt = hash.split('.').nth(5).unwrap_or_default().to_string();
    let tag = hash.rsplit('.').next().unwrap_or_default().to_string();
    assert!(!salt.is_empty() && !tag.is_empty());
    let output = format!("{}\n{seen}", log.join("\n"));
    assert!(log.len() > 5, "{log:?}");
    for secret in [PASSWORD, "not the password at all", hash.as_str(), tag.as_str(), salt.as_str()] {
        assert!(!output.contains(secret), "a secret is in the log or in a result: {secret}");
    }
    // the database: the password is nowhere; the hash is in the users column and nowhere else
    let dump = db.dump();
    assert!(!dump.contains(PASSWORD));
    assert!(!dump.contains("not the password at all"));
    assert_eq!(dump.matches(tag.as_str()).count(), 1, "the tag is stored once");
    for table in ["roles", "role_permissions", "audit_logs", "tenant_settings"] {
        assert!(!format!("{:?}", db.rows(table)).contains(tag.as_str()), "{table} holds the hash");
    }
}

#[test]
fn a_session_is_idle_after_its_limit_and_not_before() {
    let (db, pw) = set_up_db();
    let opened = try_login(&db, &pw, &mut stream(), PASSWORD, now()).expect("signed in");
    let session = opened.session;
    let start = session.last_activity;
    let limit = i64::from(session.idle_limit_s) * 1000;
    assert!(!idle_expired(&session, start));
    assert!(!idle_expired(&session, start + limit));
    assert!(idle_expired(&session, start + limit + 1));
}
