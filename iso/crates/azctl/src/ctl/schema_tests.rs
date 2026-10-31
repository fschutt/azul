//! M51: the schema's version, pinned to control.sql, and what a connect does with a database of
//! another one: the stand-in for Turso (`azctl local-db`) serves the databases over Hrana as Turso
//! does.

use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;
use crate::ctx::{self, Io};

/// The pin of control.sql (ARCH27 RF12, C45): computed here, written here under `UPDATE_PINS=1`
/// (iso/docs/TESTING.md "Pins"), never by hand or by a replica of [`schema_hash`]. A changed
/// control.sql is repinned only at a higher [`VERSION`] than the pin's, or a later [`EPOCH`] (a
/// squash: [`repin`]).
#[test]
fn rf12_pin_control_sql_schema_hash() {
    // UPDATE_PINS where CI runs fails here, whether or not the pin holds
    azlin_proto::pins::updating();
    let now = schema_hash(SCHEMA_SQL);
    match repin(SCHEMA_SHA256_AT, SCHEMA_SHA256, (EPOCH, VERSION), &now) {
        Ok(None) => {}
        Ok(Some(((epoch, version), hash))) => {
            let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ctl/schema.rs");
            azlin_proto::pins::rust_const(&file, "SCHEMA_SHA256", &format!("{hash:?}"));
            azlin_proto::pins::rust_const(
                &file,
                "SCHEMA_SHA256_AT",
                &format!("({epoch}, {version})"),
            );
        }
        Err(why) => panic!("{why}"),
    }
}

/// C45: the pin follows a control.sql change only with its version bump. The same version with
/// another hash refuses (and says what to do), a higher one repins to it, a lower one refuses.
/// The owner's squash (control.sql the one schema at version 1 again) is a later epoch: one
/// `UPDATE_PINS=1` run pins version 1 of it; an epoch never goes back.
#[test]
fn rf12_c45_a_changed_control_sql_is_repinned_only_with_a_version_bump() {
    assert_eq!(repin((0, 7), "aa", (0, 7), "aa"), Ok(None), "the pin holds");
    let err = repin((0, 7), "aa", (0, 7), "bb").unwrap_err();
    assert!(
        err.contains("bump VERSION to 8")
            && err.contains("schema/migrations/008.sql")
            && err.contains("UPDATE_PINS=1"),
        "{err}"
    );
    assert_eq!(
        repin((0, 7), "aa", (0, 8), "bb"),
        Ok(Some(((0, 8), "bb".to_string()))),
        "bumped: the new pin"
    );
    assert_eq!(
        repin((0, 7), "aa", (0, 8), "aa"),
        Ok(Some(((0, 8), "aa".to_string()))),
        "a version without a statement change moves the pin's version"
    );
    assert!(repin((0, 7), "aa", (0, 6), "aa").is_err(), "never down");
    assert_eq!(
        repin((0, 7), "aa", (1, 1), "cc"),
        Ok(Some(((1, 1), "cc".to_string()))),
        "the squash: epoch 1, version 1, one regeneration"
    );
    assert!(
        repin((1, 1), "cc", (0, 9), "dd").is_err(),
        "an epoch never goes back"
    );
    let err = repin((1, 1), "cc", (1, 1), "dd").unwrap_err();
    assert!(
        err.contains("bump VERSION to 2") && err.contains("002.sql"),
        "after the squash a change is version 2 with its step: {err}"
    );
    // the pin is written where the test reads it: the rewrite keeps everything else of the file
    let src = include_str!("schema.rs");
    let hash = format!("{:?}", "0".repeat(64));
    let new = azlin_proto::pins::with_const(src, "SCHEMA_SHA256", &hash).unwrap();
    assert_eq!(
        azlin_proto::pins::const_value(&new, "SCHEMA_SHA256"),
        Some(hash.as_str())
    );
    let at = format!("({}, {})", SCHEMA_SHA256_AT.0, SCHEMA_SHA256_AT.1);
    assert_eq!(
        azlin_proto::pins::const_value(&new, "SCHEMA_SHA256_AT"),
        Some(at.as_str()),
        "SCHEMA_SHA256_AT is a const of its own, written as the test writes it"
    );
    assert_eq!(new.len(), src.len(), "only the value changed");
}

/// Every file in schema/migrations is a step of [`STEPS`] with its number, and every step is a
/// file there: a migration written and not listed never ran. They are the versions after
/// [`FIRST`] (none right after a squash).
#[test]
fn rf12_every_migration_file_is_a_step_and_every_step_a_file() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/migrations");
    // right after a squash git keeps no empty schema/migrations
    let names: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect(),
        Err(_) => Vec::new(),
    };
    let mut files: Vec<(i64, String)> = names
        .into_iter()
        .filter(|n| n.ends_with(".sql"))
        .map(|n| {
            let v: i64 = n
                .trim_end_matches(".sql")
                .parse()
                .unwrap_or_else(|_| panic!("schema/migrations/{n} is not <version>.sql"));
            assert_eq!(n, format!("{v:03}.sql"), "three digits");
            (v, std::fs::read_to_string(dir.join(&n)).unwrap())
        })
        .collect();
    files.sort();
    assert_eq!(
        files.len() as i64,
        VERSION - FIRST,
        "{}: a file for each version after {FIRST}",
        dir.display()
    );
    let steps: Vec<(i64, String)> = STEPS.iter().map(|(v, s)| (*v, s.to_string())).collect();
    assert_eq!(
        files.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        steps.iter().map(|(v, _)| *v).collect::<Vec<_>>(),
        "the files and the STEPS lines"
    );
    assert_eq!(files, steps, "each step is its file");
    assert_eq!(
        files.last().map(|(v, _)| *v).unwrap_or(FIRST),
        VERSION,
        "the newest step is VERSION's"
    );
}

#[test]
fn the_schema_hash_leaves_out_line_ends_and_comments() {
    assert_eq!(
        schema_hash("create table t (x);\r\ncreate table u (y);\n"),
        schema_hash("create table t (x);\ncreate table u (y);\n"),
        "a checkout's line ends do not count"
    );
    assert_eq!(
        schema_hash("create table t (x);   -- what x is\n"),
        schema_hash("create table t (x);\n"),
        "nor a comment"
    );
    assert_ne!(
        schema_hash("create table t (x);\n"),
        schema_hash("create table t (x, y);\n")
    );
}

#[test]
fn every_version_has_its_migration_step() {
    let steps = steps_after(FIRST, STEPS, VERSION).expect("a step for every version");
    assert_eq!(steps.len() as i64, VERSION - FIRST);
    let err = steps_after(0, &[], 1).unwrap_err();
    assert!(
        err.contains("001.sql") && err.contains("nothing was changed"),
        "{err}"
    );
    assert!(steps_after(VERSION, STEPS, VERSION).unwrap().is_empty());
}

#[test]
fn the_verdict_goes_on_refuses_or_brings_an_older_database_up() {
    let at = |epoch, version| Found::At { epoch, version };
    assert_eq!(verdict(Found::Empty, (0, 3)), Verdict::Go);
    assert_eq!(verdict(at(0, 3), (0, 3)), Verdict::Go);
    assert_eq!(verdict(at(0, 0), (0, 3)), Verdict::Older(0));
    assert_eq!(verdict(at(0, 2), (0, 3)), Verdict::Older(2));
    assert_eq!(
        verdict(at(0, 4), (0, 3)),
        Verdict::Newer {
            epoch: 0,
            version: 4
        }
    );
}

/// The owner's squash (2026-11-01): after it control.sql is version 1 of epoch 1, and a database
/// of epoch 0 - the local stack's at version 7 or more - is no newer one to refuse: it was made
/// before the squash, which no migration crosses. A later epoch is newer at any version.
#[test]
fn rf12_squash_a_database_of_an_earlier_epoch_is_from_before_the_squash() {
    let at = |epoch, version| Found::At { epoch, version };
    assert_eq!(
        verdict(at(0, 7), (1, 1)),
        Verdict::BeforeSquash {
            epoch: 0,
            version: 7
        },
        "version 7 of epoch 0 is older than version 1 of epoch 1"
    );
    assert_eq!(verdict(at(1, 1), (1, 1)), Verdict::Go);
    assert_eq!(verdict(at(1, 1), (1, 2)), Verdict::Older(1));
    assert_eq!(
        verdict(at(2, 1), (1, 5)),
        Verdict::Newer {
            epoch: 2,
            version: 1
        }
    );
}

/// A writer the test reads back.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `f` with a stand-in database served on a port, as `env`, the local stack's state in `state`.
pub(crate) fn with_db<F, Fut>(state: &Path, env: &str, f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_db_vars(state, env, &[], f)
}

/// [`with_db`] with more variables of the run (`AZLIN_SECRET_<NAME>` stands in for a keychain
/// entry).
pub(crate) fn with_db_vars<F, Fut>(state: &Path, env: &str, vars: &[(&str, String)], f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_served_db(state, env, vars, None, f)
}

/// [`with_db_vars`] with a stand-in that checks tokens as the local stack's does
/// (`--auth-jwt-key-file`): signed by `seed`'s key, held to the tables a token names (C04). The
/// `Ctl` has a token of the seed without limits, as `azctl` mints its own.
pub(crate) fn with_checked_db_vars<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    seed: &azlin_proto::keys::Seed,
    f: F,
) where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_served_db(state, env, vars, Some(seed), f)
}

fn with_served_db<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    seed: Option<&azlin_proto::keys::Seed>,
    f: F,
) where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    // the run's own configuration (no local settings name another state folder) and keychain
    let mut io = Io::new(Sink::default(), Sink::default())
        .with_var("AZLIN_CONFIG_DIR", state.join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", state);
    for (k, v) in vars {
        io = io.with_var(*k, v.clone());
    }
    let (_run, _entered) = ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let key = seed.map(|s| s.identity().verifying_key());
        let token = seed.map(|s| {
            super::super::control::mint_jwt(s, "rw", azinit::util::now() + 3600, Some("ctl"))
                .unwrap()
        });
        let db = Arc::new(crate::localdb::Standin::open(None, key).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        f(Ctl::with_token(
            &format!("libsql://{addr}?tls=0"),
            token,
            env,
        ))
        .await;
    });
}

/// The drive the tests' recovery keys and archive rows belong to.
const D1: &str = "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) values('d1', 'd-1', 1, 'personal', 1, 1)";

/// A database as a build from before versions left it: control.sql's tables, no schema_meta, a
/// recovery key held twice (no unique index yet), and the nodes' old `target` column.
async fn old_database(ctl: &Ctl) {
    ctl.client.apply_schema(SCHEMA_SQL).await.unwrap();
    for sql in [
        "drop table schema_meta",
        "drop index recovery_keys_drive_pubkey",
        // the keys' drive: the stand-in's SQLite holds the foreign keys, as Turso does
        D1,
        "insert into recovery_keys(id, drive, pubkey, label, created_at) values('rk_a', 'd1', 'PK', '', 1)",
        "insert into recovery_keys(id, drive, pubkey, label, created_at) values('rk_b', 'd1', 'PK', '', 2)",
        "alter table nodes add column target text",
        "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'B', 1)",
        "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at, target) values(1, 0, 'n1', 's', 'b', 'a:1', 'http://n1', 1, 'storage-x86-v1')",
    ] {
        ctl.client.execute(sql, vec![]).await.unwrap();
    }
}

async fn version(ctl: &Ctl) -> i64 {
    match found(ctl).await.unwrap() {
        Found::At { version, .. } => version,
        Found::Empty => -1,
    }
}

#[test]
fn an_older_trial_database_is_migrated_and_keeps_its_rows_and_old_columns() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        old_database(&ctl).await;
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: 0,
                version: 0
            }
        );
        let done = gate(&ctl).await.unwrap();
        assert_eq!(done, Gated::Migrated { from: 0 });
        assert_eq!(version(&ctl).await, VERSION);
        let keys = ctl
            .client
            .query("select id from recovery_keys order by id", vec![])
            .await
            .unwrap();
        let ids: Vec<String> = keys.iter().map(|r| r.str("id")).collect();
        assert_eq!(ids, vec!["rk_a"], "the oldest of the twice-held key stays");
        let n = ctl
            .client
            .query(
                "select target, profile from nodes where name = 'n1'",
                vec![],
            )
            .await
            .unwrap();
        let row = n.iter().next().expect("the node row stays");
        assert_eq!(row.str("profile"), "storage-x86-v1", "copied in its place");
        assert_eq!(
            row.str("target"),
            "storage-x86-v1",
            "the old column stays (rollback)"
        );
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready, "once is enough");
    });
}

/// `drive_archives` as schema version 3 made it: `keep_until` NOT NULL (ten years after the lock).
const V3_DRIVE_ARCHIVES: &str = "create table drive_archives (drive text not null references drives(id), bucket text not null, locked_at integer not null, period_until integer, state text not null default 'locked', keep_until integer not null, disk_label text, disk_path text, exported_at integer, exported_by text, objects integer, bytes integer, manifest_blake3 text, verified_at integer, released_at integer, mac text, proof_at integer, proof_key text, restore_requested_at integer, restored_at integer, restored_by text, primary key (drive, locked_at))";

/// Schema version 4: the cold archive promises no date (the owner, 2026-10-29), so the token
/// server writes an index row without `keep_until`. A version 3 database, whose column is NOT
/// NULL, is brought up with its archive rows kept and takes such a row afterwards.
#[test]
fn a_version_3_database_keeps_its_archive_rows_and_takes_one_without_a_date() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "drop table drive_archives",
            V3_DRIVE_ARCHIVES,
            D1,
            "insert into drive_archives(drive, bucket, locked_at, period_until, state, keep_until, disk_label, objects) values('d1', 'd-1', 100, 10, 'locked', 999, 'AZ-COLD-07', 3)",
            "update schema_meta set version = 3",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 3 });
        assert_eq!(version(&ctl).await, VERSION);
        let rows = ctl
            .client
            .query(
                "select state, keep_until, disk_label, objects from drive_archives where drive = 'd1'",
                vec![],
            )
            .await
            .unwrap();
        let row = rows.iter().next().expect("the archive row stays");
        assert_eq!(row.str("state"), "locked");
        assert_eq!(row.str("disk_label"), "AZ-COLD-07");
        assert_eq!(row.opt_i64("objects"), Some(3));
        assert_eq!(row.opt_i64("keep_until"), None, "no date any more");
        ctl.client
            .execute(
                "insert into drive_archives(drive, bucket, locked_at, period_until, state) values('d1', 'd-1', 200, 20, 'locked')",
                vec![],
            )
            .await
            .expect("an index row without a date");
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready, "once is enough");
    });
}

/// Every column of `drive_archives` of `d1`'s row at `locked_at`, by name, as text.
async fn archive_row(ctl: &Ctl, locked_at: i64) -> Vec<(String, Option<String>)> {
    let cols = [
        "drive",
        "bucket",
        "locked_at",
        "period_until",
        "state",
        "disk_label",
        "disk_path",
        "exported_at",
        "exported_by",
        "objects",
        "bytes",
        "manifest_blake3",
        "verified_at",
        "released_at",
        "mac",
        "proof_at",
        "proof_key",
        "restore_requested_at",
        "restored_at",
        "restored_by",
    ];
    let rows = ctl
        .client
        .query(
            &format!(
                "select {} from drive_archives where drive = 'd1' and locked_at = ?",
                cols.join(", ")
            ),
            azlin_proto::args![locked_at],
        )
        .await
        .unwrap();
    let row = rows.first().expect("the archive row");
    cols.iter()
        .map(|c| (c.to_string(), row.opt_str(c)))
        .collect()
}

/// TESTREVIEW27 (schema_tests.rs:189): migration 004 rebuilds `drive_archives` by naming its 21
/// columns: every one of a full row comes through as it was (`keep_until` alone becomes null),
/// so a dropped or swapped `mac`, `manifest_blake3`, `verified_at` or `released_at` - what
/// release-live trusts - fails here.
#[test]
fn migration_004_keeps_every_archive_column() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "drop table drive_archives",
            V3_DRIVE_ARCHIVES,
            D1,
            "insert into drive_archives(drive, bucket, locked_at, period_until, state, keep_until, disk_label, disk_path, exported_at, exported_by, objects, bytes, manifest_blake3, verified_at, released_at, mac, proof_at, proof_key, restore_requested_at, restored_at, restored_by) values('d1', 'd-1', 100, 10, 'restore_pending', 999, 'AZ-COLD-07', '/Volumes/AZ/d1', 110, 'op', 3, 4096, 'b3hash', 120, 130, 'g0:mac', 140, 'recovery_key:rk_1', 150, 160, 'op2')",
            "update schema_meta set version = 3",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        let before = archive_row(&ctl, 100).await;
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 3 });
        let after = archive_row(&ctl, 100).await;
        assert_eq!(after, before, "every column as it was");
        let keep = ctl
            .client
            .query(
                "select keep_until from drive_archives where drive = 'd1'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(keep.first().unwrap().opt_i64("keep_until"), None);
    });
}

/// TESTREVIEW27 (schema_tests.rs:148): `migrate` says a failure leaves the version and the next
/// connect runs the steps again - so every step, run a second time over its own result, comes to
/// the same database: the rows stay, nothing is doubled, and the version is recorded once.
#[test]
fn every_migration_step_runs_twice_with_the_same_result() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "drop table drive_archives",
            V3_DRIVE_ARCHIVES,
            D1,
            "insert into drive_archives(drive, bucket, locked_at, period_until, state, keep_until, disk_label, objects) values('d1', 'd-1', 100, 10, 'locked', 999, 'AZ-COLD-07', 3)",
            "update schema_meta set version = 0",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 0 });
        let once = archive_row(&ctl, 100).await;
        // the crash before the version was recorded: every step again
        ctl.client
            .execute("update schema_meta set version = 0", vec![])
            .await
            .unwrap();
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 0 });
        assert_eq!(archive_row(&ctl, 100).await, once, "the same row");
        let rows = ctl
            .client
            .query("select count(*) as n from drive_archives", vec![])
            .await
            .unwrap();
        assert_eq!(rows.first().unwrap().i64("n"), 1, "nothing doubled");
        assert_eq!(version(&ctl).await, VERSION);
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready);
    });
}

/// The ids of `sql`'s rows (`select id ...`), in order.
async fn ids(ctl: &Ctl, sql: &str) -> Vec<i64> {
    ctl.client
        .query(sql, vec![])
        .await
        .unwrap()
        .iter()
        .map(|r| r.i64("id"))
        .collect()
}

/// K2-17 / TURSO27's `payment_events_once`: a version 6 database may hold a provider's event
/// twice (two deliveries at once), and the unique index could not be made over it, so `schema
/// apply` failed. Migration 007 keeps the earliest row of each event (the lowest id, none booked
/// here) with its fx row; another kind, another checkout and the events without a provider
/// reference all stay.
#[test]
fn k2_17_a_version_6_database_holding_an_event_twice_keeps_the_earliest_and_gets_the_index() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "drop index payment_events_once",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(1, 100, 'c1', 'paid', 500, 'pi_1')",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(2, 101, 'c1', 'paid', 500, 'pi_1')",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(3, 102, 'c1', 'paid', 500, 'pi_1')",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(4, 103, 'c1', 'refund', 200, 'pi_1')",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(5, 104, 'c2', 'paid', 700, 'pi_1')",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(6, 105, 'c1', 'declined', 0, null)",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(7, 106, 'c1', 'declined', 0, null)",
            "insert into payment_fx(event_id, currency, charged_cents, eur_cents) values(1, 'PLN', 2100, 500)",
            "insert into payment_fx(event_id, currency, charged_cents, eur_cents) values(2, 'PLN', 2100, 500)",
            "update schema_meta set version = 6",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        assert_eq!(
            gate(&ctl).await.unwrap(),
            Gated::Migrated { from: 6 },
            "the duplicate no longer stops the apply"
        );
        assert_eq!(version(&ctl).await, VERSION);
        assert_eq!(
            ids(&ctl, "select id from payment_events order by id").await,
            vec![1, 4, 5, 6, 7],
            "the earliest copy stays; another kind or checkout and the events without a reference are no copies"
        );
        assert_eq!(
            ids(
                &ctl,
                "select event_id as id from payment_fx order by event_id"
            )
            .await,
            vec![1],
            "a dropped copy's fx row goes with it, the kept one's stays"
        );
        let again = ctl
            .client
            .execute(
                "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values(107, 'c1', 'paid', 500, 'pi_1')",
                vec![],
            )
            .await;
        assert!(again.is_err(), "the index holds now: {again:?}");
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready, "once is enough");
    });
}

/// A tax journal booking of event `event` of `checkout` at `seq` (a sale, every column it needs).
fn booking(seq: i64, checkout: &str, event: i64) -> String {
    format!(
        "insert into tax_journal(seq, day, kind, checkout_id, event_id, country, scheme, rate_permille, gross_cents, net_cents, vat_cents, month, quarter, evidence, rule, service, prev_hash, hash, booked_day) values({seq}, 20390, 'sale', '{checkout}', {event}, 'DE', 'domestic', 190, 500, 420, 80, '2025-10', '2025-Q4', 'declared', 'r', 's', '', 'h{seq}', 20390)"
    )
}

/// TESTREVIEW (report 3) on migration 007: what the books hold after the dedupe. The journal
/// books every event it has not booked yet and never deletes a booking (append-only):
/// - it booked a later copy only (c3: 9 of 8 and 9): that copy stays, the unbooked earlier one
///   goes, so the next journal run books nothing again;
/// - it booked two copies (c1: 1 and 2 of 1, 2, 3): the earliest booked stays, both bookings
///   stay, and the dropped copy's booking is the one the step's query finds for a correction.
#[test]
fn k2_17_the_copy_the_tax_journal_booked_stays_and_its_bookings_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let mut sqls: Vec<String> = vec!["drop index payment_events_once".to_string()];
        for (id, checkout) in [(1, "c1"), (2, "c1"), (3, "c1"), (8, "c3"), (9, "c3")] {
            sqls.push(format!(
                "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values({id}, {}, '{checkout}', 'paid', 500, 'pi_{checkout}')",
                100 + id
            ));
        }
        for event in [1, 2, 8, 9] {
            sqls.push(format!("insert into payment_fx(event_id, currency, charged_cents, eur_cents) values({event}, 'PLN', 2100, 500)"));
        }
        sqls.push(booking(1, "c1", 1));
        sqls.push(booking(2, "c1", 2));
        sqls.push(booking(3, "c3", 9));
        sqls.push("update schema_meta set version = 6".to_string());
        for sql in &sqls {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 6 });
        assert_eq!(
            ids(&ctl, "select id from payment_events order by id").await,
            vec![1, 9],
            "c1: the earliest booked copy; c3: the booked later copy, not the unbooked earlier one"
        );
        assert_eq!(
            ids(
                &ctl,
                "select event_id as id from payment_fx order by event_id"
            )
            .await,
            vec![1, 9],
            "each kept copy keeps its fx row"
        );
        assert_eq!(
            ids(&ctl, "select seq as id from tax_journal order by seq").await,
            vec![1, 2, 3],
            "no booking is deleted (the journal is append-only)"
        );
        let unbooked = ctl
            .client
            .query(
                "select count(*) as n from payment_events p where p.kind = 'paid' and not exists (select 1 from tax_journal tj where tj.event_id = p.id)",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            unbooked.first().unwrap().i64("n"),
            0,
            "no kept sale waits to be booked a second time"
        );
        assert_eq!(
            ids(
                &ctl,
                "select seq as id from tax_journal where event_id is not null and event_id not in (select id from payment_events)"
            )
            .await,
            vec![2],
            "the booking of the dropped copy is the one the step's query names for its correction"
        );
    });
}

#[test]
fn a_newer_database_is_refused_before_anything_is_read_or_written() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "live", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.client
            .execute(
                "update schema_meta set version = ?",
                azlin_proto::args![VERSION + 1],
            )
            .await
            .unwrap();
        let err = gate(&ctl).await.unwrap_err();
        let t = super::super::out::classify(&err);
        assert_eq!(t.kind, super::super::out::REFUSED);
        assert_eq!(t.peer, Some(super::super::out::Peer::ControlDb));
        let msg = format!("{err:#}");
        assert!(msg.contains("newer") && msg.contains("update"), "{msg}");
        assert_eq!(version(&ctl).await, VERSION + 1, "left as it is");
    });
}

#[test]
fn an_older_local_database_is_rebuilt_and_the_old_one_kept_beside_the_state() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "dev", |ctl| async move {
        old_database(&ctl).await;
        let Gated::Rebuilt { from, kept } = gate(&ctl).await.unwrap() else {
            panic!("an older local database is rebuilt")
        };
        assert_eq!(from, 0);
        assert_eq!(kept.file_name().unwrap(), "data.sqlite.old-0");
        assert!(kept.exists(), "the old database is kept");
        let old = rusqlite::Connection::open(&kept).unwrap();
        let n: i64 = old
            .query_row("select count(*) from recovery_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2, "the copy is the old database as it was");
        assert_eq!(version(&ctl).await, VERSION);
        let rows = ctl
            .client
            .query("select count(*) as n from nodes", vec![])
            .await
            .unwrap();
        assert_eq!(rows.iter().next().unwrap().i64("n"), 0, "made anew");
        // a second rebuild from the same version keeps the first copy
        let state = kept.parent().unwrap();
        assert_ne!(kept_path(state, 0, 7), kept);
    });
}

#[test]
fn a_trial_database_without_tables_is_not_set_up_until_schema_apply_sets_it_up() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        assert_eq!(found(&ctl).await.unwrap(), Found::Empty);
        let err = gate(&ctl).await.unwrap_err();
        let t = super::super::out::classify(&err);
        assert_eq!(t.kind, super::super::out::NOT_CONFIGURED);
        assert_eq!(t.peer, Some(super::super::out::Peer::ControlDb));
        assert!(format!("{err:#}").contains("schema apply"), "{err:#}");
        assert_eq!(
            gate_for_apply(&ctl).await.unwrap(),
            Gated::Ready,
            "schema apply sets it up"
        );
        ctl.apply_schema().await.unwrap();
        assert_eq!(version(&ctl).await, VERSION, "schema apply records it");
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready);
    });
}

#[test]
fn a_local_database_without_tables_is_set_up_from_control_sql() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "dev", |ctl| async move {
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready);
        assert_eq!(version(&ctl).await, VERSION);
        let rows = ctl
            .client
            .query("select count(*) as n from map_keys", vec![])
            .await
            .expect("every table of control.sql is there");
        assert_eq!(rows.first().unwrap().i64("n"), 0);
    });
}

/// The squash's path, before there is one: a build of a later epoch meets the local stack's
/// database of this one (version 7 or more). It is rebuilt with a copy kept, not refused as newer.
#[test]
fn rf12_squash_the_local_stack_s_database_from_before_a_squash_is_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "dev", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.client
            .execute("insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'B', 1)", vec![])
            .await
            .unwrap();
        let Gated::Rebuilt { from, kept } = gate_at(&ctl, false, (EPOCH + 1, 1)).await.unwrap()
        else {
            panic!("a database from before the squash is rebuilt on the local stack")
        };
        assert_eq!(from, VERSION);
        assert!(kept.exists(), "the old database is kept");
        let rows = ctl
            .client
            .query("select count(*) as n from blocks", vec![])
            .await
            .unwrap();
        assert_eq!(rows.first().unwrap().i64("n"), 0, "made anew");
    });
}

/// A trial or live database from before a squash is refused, and left as it was: no migration
/// crosses a squash.
#[test]
fn rf12_squash_a_trial_database_from_before_a_squash_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let err = gate_at(&ctl, false, (EPOCH + 1, 1)).await.unwrap_err();
        let t = super::super::out::classify(&err);
        assert_eq!(t.kind, super::super::out::REFUSED);
        assert_eq!(t.peer, Some(super::super::out::Peer::ControlDb));
        let msg = format!("{err:#}");
        assert!(
            msg.contains("squashed") && msg.contains("schema apply"),
            "{msg}"
        );
        assert_eq!(version(&ctl).await, VERSION, "left as it is");
    });
}

/// `schema_meta.epoch`, once a squash wrote it, is read: a database of a later epoch than this
/// build's is refused as newer whatever its version (without the column it was epoch 0 to this
/// build, and version 1 of epoch 1 would have read as an older database to migrate).
#[test]
fn rf12_squash_a_database_of_a_later_epoch_is_refused_as_newer() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "alter table schema_meta add column epoch integer not null default 0",
            "update schema_meta set version = 1",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        ctl.client
            .execute(
                "update schema_meta set epoch = ?",
                azlin_proto::args![EPOCH + 1],
            )
            .await
            .unwrap();
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: EPOCH + 1,
                version: 1
            }
        );
        let err = gate(&ctl).await.unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("newer") && msg.contains("update"), "{msg}");
        assert_eq!(version(&ctl).await, 1, "nothing was migrated");
    });
}

/// ARCH27 C44 (OPSEC27 M51): an older local database is kept with `vacuum into` before it is
/// made again. The built-in stand-in runs it (above); a local stack on sqld (`AZLIN_DEV_DB=sqld`)
/// never had it tried. Runs with the sqld the stack would use:
/// `AZLIN_SQLD=<path> cargo test -p azctl --features dev --lib -- --ignored c44_`.
#[test]
#[ignore = "needs sqld: AZLIN_SQLD=<path of the sqld binary>"]
fn c44_vacuum_into_keeps_a_copy_through_sqld() {
    struct Stop(std::process::Child);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let sqld = std::env::var("AZLIN_SQLD").expect("AZLIN_SQLD names the sqld binary");
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let _sqld = Stop(
        std::process::Command::new(&sqld)
            .args(["--db-path"])
            .arg(dir.path().join("db"))
            .args(["--http-listen-addr", &format!("127.0.0.1:{port}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let c =
            azinit::util::http::control_client(&format!("libsql://127.0.0.1:{port}?tls=0"), None);
        let mut up = false;
        for _ in 0..300 {
            if c.query("select 1", vec![]).await.is_ok() {
                up = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(up, "sqld did not answer within 30 s");
        c.execute("create table kept (x integer)", vec![])
            .await
            .unwrap();
        for x in [1i64, 2, 3] {
            c.execute("insert into kept values (?)", azlin_proto::args![x])
                .await
                .unwrap();
        }
        let copy = dir.path().join("data.sqlite.old-6");
        c.execute(
            "vacuum into ?",
            azlin_proto::args![copy.display().to_string()],
        )
        .await
        .unwrap();
        let old = rusqlite::Connection::open(&copy).unwrap();
        let n: i64 = old
            .query_row("select sum(x) from kept", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 6, "the copy holds the rows as they were");
    });
}
