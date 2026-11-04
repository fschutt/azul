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
    assert_eq!(verdict(Found::Empty, (1, 3)), Verdict::Go);
    assert_eq!(verdict(at(1, 3), (1, 3)), Verdict::Go);
    assert_eq!(verdict(at(1, 0), (1, 3)), Verdict::Older(0));
    assert_eq!(verdict(at(1, 2), (1, 3)), Verdict::Older(2));
    assert_eq!(
        verdict(at(1, 4), (1, 3)),
        Verdict::Newer {
            epoch: 1,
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

/// TESTREVIEW27 (schema_tests.rs:148): `migrate` says a failure leaves the version and the next
/// connect runs the steps again - so every step, run a second time over its own result, comes to
/// the same database, and the version is recorded once. No steps right after a squash.
#[test]
fn every_migration_step_runs_twice_with_the_same_result() {
    for (v, _) in STEPS {
        let dir = tempfile::tempdir().unwrap();
        with_db(dir.path(), "trial", |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let schema = "select type, name, sql from sqlite_master order by type, name";
            ctl.client
                .execute(
                    "update schema_meta set version = ?",
                    azlin_proto::args![v - 1],
                )
                .await
                .unwrap();
            assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: v - 1 });
            let once = format!("{:?}", ctl.client.query(schema, vec![]).await.unwrap());
            // the crash before the version was recorded: the step again
            ctl.client
                .execute(
                    "update schema_meta set version = ?",
                    azlin_proto::args![v - 1],
                )
                .await
                .unwrap();
            assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: v - 1 });
            let twice = format!("{:?}", ctl.client.query(schema, vec![]).await.unwrap());
            assert_eq!(twice, once, "the same database");
            assert_eq!(version(&ctl).await, VERSION);
            assert_eq!(gate(&ctl).await.unwrap(), Gated::Ready);
        });
    }
}

/// Migration 002 (CHAOSBLOCK28 release-rollback): a version 1 database keeps the old
/// hw_profiles_frozen, which control.sql's "create trigger if not exists" never replaces; the
/// step drops it and the additive apply after it creates the one that compares values.
#[test]
fn migration_2_replaces_the_frozen_profile_trigger_of_a_version_1_database() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for sql in [
            "drop trigger hw_profiles_frozen",
            "create trigger hw_profiles_frozen before update of arch, cpu_level, devices, devices_sha256, drivers, firmware on hw_profiles when exists (select 1 from image_profiles where slug = old.slug) begin select raise(abort, 'an image covers this profile: changed hardware needs a new slug'); end",
            "update schema_meta set version = 1",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        let trigger = || async {
            format!(
                "{:?}",
                ctl.client
                    .query(
                        "select sql from sqlite_master where name = 'hw_profiles_frozen'",
                        vec![],
                    )
                    .await
                    .unwrap()
            )
        };
        assert!(!trigger().await.contains("is not old.arch"), "the old one");
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 1 });
        assert!(
            trigger().await.contains("new.arch is not old.arch"),
            "{}",
            trigger().await
        );
        assert_eq!(version(&ctl).await, 2);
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
        for sql in ["update schema_meta set version = 1"] {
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
