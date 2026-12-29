//! WO-1 (REVIEW-CONTROL RC5, MONEY-APPS finding 1), on Turso's SQL: a drive's tier, quota, status and
//! paid-until day carry a MAC and the row's version. Whoever could write the control database set a
//! far `period_until` (or `status = 'active'`) and a lapsed drive was never held: free storage. The
//! token server reads a drive only as its MAC vouches for it (a row that does not verify is refused
//! and never MAC'd again), changes it only with a compare-and-set on its version, and its tick reads
//! the whole table against the MACs, because a plant that hides a drive from the tick's selects is
//! exactly what the selects cannot find. A child of `drives`, whose private helpers it reaches.

use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, DriveFields, DriveRow, DriveTrust};
use serde_json::json;

use super::entitlement;
use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::races_sqlite_tests::{master, one};
use crate::sqlite_db::{
    seed_drive, seed_second_drive, seeded, signed_drive_sql, sqlite_service, Sqlite,
};
use crate::tests::{ready, scripted, Row};
use crate::{Response, Service};

const DAY: i64 = 86_400;
/// A period no payment made: what a writer sets to keep a lapsed drive "paid".
const FAR: i64 = 9_999_999_999;

/// Drive `d_x` as the token server wrote it (WO-1): in `status`, paid until `period_until`, its row
/// at version 1 with the MAC of a master the server holds.
fn signed(status: &str, period_until: i64) -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, status, period_until, T);
    db.exec(&signed_drive_sql(&seeded(status, period_until), 1));
    (svc, db)
}

/// `GET /v1/drives/d_x` with the owner's token: what any request that loads the drive meets.
fn info(svc: &Service<Sqlite>) -> Response {
    ready(svc.handle(call("GET", "/v1/drives/d_x", ""), T))
}

/// The columns of `d_x`'s row a writer or the server changes, as stored.
fn stored(db: &Sqlite) -> Vec<Option<String>> {
    [
        "status",
        "period_until",
        "version",
        "mac",
        "tier",
        "quota_bytes",
        "had_recovery_key",
    ]
    .iter()
    .map(|c| one(db, &format!("select {c} from drives where id = 'd_x'")))
    .collect()
}

/// `d_x`'s row as the database holds it, for the MAC to be checked.
pub(crate) fn row_of(db: &Sqlite) -> DriveRow {
    let text = |c: &str| one(db, &format!("select {c} from drives where id = 'd_x'"));
    let int = |c: &str| text(c).and_then(|v| v.parse::<i64>().ok());
    DriveRow {
        fields: DriveFields {
            id: "d_x".into(),
            bucket: text("bucket").unwrap_or_default(),
            tier: text("tier").unwrap_or_default(),
            quota_bytes: azlin_proto::units::ByteSize::from_i64(int("quota_bytes").unwrap_or(-1))
                .unwrap_or_default(),
            status: text("status").unwrap_or_default(),
            period_until: int("period_until").map(azlin_proto::units::UnixSecs::new),
            recovery_keys: match int("had_recovery_key") {
                Some(0) => rowsig::RecoveryKeys::NeverHad,
                Some(1) => rowsig::RecoveryKeys::HasHad,
                other => panic!("had_recovery_key: {other:?}"),
            },
        },
        version: int("version").unwrap_or(-1),
        mac: text("mac"),
    }
}

/// What the MAC of `d_x`'s row says of it under the test master.
pub(crate) fn trust(db: &Sqlite) -> DriveTrust {
    row_of(db).trust(&[master()])
}

/// `(read_only, read_only_reason)` of the bucket `d-x` the nodes read.
fn bucket_state(db: &Sqlite) -> (String, Option<String>) {
    (
        one(db, "select read_only from buckets where name = 'd-x'").unwrap_or_default(),
        one(
            db,
            "select read_only_reason from buckets where name = 'd-x'",
        ),
    )
}

fn bucket_version(db: &Sqlite) -> Option<String> {
    one(db, "select version from buckets where name = 'd-x'")
}

// ---- readers: a row that does not verify is refused ------------------------------------------

/// Every field the MAC covers, changed by a writer after the server MAC'd the row: the drive is
/// refused (500, "inconsistent"), never read as what the row says - a lapsed read-only drive made
/// `active`, its period moved out, its tier or quota raised - and the server writes nothing to put
/// it right: a MAC over what a writer left would make the forgery genuine.
#[test]
fn wo_1_a_drive_row_a_writer_changed_is_refused_and_never_read_as_what_it_says() {
    let lapsed = T - 20 * DAY;
    let (svc, db) = signed("read_only", lapsed);
    assert_eq!(
        trust(&db),
        DriveTrust::Signed,
        "setup: the row as the server wrote it"
    );
    let r = info(&svc);
    assert_eq!(r.status, 200, "the control: {}", body_of(&r));
    for (what, forge) in [
        ("status", "update drives set status = 'active'"),
        ("period_until", "update drives set period_until = 9999999999"),
        ("tier", "update drives set tier = '10TB'"),
        (
            "quota_bytes",
            "update drives set quota_bytes = quota_bytes * 1000",
        ),
        ("version", "update drives set version = version + 1"),
        ("a MAC cleared", "update drives set mac = null"),
        (
            "a MAC of nothing",
            "update drives set mac = 'g0:0000000000000000000000000000000000000000000000000000000000000000'",
        ),
    ] {
        let (svc, db) = signed("read_only", lapsed);
        db.exec(&format!("{forge} where id = 'd_x'"));
        let planted = stored(&db);
        let r = info(&svc);
        assert_eq!(r.status, 500, "{what}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "internal", "{what}");
        assert_eq!(
            stored(&db),
            planted,
            "{what}: the server does not MAC what a writer left"
        );
    }
}

/// The bucket column is covered too: a drive pointed at another drive's bucket opens nothing (the
/// id names the bucket as well, RCONTROL17 RC5, and now the MAC does).
#[test]
fn wo_1_a_drive_pointed_at_another_bucket_is_refused() {
    let (svc, db) = signed("active", T + 30 * DAY);
    db.exec("update drives set bucket = 'd-other' where id = 'd_x'");
    let r = info(&svc);
    assert_eq!(r.status, 500, "{}", body_of(&r));
}

/// Rows from before the columns (version 0, no MAC) are served until the re-signing run MACs them
/// and the rollout requires MACs (`drive_mac_required`, a signed `node_config` row): then an
/// unsigned row is refused, and so is a row of the knob nobody signed - the strictest reading - or
/// one a master the server does not hold signed.
#[test]
fn wo_1_rows_from_before_the_macs_are_served_until_the_rollout_requires_them() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * DAY, T);
    let key = rowsig::DRIVE_MAC_REQUIRED_KEY;
    let r = info(&svc);
    assert_eq!(
        r.status,
        200,
        "a row from before the columns: {}",
        body_of(&r)
    );
    let set = |value: &str, by: &MasterKey, at: i64| {
        ready(rowsig::set_config(&svc.db, by, key, value, at)).expect("the knob is written")
    };
    set("0", &master(), T);
    assert_eq!(info(&svc).status, 200, "the knob says not required");
    set("1", &master(), T + 1);
    let r = info(&svc);
    assert_eq!(
        r.status,
        500,
        "required, and the row has no MAC: {}",
        body_of(&r)
    );
    set("0", &master(), T + 2);
    assert_eq!(info(&svc).status, 200, "the rollout can go back");
    // a writer's row of the knob: no signature, so it reads as required
    db.exec(&format!(
        "insert or replace into node_config(key, value, version, sig) values('{key}', '0', 1, null)"
    ));
    assert_eq!(
        info(&svc).status,
        500,
        "a knob nobody signed reads as required"
    );
    // signed by a master this server does not hold: the same
    set("0", &MasterKey::new(0, [9; 32]), T + 3);
    assert_eq!(
        info(&svc).status,
        500,
        "a knob an unknown master signed reads as required"
    );
    set("0", &master(), T + 4);
    assert_eq!(info(&svc).status, 200, "a held master's word counts");
}

/// A signing run that adopts nothing (live once the root is published, REVIEW28 C1-3) leaves a drive
/// row from before the MACs exactly as it is - counted as left, so the rollout is not ready to
/// require MACs, and the drive is still served - and the run that adopts MACs it at version 1, after
/// which the rollout is ready and the row verifies. An adoption that ignored the flag would MAC what
/// a Turso writer planted without anyone having asked for it.
#[test]
fn wo_1_a_run_that_adopts_nothing_leaves_a_drive_from_before_as_it_is() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * DAY, T);
    let (m, held) = (master(), vec![master()]);
    let before = stored(&db);
    let out = ready(azlin_proto::private::rows::remac_token_rows(
        &svc.db, &held, &m, false,
    ))
    .expect("a run");
    assert_eq!(
        (out.adopted, out.drives, out.drives_left, out.drives_ready),
        (0, 0, 1, false),
        "{out:?}"
    );
    assert_eq!(
        stored(&db),
        before,
        "a run that adopts nothing writes nothing"
    );
    assert_eq!(
        info(&svc).status,
        200,
        "the drive from before is still served"
    );
    let out = ready(azlin_proto::private::rows::remac_token_rows(
        &svc.db, &held, &m, true,
    ))
    .expect("a run that adopts");
    assert_eq!(
        (out.adopted, out.drives_left, out.drives_ready),
        (1, 0, true),
        "{out:?}"
    );
    assert_eq!((row_of(&db).version, trust(&db)), (1, DriveTrust::Signed));
    assert_eq!(info(&svc).status, 200, "and after its adoption");
}

/// A row that never had a MAC but claims a version has lost it: a writer's (the server writes both
/// together), refused whether or not MACs are required.
#[test]
fn wo_1_a_version_without_a_mac_is_a_writers() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * DAY, T);
    db.exec("update drives set version = 3 where id = 'd_x'");
    assert_eq!(trust(&db), DriveTrust::Forged);
    let r = info(&svc);
    assert_eq!(r.status, 500, "{}", body_of(&r));
}

/// The scripted answers of a drive `d_x` of the owner (`pending_tests::rows`: active, paid for 30
/// days) whose `select d.*` row carries `more` beside the columns the canned row has - the version
/// and the MAC, or garbage in their place, or nothing at all.
fn answers_with(more: Row) -> Vec<(&'static str, Vec<Row>)> {
    let mut answers = rows("owner", false);
    assert_eq!(answers[0].0, "from drives d", "setup: the drive's read");
    answers[0].1[0].extend(more);
    answers
}

/// `GET /v1/drives/d_x` (what loads the drive through `find_drive`) on a scripted database whose
/// drive row carries `more`: the answer's status, and what `find_drive` made of the row - its
/// version and MAC, or the status it refused with.
fn read_scripted(more: Row) -> (u16, Result<(i64, Option<String>), u16>) {
    let (svc, _) = scripted(answers_with(more.clone()));
    let status = ready(svc.handle(call("GET", "/v1/drives/d_x", ""), T)).status;
    let (svc, _) = scripted(answers_with(more));
    let loaded = match ready(crate::drives::find_drive(&svc, "d_x")) {
        Ok(Some(drive)) => Ok((drive.version, drive.mac)),
        Ok(None) => Err(404),
        Err(refused) => Err(refused.status),
    };
    (status, loaded)
}

/// `find_drive` takes the row's version and MAC from the read its MAC check made
/// (`DriveRow::of`), as the share peer's loader does, and not from a second read by another rule: a
/// row with neither column - one from before the columns, as a scripted `select d.*` gives it - is
/// version 0 with no MAC and is served while MACs are not required (it answered 500, "a record of
/// the account database does not read", because `opt_int` of a column that is not in the row is an
/// error where `DriveRow::of` reads it as version 0: 115 scripted tests of the token server met it).
/// A column that IS there reads as it is: a signed row at version 3 is version 3 with its MAC, and a
/// version that is there but no number is an error and never version 0 (a failed read is not an
/// absent value).
#[test]
fn wo_1_find_drive_reads_the_version_and_mac_as_the_check_read_them() {
    // neither column in the row: from before the columns
    assert_eq!(
        read_scripted(vec![]),
        (200, Ok((0, None))),
        "version 0, no MAC, served"
    );
    // both columns, as a signed row has them
    let fields = DriveFields {
        id: "d_x".into(),
        bucket: "d-x".into(),
        tier: "100GB".into(),
        quota_bytes: azlin_proto::units::ByteSize::from_i64(1).unwrap_or_default(),
        status: "active".into(),
        period_until: Some(entitlement::day(T + 30 * DAY)),
        recovery_keys: rowsig::RecoveryKeys::NeverHad,
    };
    let mac = rowsig::row_mac(&master(), &rowsig::drive_msg(&fields, 3));
    let signed: Row = vec![("version", json!(3)), ("mac", json!(mac))];
    assert_eq!(
        read_scripted(signed),
        (200, Ok((3, Some(mac)))),
        "the version and MAC the row has"
    );
    // a column that is there and does not read: never version 0
    for (what, garbage) in [
        ("a version of text", vec![("version", json!("x"))]),
        (
            "a version of text beside a MAC",
            vec![("version", json!("x")), ("mac", json!("m"))],
        ),
    ] {
        assert_eq!(read_scripted(garbage), (500, Err(500)), "{what}");
    }
}

/// A share is made with a peer drive read the same way: a peer whose row a writer changed takes no
/// share (and a peer as the server wrote it does).
#[test]
fn wo_1_a_peer_drive_whose_record_a_writer_changed_takes_no_share() {
    for forged in [false, true] {
        let (svc, db) = sqlite_service();
        seed_drive(&db, "active", T + 30 * DAY, T);
        seed_second_drive(&db, "active", T + 30 * DAY, T);
        let mut peer = seeded("active", T + 30 * DAY);
        peer.id = "d_y".into();
        peer.bucket = "d-y".into();
        db.exec(&signed_drive_sql(&peer, 1));
        if forged {
            db.exec("update drives set quota_bytes = quota_bytes * 1000 where id = 'd_y'");
        }
        let body = json!({"prefix": "shared/", "grantee": "d_y", "perms": "ro"}).to_string();
        let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares", &body), T));
        if forged {
            assert_eq!(r.status, 500, "{}", body_of(&r));
            assert_eq!(db.count("from share_grants"), 0, "no grant is written");
        } else {
            assert_eq!(r.status, 201, "the control: {}", body_of(&r));
            assert_eq!(db.count("from share_grants"), 1);
        }
    }
}

/// A family idle for 90 days is kept only while its drive is paid or in its grace or locked, and
/// that is read from the MAC'd row: a period a writer set keeps no family, and a status a writer
/// made `archived` neither.
#[test]
fn wo_1_a_period_a_writer_set_keeps_no_idle_family() {
    let paid = |svc: &Service<Sqlite>| ready(super::paid_or_in_grace(svc, "d_x", T)).ok();
    let (svc, _) = signed("active", T + 30 * DAY);
    assert_eq!(paid(&svc), Some(true), "paid");
    let (svc, _) = signed("read_only", T - 200 * DAY);
    assert_eq!(paid(&svc), Some(false), "lapsed far past its grace");
    let (svc, _) = signed("archived", T - 200 * DAY);
    assert_eq!(paid(&svc), Some(true), "locked: it can still come back");
    // a writer's changes
    let (svc, db) = signed("read_only", T - 200 * DAY);
    db.exec(&format!(
        "update drives set period_until = {FAR} where id = 'd_x'"
    ));
    assert_eq!(paid(&svc), Some(false), "a far period nobody paid");
    let (svc, db) = signed("read_only", T - 200 * DAY);
    db.exec("update drives set status = 'archived' where id = 'd_x'");
    assert_eq!(paid(&svc), Some(false), "a lock nobody made");
}

// ---- the tick: a plant that hides a drive from the selects ------------------------------------

/// The plant of WO-1: an unpaid drive's period moved out (or its status made `active` while the
/// select looks for lapsed ones) hides it from every select of the tick, which is how the unpaid
/// hold never reached its bucket. The MAC does not hide it: the tick reads a slice of the whole
/// table against the MACs, holds the bucket of a drive whose record does not verify (the signed
/// hold the nodes enforce, the bucket named by the id), reports it as the tick's failure, and
/// leaves the row exactly as the writer left it.
#[test]
fn wo_1_a_plant_that_hides_a_lapsed_drive_from_the_selects_is_found_by_the_sweep() {
    let lapsed = T - 20 * DAY;
    let (svc, db) = signed("active", lapsed);
    db.exec(&format!(
        "update drives set period_until = {FAR} where id = 'd_x'"
    ));
    let planted = stored(&db);
    assert_eq!(bucket_state(&db).0, "0", "setup: the bucket takes writes");
    let done = ready(crate::drives::read_only_lapsed(&svc, T));
    assert!(done.is_err(), "the forged record is the tick's failure");
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string())),
        "the drive's bucket is held unpaid meanwhile"
    );
    assert_eq!(
        stored(&db),
        planted,
        "the row is left as the writer left it: MAC'd again it would be genuine"
    );
    assert_eq!(db.count("from lockdown_log where drive = 'd_x'"), 0);
}

/// The same drive found by the tick's own select (it IS lapsed and `active`) but whose record does
/// not verify: not believed either - it is not marked read-only on the strength of a row a writer
/// touched - but held, once.
#[test]
fn wo_1_a_drive_the_select_finds_but_whose_record_does_not_verify_is_held_not_corrected() {
    let lapsed = T - 20 * DAY;
    let (svc, db) = signed("active", lapsed);
    db.exec("update drives set tier = '10TB' where id = 'd_x'");
    let planted = stored(&db);
    let before = bucket_version(&db);
    let done = ready(crate::drives::read_only_lapsed(&svc, T));
    assert!(done.is_err());
    assert_eq!(
        stored(&db),
        planted,
        "no step is taken on a record nobody vouches for"
    );
    assert_eq!(bucket_state(&db).0, "1", "its bucket is held");
    let once = bucket_version(&db);
    assert_ne!(once, before, "the hold is a signed write of the bucket");
    // the next tick finds the hold there: the bucket is not signed again every five minutes
    let done = ready(crate::drives::read_only_lapsed(&svc, T + 300));
    assert!(done.is_err(), "still a failure the watcher counts");
    assert_eq!(
        bucket_version(&db),
        once,
        "a bucket held already is not written again"
    );
}

/// A drive that is signed and lapsed goes the way it always went (the select, the signed step, the
/// hold): the sweep says nothing of it.
#[test]
fn wo_1_a_signed_lapsed_drive_is_held_by_the_select_and_the_sweep_finds_nothing() {
    let (svc, db) = signed("active", T - 20 * DAY);
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("read_only", 2, DriveTrust::Signed),
        "the step is a signed write at the next version"
    );
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string()))
    );
}

/// Rows from before the MACs are counted, not failed, while MACs are not required; once they are, an
/// unsigned row is held like a forged one.
#[test]
fn wo_1_unsigned_rows_are_held_only_once_macs_are_required() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * DAY, T);
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    assert!(out.end().is_ok(), "not required yet: counted in a line");
    assert_eq!(bucket_state(&db).0, "0");
    ready(rowsig::set_config(
        &svc.db,
        &master(),
        rowsig::DRIVE_MAC_REQUIRED_KEY,
        "1",
        T,
    ))
    .expect("the knob");
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    assert!(
        out.end().is_err(),
        "required: an unsigned row fails the tick"
    );
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string())),
        "and its bucket is held"
    );
}

/// The sweep reads one slice of the table a tick and every slice in turn: the slice follows the
/// tick's time, no state is kept. Two forged drives (`d_x` and `d_y`, in the slices of `x` and `y`
/// once a slice holds one row) are found on the ticks of their slices, not before.
#[test]
fn wo_1_the_sweep_reads_one_slice_a_tick_and_every_slice_in_turn() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    seed_second_drive(&db, "active", T - 20 * DAY, T);
    db.exec(&signed_drive_sql(&seeded("active", T - 20 * DAY), 1));
    let mut peer = seeded("active", T - 20 * DAY);
    peer.id = "d_y".into();
    peer.bucket = "d-y".into();
    db.exec(&signed_drive_sql(&peer, 1));
    // a writer hides both
    db.exec(&format!("update drives set period_until = {FAR}"));
    let held = |bucket: &str| {
        one(
            &db,
            &format!("select read_only from buckets where name = '{bucket}'"),
        ) == Some("1".to_string())
    };
    // the tick whose slice is `n` of 32 (a slice holds one row, so two rows are 32 slices); the
    // slices are the ranges between the prefixes `d_2`..`d_7`, `d_a`..`d_z` in the order they
    // sort: `d_x` is the 30th (29), `d_y` the 31st (30)
    let tick = |n: i64| {
        let now = (T / 300 / 32) * 32 * 300 + n * 300;
        let mut out = crate::drives::Sweep::default();
        ready(entitlement::sweep_in(
            &svc,
            entitlement::day(now),
            &mut out,
            1,
        ))
        .expect("read");
        out.end()
    };
    assert!(
        tick(0).is_ok(),
        "the first slice (below `d_3`) holds neither"
    );
    assert!(!held("d-x") && !held("d-y"));
    assert!(tick(29).is_err(), "the slice of `x` holds d_x");
    assert!(held("d-x") && !held("d-y"), "only d_x so far");
    assert!(tick(30).is_err(), "the slice of `y` holds d_y");
    assert!(held("d-x") && held("d-y"), "every slice was read");
}

/// The slices cut the id space: every string - an id of the server, a legacy or a test id, one that
/// is none - falls in exactly one slice of 1, 32 or 1024, the slice is taken modulo the number of
/// slices, and the number grows with the table.
#[test]
fn wo_1_the_slices_cover_every_string_once() {
    use entitlement::{slice_bounds, slices, SLICE_ROWS};
    assert_eq!(
        [
            slices(0, SLICE_ROWS),
            slices(SLICE_ROWS, SLICE_ROWS),
            slices(SLICE_ROWS + 1, SLICE_ROWS),
            slices(32 * SLICE_ROWS, SLICE_ROWS),
            slices(32 * SLICE_ROWS + 1, SLICE_ROWS),
            slices(5, 0),
        ],
        [1, 1, 32, 32, 1024, 32],
        "one slice, then 32, then 1024 (a slice of no rows is one row)"
    );
    let mut ids: Vec<String> = [
        "", "a", "d", "d_", "d_2", "d_7", "d_a", "d_z", "d_zz", "d_~", "e", "D_ABC", "d-x", "~",
        "d_x",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for first in ["2", "7", "a", "b", "m", "z"] {
        for second in ["2", "7", "a", "k", "z"] {
            ids.push(format!("d_{first}{second}rest"));
        }
    }
    for of in [1, 32, 1024] {
        for id in &ids {
            let hits = (0..of)
                .filter(|n| {
                    let (from, to) = slice_bounds(*n, of);
                    from.as_deref().is_none_or(|f| f <= id.as_str())
                        && to.as_deref().is_none_or(|t| id.as_str() < t)
                })
                .count();
            assert_eq!(hits, 1, "{id:?} in {of} slices");
        }
    }
    assert_eq!(slice_bounds(33, 32), slice_bounds(1, 32), "modulo");
    assert_eq!(
        slice_bounds(-1, 32),
        slice_bounds(31, 32),
        "modulo, never negative"
    );
    assert_eq!(
        slice_bounds(0, 1),
        (None, None),
        "one slice is the whole table"
    );
}

/// Which slice a tick reads follows from the time - `(now / TICK) % slices` - so the whole table is
/// read only if the Worker's cron fires once per `TICK`: fired every hour it would read twelve
/// slices apart and, of 32, only every fourth one for ever (12 and 32 share a factor). The period
/// is written in two places, the constant and the cron line of the Worker, and this ties them.
#[test]
fn wo_1_the_slice_period_is_the_workers_cron_period() {
    let toml = include_str!("../../../../azworker/token/wrangler.toml");
    let crons: Vec<&str> = toml
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("crons"))
        .collect();
    assert_eq!(crons.len(), 1, "one crons line: {crons:?}");
    let tick = entitlement::TICK.to_i64();
    assert_eq!(tick % 60, 0, "the cron's unit is the minute");
    let every = format!("\"*/{} * * * *\"", tick / 60);
    assert!(
        crons[0].contains(&every),
        "the Worker's cron fires every {} minutes: {}",
        tick / 60,
        crons[0]
    );
}

// ---- writers: every change of the entitlement is a signed step over the version read -----------

/// A pool drive's first refresh is its first use: it counts as active from then on, in a MAC'd row
/// at the next version. Before the MACs the status was a column any writer could set.
#[test]
fn wo_1_a_pool_drives_first_refresh_marks_it_active_in_a_signed_row() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "pool", T + 30 * DAY, T);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("active", 1, DriveTrust::Signed)
    );
}

/// A refresh past the grace marks the drive read-only in a signed row and holds its bucket; a
/// drive that is paid and signed keeps its row as it was.
#[test]
fn wo_1_a_refresh_past_the_grace_writes_a_signed_read_only_row() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("read_only", 1, DriveTrust::Signed)
    );
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string()))
    );
    // paid and signed: a refresh reads it and writes nothing to it
    let (svc, db) = signed("active", T + 30 * DAY);
    let planted = stored(&db);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(stored(&db), planted, "a paid drive's row is not written");
}

/// Two months redeemed at once are two months. The month is added to the row as it was read and
/// written over its version in the same transaction as the spend; the other redemption's month
/// landed between the read and the write (a signed write at the next version), so this one's write
/// changes no row, the transaction - its spend included - rolls back, and the row is read again.
#[test]
fn wo_1_two_months_redeemed_at_once_are_two_months() {
    let (svc, db) = signed("active", T + 30 * DAY);
    let body = crate::guards_sqlite_tests::period_token(&db).to_string();
    db.interleave(
        "insert into period_tokens",
        &signed_drive_sql(&seeded("active", T + 60 * DAY), 2),
    );
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    db.assert_spent();
    let row = row_of(&db);
    assert_eq!(
        (
            row.fields.period_until.map(|p| p.get()),
            row.version,
            trust(&db)
        ),
        (Some(T + 90 * DAY), 3, DriveTrust::Signed),
        "the other month and this one"
    );
    assert_eq!(db.count("from period_tokens"), 1, "the token is spent once");
}

/// A voucher's days are added the same way: over the version read, in the transaction of the spend.
#[test]
fn wo_1_two_vouchers_redeemed_at_once_are_two_voucher_months() {
    let (svc, db) = signed("active", T + 30 * DAY);
    let code = azlin_proto::voucher::generate();
    let n = azlin_proto::voucher::normalize(&code).expect("a code");
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{}', null, 1, 0, 'site')",
        azlin_proto::voucher::hash(&n)
    ));
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("active", T + 60 * DAY), 2),
    );
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    db.assert_spent();
    let row = row_of(&db);
    assert_eq!(
        (
            row.fields.period_until.map(|p| p.get()),
            row.version,
            trust(&db)
        ),
        (Some(T + 90 * DAY), 3, DriveTrust::Signed)
    );
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once"
    );
}

/// A drive made on the spot (the dev signup) is born with its MAC, the one the returned drive
/// carries: the first request after it reads a verified row.
#[test]
fn wo_1_a_dev_drive_is_born_with_a_signed_row() {
    let (svc, db) = sqlite_service();
    db.exec(
        "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9001', 'bk', 2, 1, 'local', 1)",
    );
    db.exec(
        "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values(1, 1, 0, 'n1', 'sign1', 'box1', '10.0.0.1:7000', 'http://10.0.0.1:9000', '10.0.0.1', 100)",
    );
    db.sign_rows();
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into node_status(node_id, ready, disk_used, disk_total, reported_at, received_at) values(1, 1, 5, 1000, {now} - 5, {now} - 5)"
    ));
    let (drive, _) = ready(super::create_drive(&svc, "100GB", false, 0, None, T)).expect("made");
    let id = drive.id.clone();
    let text = |c: &str| one(&db, &format!("select {c} from drives where id = '{id}'"));
    assert_eq!(text("version"), Some("1".into()));
    assert_eq!(
        text("mac"),
        drive.mac,
        "the returned drive carries the row's MAC"
    );
    assert_eq!(drive.row().trust(&[master()]), DriveTrust::Signed);
    // and a signed signup is read back by the next request
    let loaded = ready(super::load_drive(&svc, &id)).expect("verified");
    assert_eq!((loaded.version, loaded.mac), (1, drive.mac));
}

/// The dev switch that simulates an unpaid period writes a signed row too.
#[test]
fn wo_1_the_dev_switch_writes_a_signed_row() {
    let (svc, db) = signed("active", T + 30 * DAY);
    svc.cfg.lock().unwrap().dev = true;
    for (on, status, version) in [(true, "read_only", 2), (false, "active", 3)] {
        let body = json!({ "on": on }).to_string();
        let r = ready(svc.handle(call("POST", "/v1/drives/d_x/read_only", &body), T));
        assert_eq!(r.status, 200, "{}", body_of(&r));
        let row = row_of(&db);
        assert_eq!(
            (row.fields.status.as_str(), row.version, trust(&db)),
            (status, version, DriveTrust::Signed),
            "on = {on}"
        );
    }
}

/// The row a pool drive is retired in, a drive locked, a lock paid for and a drive reopened are
/// covered where their flows are tested (`pool_gate_tests`, `guards_sqlite_tests`, `archive_tests`,
/// `races_sqlite_tests`); here the lock, end to end on a signed row: the tick locks a drive whose
/// record verifies, in a signed row, and a drive whose record does not is held and not locked.
#[test]
fn wo_1_the_lock_is_a_signed_step_and_a_forged_row_is_not_locked() {
    let lapsed = T - 105 * DAY;
    let (svc, db) = signed("read_only", lapsed);
    crate::sqlite_db::change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    ready(crate::archive::lock_lapsed(&svc, T)).expect("the tick");
    let row = row_of(&db);
    assert_eq!(
        (row.fields.status.as_str(), row.version, trust(&db)),
        ("archived", 2, DriveTrust::Signed)
    );
    assert_eq!(db.count("from drive_archives where drive = 'd_x'"), 1);
    // a record a writer changed is not locked on its word
    let (svc, db) = signed("read_only", T - 20 * DAY);
    db.exec(&format!(
        "update drives set period_until = {} where id = 'd_x'",
        T - 105 * DAY
    ));
    let planted = stored(&db);
    let done = ready(crate::archive::lock_lapsed(&svc, T));
    assert!(done.is_err(), "its record does not verify");
    assert_eq!(stored(&db), planted);
    assert_eq!(
        db.count("from drive_archives"),
        0,
        "nothing locked, nothing listed"
    );
    assert_eq!(bucket_state(&db).0, "1", "held unpaid meanwhile");
}

// ---- X-DELTA-SCHEMA-MONEY2-2: two unsigned columns decide nothing a tick or a reader looks at -----------------

/// The two columns the MAC does not cover that a writer could plant on a signed, lapsed drive: `deleted_at` (a time) and
/// `lockdown_pending_until` (far ahead), as the SQL of the plant.
fn plants() -> [(&'static str, String); 2] {
    [
        (
            "deleted_at",
            "update drives set deleted_at = 1 where id = 'd_x'".to_string(),
        ),
        (
            "lockdown_pending_until",
            format!("update drives set lockdown_pending_until = {FAR} where id = 'd_x'"),
        ),
    ]
}

/// X-DELTA-SCHEMA-MONEY2-2, the unpaid hold: the MAC covers a drive's id, bucket, tier, quota, status, period and version, not
/// `deleted_at` and not `lockdown_pending_until`, and the select of the hold excluded a drive by both: `update drives set
/// deleted_at = 1` hid a signed lapsed drive from the hold (the sweep of the MACs skipped deleted rows as well), and a far
/// `lockdown_pending_until` took it out of the select - the bucket never got the signed unpaid hold, free storage by one UPDATE.
/// Each column planted on a signed lapsed drive: the tick steps the drive (a signed write at the next version) and holds its
/// bucket, as it does for a drive nobody touched. A drive whose recovery lockdown is pending takes the unpaid hold beside the
/// lockdown's own.
#[test]
fn x_delta_schema_money2_2_a_column_a_writer_plants_on_a_signed_lapsed_drive_does_not_hide_it_from_the_unpaid_hold(
) {
    for (what, plant) in plants() {
        let (svc, db) = signed("active", T - 20 * DAY);
        db.exec(&plant);
        assert_eq!(
            bucket_state(&db).0,
            "0",
            "{what}: setup: the bucket takes writes"
        );
        ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
        let row = row_of(&db);
        assert_eq!(
            (row.fields.status.as_str(), row.version, trust(&db)),
            ("read_only", 2, DriveTrust::Signed),
            "{what}: the step is a signed write at the next version"
        );
        assert_eq!(
            bucket_state(&db),
            ("1".to_string(), Some("unpaid".to_string())),
            "{what}: the bucket is held unpaid"
        );
    }
}

/// X-DELTA-SCHEMA-MONEY2-2, the lock: the select of the lock at the end of the read-only time excluded a drive by `deleted_at`,
/// so a planted column kept a drive past day 104 writable on its credentials for good. Each column planted on a signed drive
/// past its read-only time: the tick locks it (its status `archived`).
#[test]
fn x_delta_schema_money2_2_a_column_a_writer_plants_on_a_signed_drive_past_its_read_only_time_does_not_hide_it_from_the_lock(
) {
    for (what, plant) in plants() {
        let (svc, db) = signed("read_only", T - 105 * DAY);
        db.exec(&plant);
        ready(crate::archive::lock_lapsed(&svc, T)).expect("the tick");
        assert_eq!(
            row_of(&db).fields.status,
            "archived",
            "{what}: the drive is locked"
        );
    }
}

/// X-DELTA-SCHEMA-MONEY2-2, the reader: `find_drive` (and the share peer's loader, its twin) answered 404 for a drive whose
/// unsigned `deleted_at` was set, so no device refreshed and the owner's drive was gone to the token server while its row
/// verified. A planted column is no deletion: the signed drive answers. What the pool's retirement leaves - status `retired`,
/// MAC'd, and `deleted_at` - is gone to both, as it always was.
#[test]
fn x_delta_schema_money2_2_a_drive_a_writer_marked_deleted_still_answers_and_a_retired_one_is_gone()
{
    let (svc, db) = signed("active", T + 30 * DAY);
    db.exec("update drives set deleted_at = 1 where id = 'd_x'");
    assert!(
        ready(super::find_drive(&svc, "d_x"))
            .expect("the read")
            .is_some(),
        "a column nobody signed deletes nothing"
    );
    let r = info(&svc);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    // the retirement: gone, whichever column says so
    let (svc, db) = signed("retired", T - 20 * DAY);
    db.exec("update drives set deleted_at = 5 where id = 'd_x'");
    assert!(
        ready(super::find_drive(&svc, "d_x"))
            .expect("the read")
            .is_none(),
        "a retired drive is gone"
    );
}

/// X-DELTA-SCHEMA-MONEY2-2, the sweep: the tick's read of the whole table against the MACs skipped deleted rows (and
/// `remac_token_rows` with it), so a row a writer marked deleted was the one place a forgery could sit unseen. It reads every
/// row now: a retired row that verifies - what the pool leaves - is no failure and is held by no tick; one a writer changed is
/// found, and its bucket takes the unpaid hold.
#[test]
fn x_delta_schema_money2_2_the_sweep_reads_deleted_rows_and_a_retired_drive_is_no_failure() {
    let (svc, db) = signed("retired", T - 20 * DAY);
    db.exec("update drives set deleted_at = 5 where id = 'd_x'");
    ready(crate::drives::read_only_lapsed(&svc, T))
        .expect("the tick: a retired drive is nothing to hold");
    assert_eq!(
        bucket_state(&db).0,
        "0",
        "nothing is held for a retired drive"
    );
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    assert!(
        out.end().is_ok(),
        "a retired row that verifies is no failure"
    );
    // a writer changes the deleted row: the sweep that skipped it finds it now
    db.exec("update drives set quota_bytes = quota_bytes * 1000 where id = 'd_x'");
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    assert!(
        out.end().is_err(),
        "a deleted row that does not verify is found"
    );
    assert_eq!(bucket_state(&db).0, "1", "its bucket is held");
    // the re-signing run MACs the deleted row again too (a rotation would leave its MAC under a retired generation)
    let (svc, db) = signed("retired", T - 20 * DAY);
    db.exec("update drives set deleted_at = 5 where id = 'd_x'");
    let (m, held) = (master(), vec![master()]);
    let out = ready(azlin_proto::private::rows::remac_token_rows(
        &svc.db, &held, &m, false,
    ))
    .expect("a run");
    assert_eq!(
        (out.drives, out.drives_left, out.drives_ready),
        (1, 0, true),
        "the deleted row is MAC'd again with the rest: {out:?}"
    );
}

/// X-DELTA-SCHEMA-MONEY2-2, the sweep's count: the table is cut into slices by the number of EVERY row the slices' reads
/// return - the retired ones the pool leaves, a row a writer marked deleted - and a count that left them out cut it into too
/// few: slices longer than the `limit` of their read, whose rows past that limit were never read. Three rows, one of them
/// retired, in slices of two rows are 32 slices (the two live ones alone would be one: every tick would read the whole table).
#[test]
fn x_delta_schema_money2_2_the_sweeps_slices_are_sized_by_every_row_it_reads_the_deleted_ones_too()
{
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    seed_second_drive(&db, "active", T - 20 * DAY, T);
    db.exec(&signed_drive_sql(&seeded("active", T - 20 * DAY), 1));
    let mut peer = seeded("active", T - 20 * DAY);
    peer.id = "d_y".into();
    peer.bucket = "d-y".into();
    db.exec(&signed_drive_sql(&peer, 1));
    // the pool's retirement: a third row, signed, `retired` and marked deleted with it, in the slice of `a`
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at, deleted_at) values('d_a', 'd-a', 1, '100GB', {}, 'retired', {}, {}, 5)",
        1i64 << 30,
        T - 20 * DAY,
        T - DAY
    ));
    let mut retired = seeded("retired", T - 20 * DAY);
    retired.id = "d_a".into();
    retired.bucket = "d-a".into();
    db.exec(&signed_drive_sql(&retired, 1));
    // a writer hides the two live drives
    db.exec(&format!(
        "update drives set period_until = {FAR} where id != 'd_a'"
    ));
    // the tick whose slice is `n` of 32 (as in the test of the slices above), two rows to a slice
    let tick = |n: i64| {
        let now = (T / 300 / 32) * 32 * 300 + n * 300;
        let mut out = crate::drives::Sweep::default();
        ready(entitlement::sweep_in(
            &svc,
            entitlement::day(now),
            &mut out,
            2,
        ))
        .expect("read");
        out.end()
    };
    assert!(
        tick(0).is_ok(),
        "the first slice (below `d_3`) holds none of the three rows: 32 slices, not one that reads the whole table"
    );
    assert!(tick(29).is_err(), "the slice of `x` holds the forged d_x");
}

/// X-DELTA-SCHEMA-MONEY2-2, the share peer's loader (find_drive's twin): a peer a writer marked deleted - a column nobody
/// signed - still takes a share; a peer the pool retired (status `retired`, MAC'd, `deleted_at` set with it) is no drive to
/// share with.
#[test]
fn x_delta_schema_money2_2_a_peer_a_writer_marked_deleted_still_takes_a_share_and_a_retired_one_does_not(
) {
    for (what, status, want) in [
        ("a column a writer planted", "active", 201),
        ("the pool's retirement", "retired", 404),
    ] {
        let (svc, db) = sqlite_service();
        seed_drive(&db, "active", T + 30 * DAY, T);
        seed_second_drive(&db, "active", T + 30 * DAY, T);
        let mut peer = seeded(status, T + 30 * DAY);
        peer.id = "d_y".into();
        peer.bucket = "d-y".into();
        db.exec(&signed_drive_sql(&peer, 1));
        db.exec("update drives set deleted_at = 1 where id = 'd_y'");
        let body = json!({"prefix": "shared/", "grantee": "d_y", "perms": "ro"}).to_string();
        let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares", &body), T));
        assert_eq!(r.status, want, "{what}: {}", body_of(&r));
        assert_eq!(
            db.count("from share_grants"),
            i64::from(want == 201),
            "{what}: the grant"
        );
    }
}

/// X-DELTA-SCHEMA-MONEY2-2, the checked read every writer, the idle expiry and the lockdown's end take the drive through
/// (`entitlement::check`) and the write that goes with it: a column a writer planted deletes nothing - the signed drive reads
/// as it is - and a retired drive (the pool's retirement) is gone to both, a write finds no drive to change.
#[test]
fn x_delta_schema_money2_2_the_checked_read_and_write_take_a_retired_drive_for_gone_and_a_planted_column_for_nothing(
) {
    let (svc, db) = signed("active", T + 30 * DAY);
    db.exec("update drives set deleted_at = 1 where id = 'd_x'");
    let checked = ready(entitlement::check(&svc, "d_x", entitlement::day(T))).expect("the read");
    assert!(
        matches!(checked, entitlement::Checked::Verified(_)),
        "a column nobody signed deletes nothing"
    );
    let (svc, db) = signed("retired", T - 20 * DAY);
    db.exec("update drives set deleted_at = 5 where id = 'd_x'");
    let checked = ready(entitlement::check(&svc, "d_x", entitlement::day(T))).expect("the read");
    assert!(
        matches!(checked, entitlement::Checked::Gone),
        "a retired drive is gone"
    );
    let planted = stored(&db);
    let done = ready(entitlement::change(&svc, entitlement::day(T), "d_x", |f| {
        f.status = "active".into();
        true
    }))
    .expect("the write");
    assert!(
        matches!(done, azlin_proto::private::rows::DriveWrite::NoDrive),
        "{done:?}"
    );
    assert_eq!(
        stored(&db),
        planted,
        "nothing is written to a retired drive"
    );
}

// ---- X-DELTA-SCHEMA-MONEY2-1: the requirement is the server's own, not a row of the database it guards ------------

/// `d_x` from before the MACs (no MAC, version 0) and lapsed; the knob set by the signing run and then deleted by a
/// writer. A deployment that holds no requirement of its own believes the row again, as it always did (D-ARCH29-1: nothing
/// changes for one that never set the flag); a server that holds it outside the database refuses it - on the drive's own
/// route, on the credentials' refresh - and the tick holds its bucket and leaves the row exactly as the writer left it.
#[test]
fn x_delta_schema_money2_1_a_server_that_holds_the_requirement_refuses_the_row_a_writer_left_whatever_the_database_says(
) {
    let lapsed = T - 20 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", lapsed, T);
    ready(rowsig::set_config(
        &svc.db,
        &master(),
        rowsig::DRIVE_MAC_REQUIRED_KEY,
        "1",
        T,
    ))
    .expect("the knob");
    let r = info(&svc);
    assert_eq!(
        r.status,
        500,
        "the control, the knob in the database: {}",
        body_of(&r)
    );
    db.exec("delete from node_config where key = 'drive_mac_required'");
    let r = info(&svc);
    assert_eq!(r.status, 200, "no requirement of its own: {}", body_of(&r));
    // the requirement held outside the database
    svc.cfg.lock().unwrap().drive_mac_required = true;
    let planted = stored(&db);
    let r = info(&svc);
    assert_eq!(r.status, 500, "find_drive: {}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "internal");
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 500, "the refresh: {}", body_of(&r));
    assert!(body_of(&r).get("credentials").is_none());
    assert_eq!(
        stored(&db),
        planted,
        "no step is taken on a record nobody vouches for"
    );
    assert_eq!(bucket_state(&db).0, "0", "setup: not held yet");
    let done = ready(crate::drives::read_only_lapsed(&svc, T));
    assert!(done.is_err(), "the tick's failure");
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string())),
        "the tick holds its bucket"
    );
    assert_eq!(
        stored(&db),
        planted,
        "the row is left as the writer left it"
    );
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    assert!(out.end().is_err(), "and the sweep fails it");
}

/// A signed knob that says "not required" lowers nothing the server holds outside the database; the server's own reads
/// and writes refuse the row without a MAC as well, and a server that holds no requirement MACs it as a rollout does.
#[test]
fn x_delta_schema_money2_1_a_signed_off_knob_lowers_nothing_the_server_holds_and_its_own_writes_refuse_the_row_too(
) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * DAY, T);
    ready(rowsig::set_config(
        &svc.db,
        &master(),
        rowsig::DRIVE_MAC_REQUIRED_KEY,
        "0",
        T,
    ))
    .expect("the knob, signed off");
    let r = info(&svc);
    assert_eq!(r.status, 200, "the knob says no: {}", body_of(&r));
    svc.cfg.lock().unwrap().drive_mac_required = true;
    let r = info(&svc);
    assert_eq!(r.status, 500, "{}", body_of(&r));
    let read = ready(entitlement::read(&svc, "d_x", entitlement::day(T)));
    assert_eq!(read.err().map(|r| r.status), Some(500), "the checked read");
    let planted = stored(&db);
    let pay = |svc: &Service<Sqlite>| {
        ready(entitlement::change(svc, entitlement::day(T), "d_x", |f| {
            f.status = "read_only".into();
            true
        }))
    };
    let refused = pay(&svc);
    assert_eq!(refused.err().map(|r| r.status), Some(500), "the write");
    assert_eq!(stored(&db), planted, "nothing written over a forged record");
    svc.cfg.lock().unwrap().drive_mac_required = false;
    let written = pay(&svc).expect("no requirement of its own: the rollout MACs the row");
    assert!(
        matches!(
            written,
            azlin_proto::private::rows::DriveWrite::Written { .. }
        ),
        "{written:?}"
    );
    assert_eq!(trust(&db), DriveTrust::Signed, "MAC'd by that write");
}

/// The control of the requirement: a server that holds it serves, refreshes and ticks over the rows it MAC'd itself, and
/// its sweep finds nothing.
#[test]
fn x_delta_schema_money2_1_a_server_that_holds_the_requirement_serves_the_rows_it_macd_itself() {
    let (svc, db) = signed("active", T + 30 * DAY);
    svc.cfg.lock().unwrap().drive_mac_required = true;
    let r = info(&svc);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    assert!(out.end().is_ok(), "nothing to find");
    assert_eq!(bucket_state(&db).0, "0", "its bucket takes writes");
}

// ---- X-DELTA-MONEY11-1: a signed column a writer made UNREADABLE (planning/architecture.md section 2.4: the account plane's entitlements) -----

/// The writes that make a signed column of `d_x` unreadable, as someone who can write the control database plants them, and
/// whether the lock's select (`status in ('active', 'read_only') and period_until < cutoff`) finds the row of a drive past
/// its read-only time. The columns carry no CHECK - `sqlite3` on `schema/control.sql` stores each of them - and the row is
/// not forged: it does not parse, so its MAC cannot even be asked. A text period is found by no select on a period (`'x' <
/// cutoff` is false: SQLite sorts text above every number).
fn unreadable_plants() -> [(&'static str, &'static str, bool); 3] {
    [
        (
            "a size below zero",
            "update drives set quota_bytes = -1 where id = 'd_x'",
            true,
        ),
        (
            "a period that is text",
            "update drives set period_until = 'x' where id = 'd_x'",
            false,
        ),
        (
            "a version that is text",
            "update drives set version = 'z' where id = 'd_x'",
            true,
        ),
    ]
}

/// X-DELTA-MONEY11-1, the unpaid hold. Property (planning/architecture.md section 2.4, the account plane): a drive whose month
/// lapsed has its bucket held whatever someone who can write the control database did to its row. A signed lapsed drive whose
/// column a writer made UNREADABLE was held by nobody: `check` returned the read error, the sweep noted it and went on, the
/// bucket stayed writable and the drive's keys went on writing - free storage by one UPDATE, the plants of X-DELTA-SCHEMA-MONEY2-2
/// through a different door. The tick holds the bucket now, once, leaves the row as it is and fails.
#[test]
fn x_delta_money11_1_a_signed_column_a_writer_made_unreadable_does_not_hide_a_lapsed_drive_from_the_unpaid_hold(
) {
    for (what, plant, _) in unreadable_plants() {
        let (svc, db) = signed("active", T - 20 * DAY);
        db.exec(plant);
        let planted = stored(&db);
        assert_eq!(
            bucket_state(&db).0,
            "0",
            "{what}: setup: the bucket takes writes"
        );
        let done = ready(crate::drives::read_only_lapsed(&svc, T));
        assert!(
            done.is_err(),
            "{what}: the tick's failure, the one the watcher counts"
        );
        assert_eq!(
            bucket_state(&db),
            ("1".to_string(), Some("unpaid".to_string())),
            "{what}: the bucket takes the unpaid hold"
        );
        assert_eq!(
            stored(&db),
            planted,
            "{what}: the row is left as the writer left it: MAC'd again it would be genuine"
        );
        assert_eq!(
            db.count("from lockdown_log where drive = 'd_x'"),
            0,
            "{what}: no step of the policy is logged on a record nobody vouches for"
        );
        // the next tick finds the hold there: the bucket is not signed again every five minutes
        let once = bucket_version(&db);
        let done = ready(crate::drives::read_only_lapsed(&svc, T + 300));
        assert!(done.is_err(), "{what}: still a failure the watcher counts");
        assert_eq!(
            bucket_version(&db),
            once,
            "{what}: a bucket held already is not written again"
        );
    }
}

/// X-DELTA-MONEY11-1, the lock and the whole tick (property as above): a drive past its read-only time whose column a writer
/// made unreadable is held and never locked on a record nobody vouches for. `lock_lapsed` met the read error of the rows its
/// select finds and returned it with no hold; a text period is no candidate of that select, and the tick's sweep, which reads
/// every row, is what finds it - run as the Worker's cron runs it, the failure is an event of the tick.
#[test]
fn x_delta_money11_1_a_signed_column_a_writer_made_unreadable_does_not_hide_a_drive_past_its_read_only_time_from_the_tick(
) {
    for (what, plant, selected) in unreadable_plants() {
        let (svc, db) = signed("read_only", T - 105 * DAY);
        db.exec(plant);
        let planted = stored(&db);
        let locked = ready(crate::archive::lock_lapsed(&svc, T));
        assert_eq!(
            locked.is_err(),
            selected,
            "{what}: the lock's select finds the row, and the lock fails on it, only when {selected}"
        );
        assert_eq!(
            bucket_state(&db).0,
            if selected { "1" } else { "0" },
            "{what}: the lock holds the bucket of a row it finds and cannot believe"
        );
        // the tick as the cron runs it: the sweep beside the hold finds every row the selects cannot
        ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
        assert_eq!(
            bucket_state(&db),
            ("1".to_string(), Some("unpaid".to_string())),
            "{what}: the bucket takes the unpaid hold"
        );
        assert_eq!(
            stored(&db),
            planted,
            "{what}: the row is left as the writer left it, not locked"
        );
        assert_eq!(
            db.count("from drive_archives"),
            0,
            "{what}: nothing locked, nothing listed"
        );
        assert!(
            db.count("from node_events where node_id = 0 and kind = 'token_tick' and message like 'read-only:%'") >= 1,
            "{what}: the tick's failure is an event the watcher counts"
        );
    }
}

/// X-DELTA-MONEY11-1, the sweep (property as above): every row of the tick's slice that does not read is the tick's failure
/// and takes the unpaid hold its id names, a paid drive's too - as a row whose MAC does not verify does: nothing of a row nobody
/// vouches for says that it is paid. The row itself is left exactly as it is.
#[test]
fn x_delta_money11_1_the_sweep_holds_the_bucket_of_every_row_that_does_not_read() {
    for (what, plant, _) in unreadable_plants() {
        for (state, period) in [("paid", T + 30 * DAY), ("lapsed", T - 20 * DAY)] {
            let (svc, db) = signed("active", period);
            db.exec(plant);
            let planted = stored(&db);
            let mut out = crate::drives::Sweep::default();
            ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("the read ran");
            assert!(out.end().is_err(), "{what}, {state}: the tick's failure");
            assert_eq!(
                bucket_state(&db),
                ("1".to_string(), Some("unpaid".to_string())),
                "{what}, {state}: the bucket takes the unpaid hold"
            );
            assert_eq!(
                stored(&db),
                planted,
                "{what}, {state}: the row is left as it is"
            );
        }
    }
}

/// X-DELTA-MONEY11-1, every other reader and writer (property as above): a row that does not read is the row of a drive nobody
/// vouches for. The typed read says so (neither no such drive nor a read that did not run); `check` answers it as a forged
/// row; `standing` keeps the hold; `paid_or_in_grace` is false; `read` and `change` refuse it as a record that is inconsistent
/// (500) - not as a database that did not answer (503, try again) - and write nothing; the drive's own route serves nobody;
/// a locked drive is not reopened on it.
#[test]
fn x_delta_money11_1_a_row_that_does_not_read_takes_every_arm_of_a_row_that_does_not_verify() {
    let held = [master()];
    let macs = || rowsig::DriveMacs::new(&held, false);
    let at = entitlement::day(T);
    // the controls: a row that reads, and no row at all
    let (svc, _db) = signed("read_only", T - 20 * DAY);
    let reading = ready(azlin_proto::private::rows::read_drive(
        &svc.db,
        &svc.db,
        macs(),
        "d_x",
    ))
    .expect("the read ran");
    assert!(
        matches!(reading, rowsig::DriveReading::Read(_)),
        "{reading:?}"
    );
    let reading = ready(azlin_proto::private::rows::read_drive(
        &svc.db,
        &svc.db,
        macs(),
        "d_nobody",
    ))
    .expect("the read ran");
    assert_eq!(reading, rowsig::DriveReading::Absent);
    for (what, plant, _) in unreadable_plants() {
        let (svc, db) = signed("read_only", T - 20 * DAY);
        db.exec(plant);
        let planted = stored(&db);
        let reading = ready(azlin_proto::private::rows::read_drive(
            &svc.db,
            &svc.db,
            macs(),
            "d_x",
        ))
        .expect("the read ran");
        assert!(
            matches!(reading, rowsig::DriveReading::Unreadable(_)),
            "{what}: {reading:?}"
        );
        assert!(
            matches!(
                ready(entitlement::check(&svc, "d_x", at)),
                Ok(entitlement::Checked::Unverified(DriveTrust::Forged))
            ),
            "{what}: check"
        );
        let standing = ready(entitlement::standing(&svc, "d_x", at)).expect("standing");
        assert!(
            standing.unpaid && standing.unchanged.is_none(),
            "{what}: the hold stays, and there is no record to hold the drive to"
        );
        assert!(
            !ready(super::paid_or_in_grace(&svc, "d_x", T)).expect("read"),
            "{what}: not paid"
        );
        let read = ready(entitlement::read(&svc, "d_x", at));
        assert_eq!(
            read.err().map(|r| r.status),
            Some(500),
            "{what}: the checked read refuses it as inconsistent"
        );
        let pay = ready(entitlement::change(&svc, at, "d_x", |f| {
            f.status = "active".into();
            true
        }));
        assert_eq!(
            pay.err().map(|r| r.status),
            Some(500),
            "{what}: a write is refused as a record that is inconsistent, not as a database that did not answer"
        );
        assert_eq!(stored(&db), planted, "{what}: nothing written over it");
        let r = info(&svc);
        assert_eq!(
            r.status,
            500,
            "{what}: the drive's own route: {}",
            body_of(&r)
        );
        // a locked drive is not reopened on it
        let (svc, db) = signed("archived", T - 105 * DAY);
        db.exec(plant);
        let planted = stored(&db);
        let reopening = crate::archive::Reopen {
            drive: "d_x",
            bucket: "d-x",
            period_until: T - 105 * DAY,
            pay_through: T - 90 * DAY,
            locked_at: T - 90 * DAY,
            live: false,
        };
        let opened = ready(crate::archive::reopen(
            &svc.db,
            &svc.db,
            &master(),
            macs(),
            &reopening,
            "policy",
            T,
        ));
        let why = opened.expect_err("a record that does not read is not opened on");
        assert!(
            why.to_string().contains("does not read") && why.to_string().contains("not opened"),
            "{what}: {why}"
        );
        assert_eq!(
            stored(&db),
            planted,
            "{what}: the locked drive stays as it is"
        );
    }
}

// ---- X-DELTA-MONEY11-3: the ban's lock does not ask the unsigned `deleted_at` -------------------------------------------

/// X-DELTA-MONEY11-3. Property (planning/architecture.md section 2.4, the account plane): a drive banned for good takes the
/// end of its grace - its bucket marked deleted, every credential cut, a line in its log - whatever an unsigned column of its
/// row says. `lock_bans` hid a banned drive from the tick by `d.deleted_at is null`, a column a writer plants (X-DELTA-SCHEMA-MONEY2-2
/// took the same filter out of the other ticks); a retired pool drive has no ban, so the filter protected nothing. The ban's own
/// MAC is what says the ban is the token server's.
#[test]
fn x_delta_money11_3_a_banned_drive_a_writer_marked_deleted_is_still_locked_at_the_end_of_its_grace(
) {
    let until = T - 60;
    let (svc, db) = signed("active", T + 30 * DAY);
    let mac = rowsig::row_mac(&master(), &rowsig::ban_msg("d_x", "spam", until));
    db.exec(&format!(
        "update drives set ban_reason = 'spam', ban_until = {until}, ban_mac = '{mac}', deleted_at = 1 where id = 'd_x'"
    ));
    ready(crate::ban::lock_bans(&svc, T)).expect("the tick");
    assert_eq!(
        one(&db, "select deleted_at from buckets where name = 'd-x'"),
        Some(until.to_string()),
        "the bucket is marked deleted at the grace's end"
    );
    assert_eq!(db.count("from revocations"), 1, "every credential is cut");
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x' and action = 'ban_locked'"),
        1,
        "and the drive's log says so"
    );
}

// ---- X-DELTA-MONEY11-2: the one state in which the requirement protects nothing is said ---------------------------------

/// X-DELTA-MONEY11-2, the sweep's note. Property (planning/architecture.md section 2.4, the account plane: entitlements): the
/// operator is told when the requirement protects nothing. The database's knob says rows must carry a MAC (the signing run set
/// it) and this server does not hold the requirement itself - whoever writes the database deletes the knob's row and a row
/// without a MAC is believed again. The sweep says so, with a line that names the flag, once a tick.
#[test]
fn x_delta_money11_2_the_sweep_says_when_the_knob_requires_macs_and_the_server_does_not() {
    let (svc, _db) = signed("active", T + 30 * DAY);
    ready(rowsig::set_config(
        &svc.db,
        &master(),
        rowsig::DRIVE_MAC_REQUIRED_KEY,
        "1",
        T,
    ))
    .expect("the knob");
    assert!(!svc.drive_mac_required(), "setup: the server's flag is off");
    let logs = crate::tests::captured_logs();
    let before = logs.lock().unwrap_or_else(|p| p.into_inner()).len();
    let mut out = crate::drives::Sweep::default();
    ready(entitlement::sweep(&svc, entitlement::day(T), &mut out)).expect("read");
    let said = logs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .skip(before)
        .filter(|l| l.contains("does not hold the requirement itself"))
        .count();
    assert!(
        said >= 1,
        "the sweep says that the knob requires MACs and the server's own flag does not"
    );
}
