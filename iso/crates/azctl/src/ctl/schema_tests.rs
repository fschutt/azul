//! M51: the schema's version, pinned to control.sql, and what a connect does with a database of
//! another one: the stand-in for Turso (`azctl local-db`) serves the databases over Hrana as Turso
//! does.

use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;
use crate::ctx::{self, Io};

/// The pins of the schema files (ARCH27 RF12, C45; version 5: one hash per database, `common.sql` and its own file, ARCH29
/// 9.12.3): computed here, written here under `UPDATE_PINS=1` (iso/docs/TESTING.md "Pins"), never by hand or by a replica of
/// [`schema_hash`]. A changed file is repinned only at a higher [`VERSION`] than the pins', or a later [`EPOCH`] (a
/// squash: [`repin`]), and only its own database's pin moves.
#[test]
fn rf12_pin_schema_hashes() {
    // UPDATE_PINS where CI runs fails here, whether or not the pins hold
    azlin_proto::pins::updating();
    let mut moves = Vec::new();
    let mut refused = Vec::new();
    for (db, name, pinned) in SCHEMA_PINS {
        let sql = azlin_proto::schema::alone(*db);
        match repin(
            SCHEMA_SHA256_AT,
            pinned,
            (EPOCH, VERSION),
            &schema_hash(sql),
        ) {
            Ok(None) => {}
            Ok(Some((at, hash))) => moves.push((*name, at, hash)),
            Err(why) => refused.push(format!(
                "{} ({}): {why}",
                db.name(),
                azlin_proto::schema::file_name(*db)
            )),
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ctl/schema.rs");
    for (name, _, hash) in &moves {
        azlin_proto::pins::rust_const(&file, name, &format!("{hash:?}"));
    }
    if let Some((_, (epoch, version), _)) = moves.first() {
        azlin_proto::pins::rust_const(&file, "SCHEMA_SHA256_AT", &format!("({epoch}, {version})"));
    }
}

/// Each of the eight databases has one pin (ARCH29 9.12.3): the pin test reads the pins, so it would not see a change in the file of a
/// database that has none.
#[test]
fn every_built_database_has_a_schema_pin() {
    let pinned: Vec<Db> = SCHEMA_PINS.iter().map(|(db, _, _)| *db).collect();
    assert_eq!(pinned, Db::ALL);
    let mut names: Vec<&str> = SCHEMA_PINS.iter().map(|(_, name, _)| *name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), SCHEMA_PINS.len(), "one const per pin");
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
    with_served_db(state, env, vars, None, false, f)
}

/// [`with_db_vars`] with a stand-in that checks tokens as the local stack's does
/// (`--auth-jwt-key-file`): signed by `seed`'s key, and held to the tables a token names (C04) - the
/// TURSO MODEL (`Standin::turso_model`), the owner's model of Turso Cloud, which sqld does not
/// implement (ARCH31-4a, X-DELTA-ARCH31-1): a test that serves its database here proves the model.
/// The `Ctl` has a token of the seed without limits, as `azctl` mints its own.
pub(crate) fn with_model_db_vars<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    seed: &azlin_proto::keys::Seed,
    f: F,
) where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    with_served_db(state, env, vars, Some(seed), true, f)
}

fn with_served_db<F, Fut>(
    state: &Path,
    env: &str,
    vars: &[(&str, String)],
    seed: Option<&azlin_proto::keys::Seed>,
    model: bool,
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
        let db = Arc::new(
            crate::localdb::Standin::open(None, key)
                .unwrap()
                .turso_model(model),
        );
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
        assert_eq!(version(&ctl).await, VERSION, "every step after 1 ran");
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

// ---- version 3: the one schema batch of round 30 (B30-T-SCHEMA, ARCH28 Q35) ---------------------

/// control.sql as version 2 had it: what a database of version 2 was made from. Never edited
/// (REVIEW28 T2-12): [`FIXTURES`] pins its hash.
const V2_SQL: &str = include_str!("../../../../schema/fixtures/control-v2.sql");

/// control.sql as version 3 had it, before the restore latch (ARCH31-4R, version 4). Never edited: [`FIXTURES`] pins its hash.
const V3_SQL: &str = include_str!("../../../../schema/fixtures/control-v3.sql");

/// control.sql as version 4 had it, before the private databases (ARCH31-4P, version 5). Never edited: [`FIXTURES`] pins its hash.
const V4_SQL: &str = include_str!("../../../../schema/fixtures/control-v4.sql");

/// The five files as version 5 had them, before the credits (version 6). Never edited: [`FIXTURES`] pins its hash.
const V5_SQL: &str = include_str!("../../../../schema/fixtures/control-v5.sql");

/// The five files as version 6 had them, before the seals of the money rows and the closings (version 7). Never edited: [`FIXTURES`] pins its hash.
const V6_SQL: &str = include_str!("../../../../schema/fixtures/control-v6.sql");

/// The five files as version 7 had them, before the withdrawals (version 8). Never edited: [`FIXTURES`] pins its hash.
const V7_SQL: &str = include_str!("../../../../schema/fixtures/control-v7.sql");

/// The five files as version 8 had them, before the end of an order by hand (version 9). Never edited: [`FIXTURES`] pins its hash.
const V8_SQL: &str = include_str!("../../../../schema/fixtures/control-v8.sql");

/// The five files as version 9 had them (every statement; one comment is shorter), before the links between the servers (version 10). Never
/// edited: [`FIXTURES`] pins its hash.
const V9_SQL: &str = include_str!("../../../../schema/fixtures/control-v9.sql");

/// The five files as version 10 had them, before `drives.had_recovery_key` (version 11). Never edited: [`FIXTURES`] pins its hash.
const V10_SQL: &str = include_str!("../../../../schema/fixtures/control-v10.sql");

/// The five files as version 11 had them, before the cluster, the uses and the lowest generation of a map key (version 12). Never edited:
/// [`FIXTURES`] pins its hash.
const V11_SQL: &str = include_str!("../../../../schema/fixtures/control-v11.sql");

/// The five files as version 12 had them, before each of the eight databases had a file and a server signed what it says about itself (version
/// 13). Never edited: [`FIXTURES`] pins its hash.
const V12_SQL: &str = include_str!("../../../../schema/fixtures/control-v12.sql");

/// tax.sql as version 4 had it: the file the five tax tables were in until version 5 moved them into biz.sql, which a database of
/// version 4 (or older: the file did not change) has beside the tables of [`V4_SQL`]. Never edited: its hash is pinned in
/// [`t2_12_every_step_starts_from_a_fixture_that_is_never_edited`].
const V4_TAX_SQL: &str = include_str!("../../../../schema/fixtures/tax-v4.sql");

/// SHA-256 of [`V4_TAX_SQL`]'s statements ([`schema_hash`]).
const V4_TAX_SHA256: &str = "f68f50ec056636daa3285d8c2a53a2f131e0daa5ffeeffcdf438a03b2792cd34";

/// The schema each fixture holds: `(version, its text, the hash control.sql had at that version)`.
/// A step is tested from the fixture of the version before it: when VERSION goes up, the control.sql
/// of the old version is copied to `schema/fixtures/control-v<old>.sql` and listed here.
const FIXTURES: &[(i64, &str, &str)] = &[
    (
        2,
        V2_SQL,
        "cb1a7c0b68bdbb03020574070371e3b40ab7b2e3e0cb16c96afe4552a4c4ec16",
    ),
    (
        3,
        V3_SQL,
        "3bae3ca69c6a2ff5927f65fb0db96a1bc0eecb17f820c5a442fc883058f4b157",
    ),
    (
        4,
        V4_SQL,
        "9e76edf22549c0553ce2a12dd9cb3bd7ce7a94b71af107ea738630d2a745f63a",
    ),
    (
        5,
        V5_SQL,
        "56e67a44e373c4b91b6de4bf5a52356a25508309b07fdf93ba9b99a60a1389a0",
    ),
    (
        6,
        V6_SQL,
        "54241f7c906151045935e53ef55378266e483003615d0d53b2bfa726c493c135",
    ),
    (
        7,
        V7_SQL,
        "0a9516e3c4cb2c05dea4f07af3bfdf853c9e2b1077b20ef4b357e590ccbd2c77",
    ),
    (
        8,
        V8_SQL,
        "40dcd022c92969c81a8a95cfc585b68b422fdab6e916aebedacc42a81ab0b929",
    ),
    (
        9,
        V9_SQL,
        "07d359dc38e5542577aa6738cc0d87bdee1eb06aaba20e22e532870ec5f7562b",
    ),
    (
        10,
        V10_SQL,
        "3825f27664cc84ec78ec2c32ea94f24cfc3e9b4d3af827bb0c1e6c665d4498f0",
    ),
    (
        11,
        V11_SQL,
        "dd6a600ac710679508da5f1060c605cc4416a1be16a4c6289ffb3bdcc7cf1396",
    ),
    (
        12,
        V12_SQL,
        "2f8cdfca1b1d45805b203f6416825221592fd2078a4ca43021ae7ef28d43ae6e",
    ),
];

/// A table an older schema made and this one does not (version 5: `token_rate_limits`, which no statement reads or writes): `migrate` never drops a
/// table (§7.7 rule 1), so a migrated database keeps it and a fresh one has none. The one difference a migrated database may have.
const LEFT_BEHIND: &[&str] = &["token_rate_limits"];

/// Whether a line of [`shape`] is about one of [`LEFT_BEHIND`].
fn left_behind(line: &str) -> bool {
    LEFT_BEHIND
        .iter()
        .any(|t| line.starts_with(&format!("table {t}:")))
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a database's schema is, in lines that do not depend on how it came to be: every table as its
/// columns (sorted: `alter table add column` puts a new one last, control.sql may put it anywhere) with
/// their type, null rule, default and place in the key, whether it counts up, its foreign keys; every
/// index, trigger and view as its statement with the white space squashed.
async fn shape(ctl: &Ctl) -> Vec<String> {
    let objects = ctl
        .client
        .query(
            "select type, name, sql from sqlite_master where name not like 'sqlite_%' order by type, name",
            vec![],
        )
        .await
        .unwrap();
    let mut out = Vec::new();
    for o in objects.iter() {
        let (kind, name, sql) = (o.str("type"), o.str("name"), o.str("sql"));
        if kind != "table" {
            out.push(format!("{kind} {name}: {}", squash(&sql)));
            continue;
        }
        let info = ctl
            .client
            .query(&format!("pragma table_info({name})"), vec![])
            .await
            .unwrap();
        let mut columns: Vec<String> = info
            .iter()
            .map(|c| {
                format!(
                    "{} {} notnull={} default={:?} key={}",
                    c.str("name"),
                    c.str("type").to_ascii_lowercase(),
                    c.i64("notnull"),
                    c.opt_str("dflt_value"),
                    c.i64("pk")
                )
            })
            .collect();
        columns.sort();
        let keys = ctl
            .client
            .query(&format!("pragma foreign_key_list({name})"), vec![])
            .await
            .unwrap();
        let mut keys: Vec<String> = keys
            .iter()
            .map(|k| format!("{} -> {}({})", k.str("from"), k.str("table"), k.str("to")))
            .collect();
        keys.sort();
        out.push(format!(
            "table {name}: {} | counts up: {} | references: {}",
            columns.join("; "),
            sql.to_ascii_lowercase().contains("autoincrement"),
            keys.join(", ")
        ));
    }
    out
}

/// REVIEW28 T2-12: a changed trigger or index reaches an existing database only if its migration
/// drops it, and nothing compared a database that went through the steps with one made fresh. The
/// fixture of the version before is the database as it was; the steps and control.sql's additive apply
/// bring it to the schema a fresh one has, object for object.
#[test]
fn t2_12_a_database_migrated_from_version_2_has_the_schema_a_fresh_one_has() {
    let migrated = Arc::new(Mutex::new(Vec::new()));
    let fresh = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let out = migrated.clone();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.client.apply_schema(V2_SQL).await.unwrap();
        ctl.client.apply_schema(V4_TAX_SQL).await.unwrap();
        ctl.client
            .execute(
                "insert into schema_meta(id, epoch, version, applied_at) values(1, ?, 2, 1)",
                azlin_proto::args![EPOCH],
            )
            .await
            .unwrap();
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 2 });
        *out.lock().unwrap() = shape(&ctl).await;
    });
    let dir = tempfile::tempdir().unwrap();
    let out = fresh.clone();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        *out.lock().unwrap() = shape(&ctl).await;
    });
    let (migrated, fresh) = (migrated.lock().unwrap(), fresh.lock().unwrap());
    // the listing reads the whole schema: at least one object for every statement control.sql has
    // that makes one (a floor of the schema's own, not a number picked: it was 200 once, and the
    // schema made 168)
    let made = split_sql(SCHEMA_SQL)
        .iter()
        .filter(|s| s.trim_start().to_ascii_lowercase().starts_with("create "))
        .count();
    assert!(made > 100, "the schema's statements were read: {made}");
    assert!(
        fresh.len() >= made,
        "the listing reads the schema: {} objects of the {made} its statements make",
        fresh.len()
    );
    let only_in = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|x| !b.contains(x)).cloned().collect()
    };
    let extra: Vec<String> = only_in(&migrated, &fresh)
        .into_iter()
        .filter(|l| !left_behind(l))
        .collect();
    let missing = only_in(&fresh, &migrated);
    assert!(
        extra.is_empty() && missing.is_empty(),
        "a database migrated from version 2 differs from a fresh one.\nonly in the migrated one: {extra:#?}\nonly in the fresh one: {missing:#?}"
    );
}

/// ARCH31-4R (version 4): the same comparison from the fixture of version 3: a database made before the restore latch, brought up by
/// step 4, `MIGRATIONS` (the two report columns of restore_requests) and control.sql's additive apply (the table `restore_outcomes`, its
/// unique index and the two indexes of restore_requests), has the schema a fresh one has, object for object.
#[test]
fn t2_12_a_database_migrated_from_version_3_has_the_schema_a_fresh_one_has() {
    let migrated = Arc::new(Mutex::new(Vec::new()));
    let fresh = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let out = migrated.clone();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.client.apply_schema(V3_SQL).await.unwrap();
        ctl.client.apply_schema(V4_TAX_SQL).await.unwrap();
        ctl.client
            .execute(
                "insert into schema_meta(id, epoch, version, applied_at) values(1, ?, 3, 1)",
                azlin_proto::args![EPOCH],
            )
            .await
            .unwrap();
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 3 });
        *out.lock().unwrap() = shape(&ctl).await;
    });
    let dir = tempfile::tempdir().unwrap();
    let out = fresh.clone();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        *out.lock().unwrap() = shape(&ctl).await;
    });
    let (migrated, fresh) = (migrated.lock().unwrap(), fresh.lock().unwrap());
    // the listing reads the whole schema: at least one object for every statement control.sql has
    // that makes one (a floor of the schema's own, not a number picked: it was 200 once, and the
    // schema made 168)
    let made = split_sql(SCHEMA_SQL)
        .iter()
        .filter(|s| s.trim_start().to_ascii_lowercase().starts_with("create "))
        .count();
    assert!(made > 100, "the schema's statements were read: {made}");
    assert!(
        fresh.len() >= made,
        "the listing reads the schema: {} objects of the {made} its statements make",
        fresh.len()
    );
    let only_in = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|x| !b.contains(x)).cloned().collect()
    };
    let extra: Vec<String> = only_in(&migrated, &fresh)
        .into_iter()
        .filter(|l| !left_behind(l))
        .collect();
    let missing = only_in(&fresh, &migrated);
    assert!(
        extra.is_empty() && missing.is_empty(),
        "a database migrated from version 3 differs from a fresh one.\nonly in the migrated one: {extra:#?}\nonly in the fresh one: {missing:#?}"
    );
}

/// ARCH31-4P (version 5): the same comparison from the fixture of version 4: a database made before the private databases (control.sql and tax.sql
/// as they were, in ONE database), brought up by step 5 (a comment), `MIGRATIONS` (the ban's lock moment and the two columns of `service_status`) and the
/// schema files' additive apply (the five new tables, their indexes, `drives_lapse`), has the schema a fresh one has, object for object, except the table this
/// version stopped creating ([`LEFT_BEHIND`]).
#[test]
fn t2_12_a_database_migrated_from_version_4_has_the_schema_a_fresh_one_has() {
    let migrated = Arc::new(Mutex::new(Vec::new()));
    let fresh = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let out = migrated.clone();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.client.apply_schema(V4_SQL).await.unwrap();
        ctl.client.apply_schema(V4_TAX_SQL).await.unwrap();
        ctl.client
            .execute(
                "insert into schema_meta(id, epoch, version, applied_at) values(1, ?, 4, 1)",
                azlin_proto::args![EPOCH],
            )
            .await
            .unwrap();
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 4 });
        *out.lock().unwrap() = shape(&ctl).await;
    });
    let dir = tempfile::tempdir().unwrap();
    let out = fresh.clone();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        *out.lock().unwrap() = shape(&ctl).await;
    });
    let (migrated, fresh) = (migrated.lock().unwrap(), fresh.lock().unwrap());
    // the listing reads the whole schema: at least one object for every statement control.sql has
    // that makes one (a floor of the schema's own, not a number picked: it was 200 once, and the
    // schema made 168)
    let made = split_sql(SCHEMA_SQL)
        .iter()
        .filter(|s| s.trim_start().to_ascii_lowercase().starts_with("create "))
        .count();
    assert!(made > 100, "the schema's statements were read: {made}");
    assert!(
        fresh.len() >= made,
        "the listing reads the schema: {} objects of the {made} its statements make",
        fresh.len()
    );
    let only_in = |a: &[String], b: &[String]| -> Vec<String> {
        a.iter().filter(|x| !b.contains(x)).cloned().collect()
    };
    let extra: Vec<String> = only_in(&migrated, &fresh)
        .into_iter()
        .filter(|l| !left_behind(l))
        .collect();
    let missing = only_in(&fresh, &migrated);
    assert!(
        extra.is_empty() && missing.is_empty(),
        "a database migrated from version 4 differs from a fresh one.\nonly in the migrated one: {extra:#?}\nonly in the fresh one: {missing:#?}"
    );
}

/// ARCH31-4P U2d (ARCH29 9.12.4): a connection to a SPLIT environment's ctl (the other databases have providers of their own) applies ctl's schema file alone: the tables
/// of ops, accounts and biz are not made in it, `schema_meta` has the version, and the hand list of added columns skips the tables that moved.
#[test]
fn arch31_4p_a_split_ctl_applies_its_own_schema_file_only() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |mut ctl| async move {
        ctl.split = true;
        ctl.apply_schema().await.unwrap();
        ctl.apply_migrations().await.unwrap();
        let has = |name: &'static str| {
            let ctl = &ctl;
            async move {
                ctl.client
                    .query(
                        "select count(*) as n from sqlite_master where type = 'table' and name = ?",
                        azlin_proto::args![name],
                    )
                    .await
                    .unwrap()
                    .first()
                    .unwrap()
                    .i64("n")
                    == 1
            }
        };
        assert!(has("blocks").await && has("schema_meta").await && has("leases").await);
        // the four that lie beside ctl until somebody moves them
        for beside in ["images", "disk_states", "node_status", "node_logs"] {
            assert!(has(beside).await, "{beside}");
        }
        for moved in [
            "drives",
            "checkouts",
            "sites",
            "tax_journal",
            "mirror_outbox",
        ] {
            assert!(!has(moved).await, "{moved} is not a table of ctl");
        }
        assert_eq!(version(&ctl).await, VERSION);
    });
}

/// The steps from version 5 on add tables and columns (the credits, the seals and the closings, the end of an order, the
/// links between the servers, the mark of a drive's first recovery key, what a map key may sign, the signature of a server under its own
/// row), and version 9 takes the one of version 8 away: from each of their fixtures a database comes to the schema a fresh one has, object for object.
#[test]
fn t2_12_a_database_migrated_from_version_5_to_12_has_the_schema_a_fresh_one_has() {
    let shape_of = |from: Option<(i64, &'static str)>| -> Vec<String> {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let out = seen.clone();
        with_db(dir.path(), "trial", |ctl| async move {
            match from {
                Some((version, sql)) => {
                    ctl.client.apply_schema(sql).await.unwrap();
                    ctl.client
                        .execute(
                            "insert into schema_meta(id, epoch, version, applied_at) values(1, ?, ?, 1)",
                            azlin_proto::args![EPOCH, version],
                        )
                        .await
                        .unwrap();
                    assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: version });
                }
                None => {
                    ctl.apply_schema().await.unwrap();
                }
            }
            *out.lock().unwrap() = shape(&ctl).await;
        });
        let seen = seen.lock().unwrap().clone();
        seen
    };
    let fresh = shape_of(None);
    for from in [
        (5, V5_SQL),
        (6, V6_SQL),
        (7, V7_SQL),
        (8, V8_SQL),
        (9, V9_SQL),
        (10, V10_SQL),
        (11, V11_SQL),
        (12, V12_SQL),
    ] {
        let migrated = shape_of(Some(from));
        let only_in = |a: &[String], b: &[String]| -> Vec<String> {
            a.iter().filter(|x| !b.contains(x)).cloned().collect()
        };
        let (extra, missing) = (only_in(&migrated, &fresh), only_in(&fresh, &migrated));
        assert!(
            extra.is_empty() && missing.is_empty(),
            "from version {}: only migrated {extra:#?}, only fresh {missing:#?}",
            from.0
        );
    }
}

/// The fixtures are what they claim: each is the control.sql of its version (its hash is the pin it was
/// made at), and the newest step starts from a fixture, so a step cannot be written without the schema
/// it starts from.
#[test]
fn t2_12_every_step_starts_from_a_fixture_that_is_never_edited() {
    let holds: Vec<(i64, String)> = FIXTURES
        .iter()
        .map(|(version, sql, _)| (*version, schema_hash(sql)))
        .collect();
    let pins: Vec<(i64, String)> = FIXTURES
        .iter()
        .map(|(version, _, pin)| (*version, (*pin).to_string()))
        .collect();
    assert_eq!(
        holds, pins,
        "a file schema/fixtures/control-v<version>.sql was edited: it is the schema of that version, as it was"
    );
    assert_eq!(
        schema_hash(V4_TAX_SQL),
        V4_TAX_SHA256,
        "schema/fixtures/tax-v4.sql was edited: it is the tax file of version 4, as it was"
    );
    assert_eq!(
        FIXTURES.last().map(|(v, _, _)| *v),
        Some(VERSION - 1),
        "VERSION is {VERSION}: the control.sql of version {} goes to schema/fixtures/control-v{}.sql and into FIXTURES, with a test like t2_12_a_database_migrated_from_version_2_has_the_schema_a_fresh_one_has for its step",
        VERSION - 1,
        VERSION - 1
    );
}

fn statement_of(sql: &str, table: &str) -> String {
    split_sql(sql)
        .into_iter()
        .find(|s| table_of(s).as_deref() == Some(table))
        .unwrap_or_else(|| panic!("no create table {table}"))
        .replacen("if not exists ", "", 1)
}

/// Migration 003 makes `nodes` and `canary_runs` again with the very statements control.sql has, so
/// the two cannot drift apart (a table made here and one made there are the same table).
#[test]
fn migration_3_makes_the_two_tables_as_control_sql_makes_them() {
    let step = STEPS.iter().find(|(v, _)| *v == 3).unwrap().1;
    for table in ["nodes", "canary_runs"] {
        assert_eq!(
            statement_of(step, table),
            statement_of(SCHEMA_SQL, table),
            "{table}: migration 003 and control.sql say different things"
        );
    }
    // and nothing else is made again: a table the step does not name is left alone
    let made: Vec<String> = split_sql(step).iter().filter_map(|s| table_of(s)).collect();
    assert_eq!(made, ["nodes", "canary_runs"]);
}

/// REVIEW28 C1-17: `node replace` deletes the newest node and the replacement took its id, with the
/// status, the events, the inventory and the map seat that id stood for. An id is never given again.
#[test]
fn c1_17_the_id_of_a_deleted_node_is_not_given_to_the_next() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.client
            .execute("insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'B', 1)", vec![])
            .await
            .unwrap();
        let node = |slot: i64| {
            format!("insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, {slot}, 'n{slot}', 's', 'b', 'a:1', 'http://n', 1)")
        };
        for slot in 0..3 {
            ctl.client.execute(&node(slot), vec![]).await.unwrap();
        }
        // node replace: the newest goes, its replacement is made
        ctl.client
            .execute("delete from nodes where slot = 2", vec![])
            .await
            .unwrap();
        ctl.client.execute(&node(2), vec![]).await.unwrap();
        let ids: Vec<i64> = ctl
            .client
            .query("select id from nodes order by id", vec![])
            .await
            .unwrap()
            .iter()
            .map(|r| r.i64("id"))
            .collect();
        assert_eq!(
            ids,
            [1, 2, 4],
            "the replacement of node 3 is node 4, not node 3 again"
        );
    });
}

/// REVIEW28 B1-3: the canary's key was the second of the round alone, so the round of a second canary
/// bucket (or another block's leader) finishing in the same second took the first one's row by
/// `insert or replace` - and with it the evidence of damage.
#[test]
fn b1_3_two_canary_rounds_of_one_second_both_stay() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let round = "insert or replace into canary_runs(at, bucket, ok, written, verified, lost, wrong, unreadable, detail) values(1790000100, ?, ?, 4, 4, ?, 0, 0, null)";
        ctl.client
            .execute(round, azlin_proto::args!["azlin-canary-a", 0i64, 2i64])
            .await
            .unwrap();
        ctl.client
            .execute(round, azlin_proto::args!["azlin-canary-b", 1i64, 0i64])
            .await
            .unwrap();
        let rows = ctl
            .client
            .query(
                "select bucket, ok, lost from canary_runs order by bucket",
                vec![],
            )
            .await
            .unwrap();
        let seen: Vec<(String, i64, i64)> = rows
            .iter()
            .map(|r| (r.str("bucket"), r.i64("ok"), r.i64("lost")))
            .collect();
        assert_eq!(
            seen,
            [
                ("azlin-canary-a".to_string(), 0, 2),
                ("azlin-canary-b".to_string(), 1, 0)
            ],
            "the damaged round of bucket a is still there beside the green one of bucket b"
        );
        // a bucket's own round of the same second is the same round: written again, it replaces
        ctl.client
            .execute(round, azlin_proto::args!["azlin-canary-a", 1i64, 0i64])
            .await
            .unwrap();
        let n = ctl
            .client
            .query("select count(*) as n from canary_runs", vec![])
            .await
            .unwrap();
        assert_eq!(n.first().unwrap().i64("n"), 2);
    });
}

/// The rows a version 2 database holds come through step 3 as they were: the nodes with their ids
/// (the next one is above the highest), the canary rounds, the drives with the version and MAC they now
/// have room for.
#[test]
fn migration_3_keeps_the_rows_of_the_tables_it_makes_again() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.client.apply_schema(V2_SQL).await.unwrap();
        ctl.client.apply_schema(V4_TAX_SQL).await.unwrap();
        for sql in [
            "insert into schema_meta(id, epoch, version, applied_at) values(1, 1, 2, 1)",
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'B', 1)",
            "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at, version, sig, datacenter) values(2, 1, 0, 'n2', 's', 'b', 'a:1', 'http://n', 1, 7, 'SIG', 'dc1')",
            "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(5, 1, 1, 'n5', 's', 'b', 'a:1', 'http://n', 1)",
            "insert into canary_runs(at, bucket, ok, written, verified, lost, wrong, unreadable, detail) values(1790000100, 'azlin-canary-a', 0, 4, 4, 2, 0, 0, 'lost k1')",
            D1,
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        assert_eq!(gate(&ctl).await.unwrap(), Gated::Migrated { from: 2 });
        let nodes = ctl
            .client
            .query(
                "select id, name, version, sig, datacenter from nodes order by id",
                vec![],
            )
            .await
            .unwrap();
        let seen: Vec<(i64, String, i64, String, String)> = nodes
            .iter()
            .map(|r| {
                (
                    r.i64("id"),
                    r.str("name"),
                    r.i64("version"),
                    r.str("sig"),
                    r.str("datacenter"),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (2, "n2".to_string(), 7, "SIG".to_string(), "dc1".to_string()),
                (5, "n5".to_string(), 0, String::new(), String::new())
            ],
            "the nodes keep their ids and their signed columns"
        );
        ctl.client
            .execute("insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 2, 'n6', 's', 'b', 'a:1', 'http://n', 1)", vec![])
            .await
            .unwrap();
        let next = ctl
            .client
            .query("select max(id) as id from nodes", vec![])
            .await
            .unwrap();
        assert_eq!(next.first().unwrap().i64("id"), 6, "above the highest id");
        let rounds = ctl
            .client
            .query(
                "select bucket, at, lost, detail, received_at from canary_runs",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(rounds.len(), 1);
        let r = rounds.first().unwrap();
        assert_eq!(
            (r.str("bucket"), r.i64("at"), r.i64("lost"), r.str("detail")),
            (
                "azlin-canary-a".to_string(),
                1790000100,
                2,
                "lost k1".to_string()
            )
        );
        assert!(
            r.opt_i64("received_at").is_none(),
            "a round from before has no receipt"
        );
        let drive = ctl
            .client
            .query("select version, mac from drives where id = 'd1'", vec![])
            .await
            .unwrap();
        let d = drive.first().unwrap();
        assert_eq!(d.i64("version"), 0, "a drive from before is at version 0");
        assert!(
            d.opt_str("mac").is_none(),
            "and has no MAC until the re-signing run"
        );
    });
}

/// The columns the batch added are in a fresh schema, with the types and defaults the code writes
/// them with.
#[test]
fn the_batch_added_receipts_node_signatures_and_drive_versions() {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for (table, column, ty) in [
            ("node_events", "received_at", "integer"),
            ("node_boot", "received_at", "integer"),
            ("disk_health", "received_at", "integer"),
            ("canary_runs", "received_at", "integer"),
            ("quota_usage", "received_at", "integer"),
            ("bucket_frozen", "node_id", "integer"),
            ("bucket_frozen", "sig", "text"),
            ("drives", "version", "integer"),
            ("drives", "mac", "text"),
        ] {
            let info = ctl
                .client
                .query(&format!("pragma table_info({table})"), vec![])
                .await
                .unwrap();
            let col = info
                .iter()
                .find(|c| c.str("name") == column)
                .unwrap_or_else(|| panic!("{table}.{column} is not in the schema"));
            assert_eq!(col.str("type").to_ascii_lowercase(), ty, "{table}.{column}");
        }
        // a drive made without a version is at version 0 and has no MAC
        ctl.client.execute(D1, vec![]).await.unwrap();
        let d = ctl
            .client
            .query("select version, mac from drives where id = 'd1'", vec![])
            .await
            .unwrap();
        assert_eq!(d.first().unwrap().i64("version"), 0);
        assert!(d.first().unwrap().opt_str("mac").is_none());
        // the restore queue's window has its index (REVIEW28 X-AR2-A4: every signed request of the
        // window is read, whatever its status)
        let ix = ctl
            .client
            .query(
                "select name from sqlite_master where type = 'index' and name = 'restore_requests_window'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(ix.len(), 1);
    });
}

/// REVIEW28 X-AR1-24: the comment on `restore_requests.status` omitted `refused`, which the leader
/// writes for a request it will not run.
#[test]
fn x_ar1_24_the_comment_on_the_restore_status_names_every_status_the_leader_writes() {
    let line = SCHEMA_SQL
        .lines()
        .find(|l| {
            l.contains("requested_at integer not null, status text not null default 'queued'")
        })
        .expect("the status column of restore_requests");
    for status in ["queued", "running", "done", "failed", "refused"] {
        assert!(line.contains(status), "{status} is not in: {line}");
    }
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

/// ARCH31-5, the first reader converted: `found` reads the schema row through the typed kit (`SCHEMA_ROW`),
/// and a row that does not read is a FAILED look - never "version 0, from before versions". RED on the
/// lenient read it replaced (`select *`, `Row::i64`, `opt_i64(..).unwrap_or(0)`): a version of "x" read as 0
/// and the gate would have migrated the database from its first step, an epoch of "x" read as epoch 0. The
/// table of epoch 0 (no epoch column) still answers by its version alone, a database with no row or no
/// table reads as before.
#[test]
fn arch31_5_found_reads_the_schema_row_through_the_kit_and_a_row_that_does_not_read_is_no_version_0(
) {
    let dir = tempfile::tempdir().unwrap();
    with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: EPOCH,
                version: VERSION
            }
        );
        // a version that is no integer: a failed look, not version 0
        ctl.client
            .execute("update schema_meta set version = 'x' where id = 1", vec![])
            .await
            .unwrap();
        let why = found(&ctl).await.unwrap_err().to_string();
        assert!(why.contains("version"), "{why}");
        ctl.client
            .execute(
                "update schema_meta set version = ? where id = 1",
                azlin_proto::args![VERSION],
            )
            .await
            .unwrap();
        // an epoch that is no integer: a failed look, not epoch 0
        ctl.client
            .execute("update schema_meta set epoch = 'x' where id = 1", vec![])
            .await
            .unwrap();
        let why = found(&ctl).await.unwrap_err().to_string();
        assert!(why.contains("epoch"), "{why}");
        ctl.client
            .execute(
                "update schema_meta set epoch = ? where id = 1",
                azlin_proto::args![EPOCH],
            )
            .await
            .unwrap();
        // the table of epoch 0: no epoch column, its version alone
        ctl.client
            .execute("alter table schema_meta drop column epoch", vec![])
            .await
            .unwrap();
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: 0,
                version: VERSION
            }
        );
        // no row at all, then no table at all: tables from before versions
        ctl.client
            .execute("delete from schema_meta", vec![])
            .await
            .unwrap();
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: 0,
                version: 0
            }
        );
        ctl.client
            .execute("drop table schema_meta", vec![])
            .await
            .unwrap();
        assert_eq!(
            found(&ctl).await.unwrap(),
            Found::At {
                epoch: 0,
                version: 0
            }
        );
    });
}
