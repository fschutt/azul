//! A database behind the code (REVIEW28 X-AR3-N6, ARCH28 RF14 step 5): a guard that reads a
//! table or column the database lacks says so - 503, and a page from the tick - and never reads
//! it as "no rows". About thirty arms matched SQLite's "no such table" and went on with an empty
//! answer: the restore queue's limit read 0, the bans' sweep returned Ok, a kept answer was
//! found nowhere and the request granted again, a recovery key list was empty, a claim ticket
//! unknown. The documented rollout order (the database first) makes each unreachable; the day
//! one fires, an out-of-order deploy had silently turned a guard off.
//!
//! Each test drops what the guard reads on the SQLite stand-in and enters through the function
//! production calls. A child of `repeats_sqlite_tests`, whose worlds it uses.

use super::*;
use crate::sqlite_db::sqlite_service;

/// The restore queue: the limit read 0 and the request went on - announcing the restore,
/// creating the table it should have found and queueing it. Now the request stops at the read.
#[test]
fn x_ar3_n6_a_restore_on_a_database_without_its_queue_is_refused_not_queued() {
    let (svc, db) = paid_drive();
    db.exec("drop table restore_requests");
    let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
    let r = ask(&svc, call("POST", "/v1/drives/d_x/restore", &body), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(
        db.try_exec("select 1 from restore_requests").is_err(),
        "the request created no table"
    );
    assert_eq!(
        db.count("from restore_announcements"),
        0,
        "announced no restore"
    );
    assert_eq!(logged(&db, "restore_requested"), 0);
}

/// A kept answer looked for in a table that is not there was found nowhere, and the repeat of a
/// grant whose answer was lost was granted again. Now it is refused until the database is whole.
#[test]
fn x_ar3_n6_a_grant_on_a_database_without_kept_answers_is_refused_not_granted_again() {
    let (svc, db) = paid_drive();
    db.exec("drop table idempotent_answers");
    let body = json!({"member": "laptop"}).to_string();
    let r = ask(
        &svc,
        keyed(call("POST", "/v1/drives/d_x/members", &body), KEY),
        T,
    );
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(db.count("from drive_members where member = 'laptop'"), 0);
    assert_eq!(
        db.count("from drive_tokens where member = 'laptop'"),
        0,
        "no family granted"
    );
}

/// A drive's recovery keys read from a table that is not there were none: `no_recovery_key` for a
/// lockdown, an empty list for the owner. Now the read says it failed.
#[test]
fn x_ar3_n6_the_recovery_keys_of_a_database_without_their_table_are_unreadable_not_none() {
    let (svc, db) = paid_drive();
    db.exec("drop table recovery_keys");
    let r = ask(&svc, call("GET", "/v1/drives/d_x/recovery_keys", ""), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
}

/// A claim ticket looked for in a table that is not there was an unknown ticket (401): the owner
/// of a sealed sign-up was told the ticket was wrong. Now the database is what is wrong.
#[test]
fn x_ar3_n6_a_claim_on_a_database_without_tickets_is_unavailable_not_unknown() {
    let (svc, db) = paid_drive();
    db.exec("drop table drive_claims");
    let body = json!({"ticket": "a-ticket"}).to_string();
    let r = ask(&svc, call("POST", "/v1/drives/d_x/claim", &body), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
}

/// The bans' sweep on a database without the ban columns returned Ok: nothing banned, nothing
/// locked, no word of it. Now it fails, and the tick records the failure as a problem.
#[test]
fn x_ar3_n6_the_ban_sweep_of_a_database_without_the_ban_columns_fails_loudly() {
    let (svc, db) = paid_drive();
    // the column is in an index (drives_ban_due): renamed, it is as missing as dropped
    db.exec("alter table drives rename column ban_until to ban_until_old");
    let swept = ready(crate::ban::lock_bans(&svc, T));
    assert_eq!(swept.err().map(|e| e.status), Some(503), "the sweep fails");
}

/// Without `master_generations` the server took itself for a database from before generations:
/// every row counted, signed or not. The table missing is the database behind, not a database
/// from before; the signers and the master to mint with are unreadable.
#[test]
fn x_ar3_n6_a_database_without_generations_is_no_database_from_before_them() {
    let (svc, db) = paid_drive();
    db.exec("drop table master_generations");
    let signers = ready(svc.signers(T));
    assert_eq!(
        signers.err().map(|e| e.status),
        Some(503),
        "the signers whose signatures count are unreadable"
    );
    let master = ready(svc.current_master());
    assert_eq!(
        master.err().map(|e| e.status),
        Some(503),
        "the master to mint with is unreadable"
    );
}

/// The newest restore of a drive's bucket (azlin-proto `announce::answer_for`, the last raw arm of the
/// restore path): read from a table that was not there it was `null`, and every refresh and the
/// drive's info answered 200 "no restore was announced" - a drive the operator restored was then
/// refused by its devices as a rollback, with no word anywhere. Now the read fails: 503 on both
/// routes. The schema applied between two reads is no memory of "none": the same call answers.
#[test]
fn x_ar3_n6_a_drive_s_info_on_a_database_without_its_announcements_is_unavailable_not_no_restore() {
    let (svc, db) = paid_drive();
    let info = || ask(&svc, call("GET", "/v1/drives/d_x", ""), T);
    let whole = info();
    assert_eq!(whole.status, 200, "setup: {}", body_of(&whole));
    assert!(
        body_of(&whole)["restore"].is_null(),
        "setup: a whole database with no announcement says null"
    );
    db.exec("drop table restore_announcements");
    let r = info();
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(body_of(&r).get("restore").is_none(), "{}", body_of(&r));
    // the schema is applied between two reads: nothing kept the first answer as "none"
    db.exec(&crate::schema_table("restore_announcements"));
    let again = info();
    assert_eq!(again.status, 200, "{}", body_of(&again));
    assert!(body_of(&again)["restore"].is_null());
    // a column the table lacks is as missing as the table
    db.exec("alter table restore_announcements rename column sig to sig_old");
    assert_eq!(info().status, 503, "a column that is not there");
}

/// The same read on a refresh (`POST /v1/drives/d_x/credentials`), in a world of its own: the refresh
/// is the route a restored drive's devices ask first.
#[test]
fn x_ar3_n6_a_refresh_on_a_database_without_its_announcements_is_unavailable_not_no_restore() {
    let (svc, db) = paid_drive();
    db.exec("drop table restore_announcements");
    let r = ask(&svc, call("POST", "/v1/drives/d_x/credentials", "{}"), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(body_of(&r).get("credentials").is_none(), "{}", body_of(&r));
}

/// The tax queries (tax.rs, the last raw arm of this crate) made the tax tables when they found none
/// and went on: a checkout on a database that `schema apply` had not reached answered 201 and the
/// request had made tables in its way (DDL in a payment, a gap healed in silence). Now the read
/// fails - 503, no table made, no checkout stored - for each table the checkout reads (the settings:
/// the OSS date, the registrations, the country policies; the journal: the thresholds' totals), and
/// the control on a whole database stores it.
#[test]
fn x_ar3_n6_a_checkout_on_a_database_without_the_tax_tables_is_unavailable_and_makes_none() {
    use crate::price_tests::{decided, shown, T0};
    let order = || {
        let (_, public) = azlin_proto::claim::generate();
        json!({
            "tier": "1TB", "method": "sepa", "months": 12, "country": "DE",
            "shown": shown(1, 5999, "EUR"),
            "claim_key": azlin_proto::b64(&public),
        })
        .to_string()
    };
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(decided(1, 0), true)]);
    let r = ask(&svc, keyed(post("/v1/checkout", &order()), KEY), T0);
    assert_eq!(r.status, 201, "setup: a whole database: {}", body_of(&r));
    assert_eq!(db.count("from checkouts"), 1);
    for table in ["tax_settings", "tax_journal"] {
        let (svc, db) = crate::sqlite_db::priced_sqlite(&[(decided(1, 0), true)]);
        // a first checkout makes the price view, which reads tax_settings too and is kept for minutes: the
        // tables the checkout's own tax queries read are then the ones that fail (without it the view
        // fails first and answers 503 whatever tax.rs does)
        let warm = ask(&svc, keyed(post("/v1/checkout", &order()), OTHER), T0);
        assert_eq!(warm.status, 201, "{table}: setup: {}", body_of(&warm));
        db.exec(&format!("drop table {table}"));
        let body = order();
        let r = ask(&svc, keyed(post("/v1/checkout", &body), KEY), T0);
        assert_eq!(r.status, 503, "{table}: {}", body_of(&r));
        assert!(
            db.try_exec(&format!("select 1 from {table}")).is_err(),
            "{table}: the request made no table in its way"
        );
        assert_eq!(
            db.count("from checkouts"),
            1,
            "{table}: only the first checkout is stored"
        );
        // the schema is applied between two reads: the same order under the same key goes through, so
        // the failed attempt left no answer behind
        ready(crate::tax::ensure_tables(&svc.db)).expect("the tax tables are made");
        let again = ask(&svc, keyed(post("/v1/checkout", &body), KEY), T0);
        assert_eq!(again.status, 201, "{table}: {}", body_of(&again));
        assert_eq!(db.count("from checkouts"), 2, "{table}: stored once");
    }
}

/// The schema gap is a fact the tick states, not a guard turned off in silence: the database
/// behind this build's schema is a problem of the tick (it pages as `token-server:errors`), one
/// ahead of it is logged and not paged (the documented rollout migrates the database first,
/// X-DELTA-OPS-CMD-29), and the version is read once an hour.
#[test]
fn x_ar3_n6_the_tick_says_when_the_schema_is_behind_or_ahead() {
    let (svc, db) = sqlite_service();
    let said = |at: i64| -> Vec<String> {
        ready(svc.schema_problems(at))
            .into_iter()
            .map(|p| p.message)
            .collect()
    };
    assert!(said(T).is_empty(), "the stand-in is at this build's schema");
    // one version behind, asked within the hour: not asked again
    db.exec("update schema_meta set version = version - 1");
    assert!(said(T + 60).is_empty(), "read once an hour");
    let behind = said(T + 3600);
    assert_eq!(behind.len(), 1, "{behind:?}");
    assert!(behind[0].starts_with("schema behind"), "{behind:?}");
    assert!(behind[0].contains("azctl schema apply"), "{behind:?}");
    // ahead: the database was migrated first, as the rollout says: no page (it was one on every
    // rollout, until the new server came up)
    db.exec(&format!(
        "update schema_meta set version = {}",
        azlin_proto::hrana::SCHEMA_VERSION + 1
    ));
    let ahead = said(T + 7200);
    assert!(ahead.is_empty(), "{ahead:?}");
    // an earlier epoch is behind whatever its version says
    db.exec(&format!(
        "update schema_meta set epoch = 0, version = {}",
        azlin_proto::hrana::SCHEMA_VERSION
    ));
    let before_squash = said(T + 10_800);
    assert!(
        before_squash.len() == 1 && before_squash[0].contains("behind"),
        "{before_squash:?}"
    );
    // no version at all: the tables are of before versions
    db.exec("drop table schema_meta");
    let none = said(T + 14_400);
    assert!(none.len() == 1 && none[0].contains("behind"), "{none:?}");
    // and the tick carries it to the watcher as an error event of node 0
    let (svc, db) = sqlite_service();
    db.exec("update schema_meta set version = 0");
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        db.count("from node_events where node_id = 0 and level = 'error' and message like 'schema behind%'"),
        1
    );
}
