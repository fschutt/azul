//! The tick's retention, run over rows (REVIEW28 T1-TS3): `retention(now)` is the statements
//! that delete what only grows - the books' 10 years among them. The tests that read its SQL for
//! words (`period_until`, `payment_events`) pass for an inverted comparison or a wrong join; this
//! runs every statement on the SQLite stand-in over a row that must go and a row that must stay
//! of each rule, and over the tables retention must never touch.
//!
//! A child of `repeats_sqlite_tests`, whose worlds it uses.

use super::*;
use crate::kept;

const DAY: i64 = 86_400;

/// A checkout `id` in `status`, created `created` seconds before now; `plan`: a monthly plan that
/// runs.
fn checkout(db: &Sqlite, id: &str, status: &str, created: i64, plan: bool) {
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, recurring, currency) values('{id}', '100GB', 'card', 12, 599, 'DE', 190, '{status}', {c}, {a}, {p}, 'EUR')",
        c = T - created,
        a = if status == "approved" { (T - created).to_string() } else { "null".into() },
        p = i64::from(plan),
    ));
}

/// A payment event of `kind` for `checkout`, `ago` seconds before now.
fn event(db: &Sqlite, checkout: &str, kind: &str, ago: i64) {
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents) values({}, '{checkout}', '{kind}', 599)",
        T - ago
    ));
}

/// The evidence and a provider object of `checkout`, linked `ago` seconds ago.
fn evidence(db: &Sqlite, checkout: &str, ago: i64) {
    db.exec(&format!(
        "insert into tax_evidence(checkout_id, item, country, day) values('{checkout}', 'declared', 'DE', {})",
        (T - ago).div_euclid(DAY)
    ));
    db.exec(&format!(
        "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'cs_{checkout}', '{checkout}', {})",
        (T - ago).div_euclid(DAY)
    ));
}

/// A refund the operator asked for, `ago` seconds ago: only a sale has one.
fn refund(db: &Sqlite, checkout: &str, ago: i64) {
    db.exec(&format!(
        "insert into refund_requests(checkout_id, payment, cents, day) values('{checkout}', 'pi_{checkout}', 100, {})",
        (T - ago).div_euclid(DAY)
    ));
}

/// What is left of `table`'s rows that `which` selects, as their `key` column, sorted.
fn left(db: &Sqlite, table: &str, key: &str) -> Vec<String> {
    let mut rows: Vec<String> = db
        .column(&format!("select {key} from {table}"))
        .into_iter()
        .flatten()
        .collect();
    rows.sort();
    rows
}

/// REVIEW28 T1-TS3: every rule of the tick's retention over a row it deletes and a row it keeps.
#[test]
fn t1_ts3_retention_run_over_rows_deletes_what_it_says_and_nothing_else() {
    let (svc, db) = paid_drive();
    let kept_for = |s: azlin_proto::units::Secs| s.to_i64();

    // revocations: the nodes read three days of them, the row goes after 7
    for (drive, ago) in [
        ("d_old", kept_for(kept::REVOCATIONS_SECS) + DAY),
        ("d_new", DAY),
    ] {
        db.exec(&format!(
            "insert into revocations(drive, not_before, created_at) values('{drive}', 1, {})",
            T - ago
        ));
    }
    // diagnostics rollups: 90 days
    let day_of = |ago: i64| azlin_proto::time::ymd(T - ago);
    for ago in [100 * DAY, 30 * DAY] {
        db.exec(&format!(
            "insert into client_error_rollups(day, code, app_version, os, block, count) values('{}', 'c', 'v', 'os', 'b', 1)",
            day_of(ago)
        ));
    }
    // pages: resolved ones after 90 days, open ones never
    for (id, resolved) in [(1, Some(100 * DAY)), (2, Some(10 * DAY)), (3, None)] {
        db.exec(&format!(
            "insert into pages(id, block_id, kind, message, sent_at, resolved_at) values({id}, 1, 'k', 'm', 1, {})",
            resolved.map_or("null".into(), |ago| (T - ago).to_string())
        ));
    }
    // token families: revoked ones after 90 days; idle ones after the idle limit and a month, unless their drive is paid
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_u', 'd-u', 1, '100GB', 1, 'read_only', {}, 1)",
        T - 200 * DAY
    ));
    let family = |id: &str, drive: &str, last_used: i64, revoked: Option<i64>| {
        db.exec(&format!(
            "insert into drive_tokens(family, drive, member, current_hash, last_used_at, revoked_at, created_at) values('{id}', '{drive}', 'owner', 'h{id}', {}, {}, 1)",
            T - last_used,
            revoked.map_or("null".into(), |ago| (T - ago).to_string())
        ));
    };
    family("f_rev_old", "d_u", 10 * DAY, Some(100 * DAY));
    family("f_rev_new", "d_u", 10 * DAY, Some(10 * DAY));
    family("f_idle_unpaid", "d_u", 130 * DAY, None);
    family("f_idle_paid", "d_x", 400 * DAY, None);
    family("f_recent", "d_u", 10 * DAY, None);
    // long-lived keys: forgotten a month after they ended
    for (id, ended) in [("AK_OLD", 40 * DAY), ("AK_NEW", 10 * DAY)] {
        db.exec(&format!(
            "insert into access_keys(id, bucket, secret_sealed, created_at, expires_at) values('{id}', 'd-x', 's', 1, {})",
            T - ended
        ));
    }
    // restores: finished ones after a month; a waiting one once the leader would refuse it anyway (a
    // week: the max age and a day), a young one never; one that carries no signature goes an hour after
    // it was written (X-DELTA-OFFSITE4-5). The rows the token server wrote carry a signature's length of
    // text here: retention cannot verify it, it holds the shape
    let sig = "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN);
    for (id, status, ago, signed) in [
        ("r_done_old", "done", 40 * DAY, true),
        ("r_queued_old", "queued", 40 * DAY, true),
        ("r_running_old", "running", 8 * DAY, true),
        ("r_done_new", "done", 5 * DAY, true),
        ("r_queued_new", "queued", 5 * DAY, true),
        ("r_running_new", "running", 60, true),
        ("r_forged_hours", "running", 2 * 3_600, false),
        ("r_forged_young", "running", 60, false),
    ] {
        db.exec(&format!(
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('{id}', 'd-x', '', 1, {}, '{status}', {})",
            T - ago,
            if signed { format!("'{sig}'") } else { "null".to_string() }
        ));
    }
    // checkouts that moved no money go after 90 days with their evidence; a sale stays 10 years
    checkout(&db, "ck_unpaid", "pending", 100 * DAY, false);
    evidence(&db, "ck_unpaid", 100 * DAY);
    event(&db, "ck_unpaid", "declined", 100 * DAY);
    checkout(&db, "ck_fresh", "pending", 10 * DAY, false);
    evidence(&db, "ck_fresh", 10 * DAY);
    event(&db, "ck_fresh", "declined", 10 * DAY);
    checkout(&db, "ck_paid", "approved", 100 * DAY, false);
    evidence(&db, "ck_paid", 100 * DAY);
    event(&db, "ck_paid", "paid", 100 * DAY);
    refund(&db, "ck_paid", 100 * DAY);
    // a sale whose last money is older than the links' 548 days: its provider objects and refund requests go, the books stay
    checkout(&db, "ck_quiet", "approved", 600 * DAY, false);
    evidence(&db, "ck_quiet", 600 * DAY);
    event(&db, "ck_quiet", "paid", 600 * DAY);
    refund(&db, "ck_quiet", 600 * DAY);
    // a monthly plan that still runs keeps its links however old its first payment
    checkout(&db, "ck_plan", "approved", 600 * DAY, true);
    evidence(&db, "ck_plan", 600 * DAY);
    event(&db, "ck_plan", "paid", 600 * DAY);
    refund(&db, "ck_plan", 600 * DAY);
    // kept answers: 30 days
    for (i, ago) in [40 * DAY, 5 * DAY].into_iter().enumerate() {
        db.exec(&format!(
            "insert into idempotent_answers(scope, key_hash, caller_hash, answer, mac, day) values('s', 'k{i}', 'c', '{{}}', 'm', {})",
            (T - ago).div_euclid(DAY)
        ));
    }
    // capacity history: 400 days
    for (i, ago) in [450 * DAY, 100 * DAY].into_iter().enumerate() {
        db.exec(&format!(
            "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes) values(1, {}, {}, 1, 1)",
            T - ago,
            i + 1
        ));
        db.exec(&format!(
            "insert into capacity_refusals(day, tier, n) values({}, 't{i}', 1)",
            (T - ago).div_euclid(DAY)
        ));
    }
    // what retention must never touch: the drive and its bucket, its members, its keys, its archive
    db.exec(&recovery_key("rk_kit", &key(3), "kit"));
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, period_until, state) values('d_x', 'd-x', {}, 1, 'locked')",
        T - 500 * DAY
    ));
    db.exec("insert into device_keys(id, drive, family, pubkey, created_at, mac) values('dk_1', 'd_x', 'f_p', 'pk', 1, 'x')");
    let never = |db: &Sqlite| {
        [
            "drives",
            "buckets",
            "drive_members",
            "recovery_keys",
            "drive_archives",
            "device_keys",
        ]
        .map(|t| db.count(&format!("from {t}")))
    };
    let before = never(&db);
    assert!(
        before.iter().all(|n| *n > 0),
        "{before:?}: every table is seeded"
    );

    let sweep = ready(svc.db.execute_many(&crate::retention(T)));
    assert!(sweep.is_ok(), "{:?}", sweep.err());

    assert_eq!(left(&db, "revocations", "drive"), ["d_new"]);
    assert_eq!(left(&db, "client_error_rollups", "day"), [day_of(30 * DAY)]);
    assert_eq!(
        left(&db, "pages", "id"),
        ["2", "3"],
        "resolved long ago goes, open and recent stay"
    );
    assert_eq!(
        left(&db, "drive_tokens", "family"),
        ["f_idle_paid", "f_p", "f_recent", "f_rev_new"],
        "revoked long ago and idle on an unpaid drive go; idle on a paid drive stays"
    );
    assert_eq!(left(&db, "access_keys", "id"), ["AK_NEW"]);
    assert_eq!(
        left(&db, "restore_requests", "id"),
        ["r_done_new", "r_forged_young", "r_queued_new", "r_running_new"],
        "a finished restore goes after a month, a waiting one once the leader would refuse it anyway, an unsigned one an hour on"
    );
    assert_eq!(
        left(&db, "checkouts", "id"),
        ["ck_fresh", "ck_paid", "ck_plan", "ck_quiet"],
        "an unpaid checkout goes after 90 days; every sale stays"
    );
    assert_eq!(
        left(&db, "tax_evidence", "checkout_id"),
        ["ck_fresh", "ck_paid", "ck_plan", "ck_quiet"],
        "the evidence goes with its unpaid checkout and stays with a sale"
    );
    assert_eq!(
        left(&db, "payment_events", "checkout_id"),
        ["ck_fresh", "ck_paid", "ck_plan", "ck_quiet"],
        "a declined attempt goes with its unpaid checkout, the sales' events stay"
    );
    assert_eq!(
        left(&db, "provider_objects", "checkout_id"),
        ["ck_fresh", "ck_paid", "ck_plan"],
        "a sale's links go once nothing can reverse it - not a plan that still runs"
    );
    assert_eq!(
        left(&db, "refund_requests", "checkout_id"),
        ["ck_paid", "ck_plan"]
    );
    assert_eq!(left(&db, "idempotent_answers", "key_hash"), ["k1"]);
    assert_eq!(left(&db, "quota_usage", "quota_bytes"), ["2"]);
    assert_eq!(left(&db, "capacity_refusals", "tier"), ["t1"]);
    assert_eq!(
        never(&db),
        before,
        "the drive, its bucket, members, keys and archive are never forgotten"
    );
}

/// X-DELTA-SCHEMA-MONEY2-22: the capacity history is kept by the control database's receipt of a
/// row, not by the node's own stamp. A node whose clock is far ahead stamped rows that were never
/// old enough to go, one far behind had its rows deleted the hour they came. Over rows: the row a
/// node stamped a year and a half ago that the database received yesterday stays, the row stamped
/// now that the database received 450 days ago goes, and a row from before the receipts (no
/// `received_at`) is judged by its own stamp as before.
#[test]
fn x_delta_schema_money2_22_the_capacity_history_is_kept_by_the_receipt() {
    let (svc, db) = paid_drive();
    // (quota_bytes names the row) stamped T and received 450 days ago: a clock far ahead
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {}, 1, 1, 1, {})",
        T,
        T - 450 * DAY
    ));
    // stamped 450 days ago and received yesterday: a clock far behind
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {}, 2, 1, 1, {})",
        T - 450 * DAY,
        T - DAY
    ));
    // from before the receipts: its own stamp decides, old, and recent
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes) values(1, {}, 3, 1, 1)",
        T - 450 * DAY
    ));
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes) values(1, {}, 4, 1, 1)",
        T - 100 * DAY
    ));
    let sweep = ready(svc.db.execute_many(&crate::retention(T)));
    assert!(sweep.is_ok(), "{:?}", sweep.err());
    assert_eq!(
        left(&db, "quota_usage", "quota_bytes"),
        ["2", "4"],
        "by the receipt where there is one, by the stamp where there is none"
    );
}

/// The fill trend's window is the control database's receipt of the daily sample, not the node's
/// stamp (the same X-DELTA-SCHEMA-MONEY2-22): two samples a node whose clock is far behind stamped
/// 100 and 99 days ago that the database received yesterday are in the window, and one a node whose
/// clock is far ahead stamped yesterday that the database received 100 days ago is not. By `at` the
/// trend read the one and missed the two.
#[test]
fn x_delta_schema_money2_22_the_fill_trend_windows_its_samples_by_the_receipt() {
    let (svc, db) = paid_drive();
    let ladder = crate::price_tests::decided(1, 0);
    let tier = ladder
        .tiers
        .iter()
        .find(|t| t.watch_fill)
        .expect("a tier whose fill is watched");
    let midnight = |days_ago: i64| (T.div_euclid(DAY) - days_ago) * DAY;
    let sample = |at: i64, received: i64| {
        db.exec(&format!(
            "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {at}, {}, 1, 1000, {received})",
            tier.quota_bytes
        ));
    };
    sample(midnight(100), T - DAY);
    sample(midnight(99), T - DAY);
    sample(midnight(1), T - 100 * DAY);
    let reports = ready(crate::tiers::fills(
        &svc,
        &ladder,
        &std::collections::BTreeMap::new(),
        T,
    ))
    .expect("the fills");
    let report = reports
        .iter()
        .find(|r| r.tier == tier.id)
        .expect("the watched tier's report");
    assert_eq!(report.samples, 2, "windowed by the receipt");
}

/// REVIEW28 T1-TS4: the account policy over rows, not over source text. An unpaid drive meets
/// its steps in turn - read-only, locked - and the tick runs on for ten years: nothing is
/// deleted, no row of the drive, its bucket, its members, its keys or its archive goes, no
/// deletion mark is set on any of them. The text gate (`no_policy_path_deletes_an_active_drive_s_data`)
/// finds a deletion written in the places it knows; this finds one written through any helper.
#[test]
fn t1_ts4_ten_years_of_ticks_over_an_unpaid_drive_delete_nothing() {
    let (svc, db) = paid_drive();
    db.exec(&recovery_key("rk_kit", &key(3), "kit"));
    db.exec("insert into device_keys(id, drive, family, pubkey, created_at, mac) values('dk_1', 'd_x', 'f_p', 'pk', 1, 'x')");
    let kept_rows = |db: &Sqlite| {
        [
            "drives",
            "buckets",
            "drive_members",
            "recovery_keys",
            "device_keys",
        ]
        .map(|t| db.count(&format!("from {t}")))
    };
    let before = kept_rows(&db);
    let period = T + 30 * DAY;
    for (i, years_after) in [15 * DAY, 105 * DAY, 400 * DAY, 3_650 * DAY]
        .into_iter()
        .enumerate()
    {
        // each tick a moment later than the one before: the lease of the last one ended
        let now = period + years_after;
        ready(svc.tick(now, &crate::SchedulerToken::scheduler()));
        assert_eq!(
            kept_rows(&db),
            before,
            "tick {i} at period + {} days",
            years_after / DAY
        );
        assert_eq!(
            db.count("from drives where deleted_at is not null"),
            0,
            "no drive marked deleted"
        );
        assert_eq!(
            db.count("from buckets where deleted_at is not null"),
            0,
            "no bucket marked deleted"
        );
        let status = one(&db, "select status from drives where id = 'd_x'").unwrap_or_default();
        assert!(
            ["active", "read_only", "archived"].contains(&status.as_str()),
            "tick {i}: the drive is {status}"
        );
    }
    assert_eq!(
        one(&db, "select status from drives where id = 'd_x'"),
        Some("archived".into()),
        "locked in the end, with its files kept offline"
    );
    assert_eq!(db.count("from drive_archives where drive = 'd_x'"), 1);
}

// ---- X-DELTA-KEYS5-5: a family nobody ever held ------------------------------------------------------------------

/// A request of the device that was handed `token`: what a joining device's first call is.
fn as_device(token: &str, path: &str) -> Request {
    let mut r = call("GET", path, "");
    r.headers = vec![("authorization".into(), format!("Bearer {token}"))];
    r
}

/// X-DELTA-KEYS5-5: an "Add a device" whose code never reached its device left a family nobody holds, and on a PAID drive -
/// the product's normal state - it did not run out while the drive was paid (plus its grace): it showed on the device list
/// and counted toward the 64 devices until a lockdown or a removal. Through the route and the tick: the owner's device and
/// 63 codes nobody carried fill the drive; one code reaches its device; inside the join deadline nothing goes; past it a
/// device that presents its code is refused (401) and the tick deletes the families nobody held - the family and nothing
/// else - while the one used once and the owner's stay, and the 64th place is free again.
#[test]
fn x_delta_keys5_5_a_family_nobody_ever_held_runs_out_after_its_join_deadline_even_on_a_paid_drive()
{
    let (svc, db) = paid_drive();
    let deadline = crate::drives::JOIN_DEADLINE_SECS.to_i64();
    let limit = crate::drives::DEVICES_MAX;
    let tick = |at: i64| ready(svc.tick(at, &crate::SchedulerToken::scheduler()));
    let add = |name: &str, at: i64| {
        let body = json!({ "member": name }).to_string();
        ask(&svc, call("POST", "/v1/drives/d_x/members", &body), at)
    };
    let mut tokens = Vec::new();
    for i in 1..limit {
        let r = add(&format!("m_{i:02}"), T);
        assert_eq!(r.status, 201, "device {i}: {}", body_of(&r));
        let token = body_of(&r)["drive_token"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        tokens.push(token);
    }
    let r = add("m_over", T);
    assert_eq!(r.status, 409, "the 65th: {}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_devices");
    // one of the codes reaches its device: the first use, a day later
    let r = ask(&svc, as_device(&tokens[0], "/v1/drives/d_x"), T + DAY);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // inside the deadline nothing goes
    tick(T + deadline - DAY);
    assert_eq!(
        db.count("from drive_tokens"),
        limit,
        "every family stays inside its deadline"
    );
    // past it: the device that presents its code is refused, the one that was used is not
    let late = T + deadline + 2 * DAY;
    let r = ask(&svc, as_device(&tokens[1], "/v1/drives/d_x"), late);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "credentials_revoked");
    let r = ask(&svc, as_device(&tokens[0], "/v1/drives/d_x"), late);
    assert_eq!(r.status, 200, "used once: {}", body_of(&r));
    // and the tick deletes the ones nobody held, the families and nothing else
    let members = db.count("from drive_members");
    tick(late);
    assert_eq!(
        left(&db, "drive_tokens", "member"),
        ["m_01", "owner"],
        "the one used and the owner's stay"
    );
    assert_eq!(
        db.count("from drive_members"),
        members,
        "no member row goes with a family"
    );
    // the 64th place is free again
    let r = add("m_again", late + 60);
    assert_eq!(r.status, 201, "{}", body_of(&r));
}

/// X-DELTA-KEYS5-5: which families the join deadline is for. One row of each kind, made long ago and never presented: only
/// a joining device's goes - not the owner's (a pool drive's waits in the pool for its signup, a sealed signup's for the
/// buyer's app, a recovery hand-over's for the owner), not a pick-up's, not a recovery lockdown's pending one - nor one
/// whose first token was presented or rotated, nor a revoked one (its own purge's). The Rust rule the token is checked
/// by on use and the SQL the tick deletes by are one rule: for every row they agree, and the tick's retention runs the SQL.
#[test]
fn x_delta_keys5_5_the_deadline_is_for_a_joining_devices_family_and_the_token_and_the_tick_agree() {
    let (svc, db) = paid_drive();
    let long_ago = T - 30 * DAY;
    // (member, generation, current_used): the first token presented or not, rotated or not
    let rows = [
        ("m_never", 0, false),
        ("laptop", 0, false),
        ("m_used_once", 0, true),
        ("m_refreshed", 1, false),
        ("m_refreshed_and_used", 1, true),
        (crate::drives::OWNER_MEMBER, 0, false),
        ("pickup-2", 0, false),
        (crate::drives::RECOVERY_PENDING, 0, false),
    ];
    let make = |family: &str, member: &str, generation: i64, current_used: bool, revoked: bool| {
        FamilyRow {
            family: family.into(),
            drive: "d_x".into(),
            member: member.into(),
            current_hash: crate::token_hash(&format!("t-{family}")),
            generation,
            used_hashes: String::new(),
            created_at: long_ago,
            last_used_at: Some(long_ago),
            revoked_at: revoked.then_some(long_ago + DAY),
            current_used,
        }
    };
    let families: Vec<FamilyRow> = rows
        .iter()
        .enumerate()
        .map(|(i, (member, generation, used))| {
            make(&format!("f_{i}"), member, *generation, *used, false)
        })
        .collect();
    for f in &families {
        db.stmt(&azlin_proto::private::rows::family_insert(&master(), f));
    }
    // a revoked family of a joining device: its own purge's, never the deadline's
    db.stmt(&azlin_proto::private::rows::family_insert(
        &master(),
        &make("f_99", "m_revoked", 0, false, true),
    ));
    // the Rust rule, row by row
    let past = |f: &FamilyRow| {
        crate::drives::never_held_past_deadline(f, azlin_proto::units::UnixSecs::new(T))
    };
    let goes: Vec<&str> = families
        .iter()
        .filter(|&f| past(f))
        .map(|f| f.member.as_str())
        .collect();
    assert_eq!(
        goes,
        ["m_never", "laptop"],
        "the families nobody held that the server did not make"
    );
    let young = FamilyRow {
        created_at: T - DAY,
        ..make("f_new", "m_never", 0, false, false)
    };
    assert!(!past(&young), "inside the deadline");
    // the tick's retention runs the SQL twin
    let stmts = crate::retention(T);
    let deadline = crate::drives::JOIN_DEADLINE_SECS.to_i64();
    let sql = crate::drives::join_deadline_sql();
    let stmt = stmts
        .iter()
        .find(|s| s.sql == sql)
        .expect("the tick's retention carries the join deadline's statement");
    assert_eq!(stmt.args, azlin_proto::args![T - deadline]);
    ready(svc.db.execute_many(&stmts)).expect("the retention");
    let mut stay: Vec<String> = families
        .iter()
        .filter(|&f| !past(f))
        .map(|f| f.family.clone())
        .collect();
    stay.extend(["f_99".to_string(), "f_p".to_string()]);
    stay.sort();
    assert_eq!(
        left(&db, "drive_tokens", "family"),
        stay,
        "the SQL deletes the rows the Rust rule names, and no other"
    );
}
