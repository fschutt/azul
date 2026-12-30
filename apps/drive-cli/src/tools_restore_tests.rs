//! `restore db` through the program's own entry: backups made by `backup db` with pretend dump
//! tools, then put back with pretend restore tools that keep what they were fed.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use azlin_drop::{stream::StreamMeta, Seeded};
use azul_storage::{
    verbs::{
        retention::object_key,
        stream::{put_stream, StreamOptions},
        Control,
    },
    LocalDrive,
};

use crate::{
    tools::{keys, timefmt::stamp},
    tools_harness::{damaged_sqlite_file, in_sqlite_file, mode_of, sqlite_file, Effect, Program, StdoutWhen, World, NOW},
};

fn dump() -> Vec<u8> {
    let mut data = Vec::new();
    for row in 0..3000u32 {
        data.extend_from_slice(format!("INSERT INTO orders VALUES ({row}, 'row {row}');\n").as_bytes());
    }
    data
}

fn tool(stdout: &[u8], version: &str) -> Program {
    Program {
        stdout: stdout.to_vec(),
        version: version.to_string(),
        ..Program::default()
    }
}

/// A world with a login and a key pair, and pretend dump tools for every engine.
fn world(name: &str) -> World {
    let mut w = World::new(name);
    w.keygen("backups");
    w.program("pg_dump", tool(&dump(), "pg_dump (PostgreSQL) 16.4"));
    w.program("mysqldump", tool(&dump(), "mysqldump  Ver 8.0.36"));
    let rdb: Effect = Arc::new(|spec| {
        let at = spec.args.iter().position(|a| a == "--rdb").unwrap();
        fs::write(&spec.args[at + 1], b"REDIS0011 pretend snapshot").unwrap();
    });
    w.program("redis-cli", Program { effect: Some(rdb), ..tool(b"", "redis-cli 7.2.4") });
    w
}

fn backup(w: &mut World, args: &[&str]) {
    let mut all = vec!["backup", "db"];
    all.extend_from_slice(args);
    let out = w.run(&all, b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
}

/// A pretend client of a server: whether the database is there, and what the user reaches beside it.
fn server(there: bool, reaches: &'static str, version: &str) -> Program {
    let answer: StdoutWhen = Arc::new(move |spec| {
        let sql = spec.args.last()?;
        Some(if sql.contains("pg_has_role") || sql.contains("USER_PRIVILEGES") {
            reaches.as_bytes().to_vec()
        } else if there {
            b"1\n".to_vec()
        } else {
            Vec::new()
        })
    });
    Program { stdout_when: Some(answer), ..tool(b"", version) }
}

/// The restore tools of postgres: `psql` answers the question whether the database is there.
fn pg_tools(w: &World, there: bool) {
    w.program("psql", server(there, "", "psql (PostgreSQL) 16.4"));
    w.program("createdb", tool(b"", "createdb (PostgreSQL) 16.4"));
    w.program("pg_restore", tool(b"", "pg_restore (PostgreSQL) 16.4"));
}

fn started(w: &World) -> Vec<String> {
    w.starts().iter().map(|s| format!("{} {}", s.program, s.args.join(" "))).collect()
}

fn restore(w: &mut World, args: &[&str]) -> crate::tools_harness::Out {
    let mut all = vec!["restore", "db"];
    all.extend_from_slice(args);
    w.run(&all, b"")
}

#[cfg(unix)]
fn private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(not(unix))]
fn private(_path: &Path) {}

#[test]
fn a_postgres_backup_goes_into_a_new_database_through_pg_restore() {
    let mut w = world("restore-pg");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "shop_restored"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stderr.contains("restore db: backups/postgres-shop/20261209T100000Z.pgdump.azb into postgres database shop_restored (") && out.stderr.contains("with pg_restore (PostgreSQL) 16.4)"),
        "{}",
        out.stderr
    );
    let mut starts: Vec<String> = started(&w).into_iter().skip(1).collect();
    let asked = starts.remove(1);
    assert!(asked.starts_with("psql ") && asked.contains("pg_has_role") && asked.ends_with("AND datname <> 'shop_restored'"), "{asked}");
    assert_eq!(
        starts,
        [
            "psql --no-password --no-psqlrc --tuples-only --no-align --dbname=postgres --command=SELECT 1 FROM pg_database WHERE datname = 'shop_restored'",
            "createdb --no-password shop_restored",
            "pg_restore --no-owner --exit-on-error --no-password --dbname=shop_restored",
        ]
    );
    let fed = w.fed();
    assert_eq!(fed.len(), 1);
    assert_eq!(fed[0].0.program, "pg_restore");
    assert_eq!(fed[0].1, dump(), "the tool got exactly what pg_dump printed");
}

#[test]
fn the_connection_flags_come_before_the_name_that_createdb_takes() {
    let mut w = world("restore-pg-conn");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy", "--host", "db2", "--port", "5433", "--user", "admin"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let starts = started(&w);
    assert!(starts.contains(&"createdb --no-password --host=db2 --port=5433 --username=admin copy".to_string()), "{starts:?}");
    assert!(
        starts.contains(&"pg_restore --no-owner --exit-on-error --no-password --dbname=copy --host=db2 --port=5433 --username=admin".to_string()),
        "{starts:?}"
    );
}

#[test]
fn a_database_that_is_there_is_never_overwritten_by_accident() {
    let mut w = world("restore-pg-exists");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, true);
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "shop"]);
    assert_eq!(out.code, 73, "{}", out.stderr);
    assert!(out.stderr.contains("postgres database shop is there already. Nothing is overwritten"), "{}", out.stderr);
    assert!(out.stderr.contains("--overwrite-confirm shop"), "{}", out.stderr);
    assert!(w.fed().is_empty(), "nothing was given to a tool");
    assert!(!started(&w).iter().any(|s| s.starts_with("createdb") || s.starts_with("pg_restore")), "{:?}", started(&w));

    let wrong = restore(&mut w, &["postgres", "postgres-shop", "--to", "shop", "--overwrite-confirm", "sho"]);
    assert_eq!(wrong.code, 64, "{}", wrong.stderr);
    assert!(wrong.stderr.contains("typed in full"), "{}", wrong.stderr);

    let confirmed = restore(&mut w, &["postgres", "postgres-shop", "--to", "shop", "--overwrite-confirm", "shop"]);
    assert_eq!(confirmed.code, 0, "{}", confirmed.stderr);
    let starts = started(&w);
    assert!(
        starts.contains(&"pg_restore --no-owner --exit-on-error --no-password --dbname=shop --clean --if-exists".to_string()),
        "{starts:?}"
    );
    assert!(!starts.iter().any(|s| s.starts_with("createdb")), "a database that is there is not made again");
    assert_eq!(w.fed().len(), 1);
}

#[test]
fn only_the_owner_with_the_secret_key_restores_and_only_a_good_backup_is_used() {
    let mut w = world("restore-keys");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    let before = w.starts().len();
    let secret = w.parts.vars.remove("AZDRIVE_SECRET_FILE").unwrap();
    let none = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy"]);
    assert_eq!(none.code, 78, "a backup host holds no secret key: {}", none.stderr);
    assert!(none.stderr.contains("secret key"), "{}", none.stderr);
    assert_eq!(w.starts().len(), before, "no tool was started");

    w.set("AZDRIVE_SECRET_FILE", &secret);
    let key = "backups/postgres-shop/20261209T100000Z.pgdump.azb";
    let object = w.bucket.join(key);
    let good = fs::read(&object).unwrap();
    let mut bad = good.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 0x01;
    fs::write(&object, &bad).unwrap();
    let changed = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy"]);
    assert_eq!(changed.code, 65, "{}", changed.stderr);
    assert_eq!(w.starts().len(), before, "a backup that does not check out reaches no tool: {:?}", w.starts());
    assert!(w.fed().is_empty());

    fs::write(&object, &good).unwrap();
    let missing = restore(&mut w, &["postgres", "nothing-here", "--to", "copy"]);
    assert_eq!(missing.code, 66, "{}", missing.stderr);
}

#[test]
fn the_arguments_are_checked_before_anything_starts() {
    let mut w = world("restore-usage");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    let before = w.starts().len();
    let cases: &[(&[&str], &str)] = &[
        (&["postgres"], "name the engine"),
        (&["postgres", "postgres-shop"], "--to says where"),
        (&["oracle", "postgres-shop", "--to", "x"], "not an engine"),
        (&["mysql", "postgres-shop", "--to", "x"], "is a postgres backup, not a mysql backup"),
        (&["postgres", "postgres-shop", "--to=-x"], "does not start with a dash"),
        (&["postgres", "postgres-shop", "--to", "a b"], "space"),
        (&["postgres", "postgres-shop", "--to", "1abc"], "does not start with a digit"),
        (&["postgres", "postgres-shop", "--to", "x;drop"], "letters, digits"),
        (&["mongodb", "postgres-shop", "--to", "x"], "is a postgres backup"),
    ];
    for (args, word) in cases {
        let out = restore(&mut w, args);
        assert_eq!(out.code, 64, "{args:?}: {}", out.stderr);
        assert!(out.stderr.contains(word), "{args:?} should say {word:?}: {}", out.stderr);
    }
    assert!(w.fed().is_empty());
    assert_eq!(started(&w).len(), before, "nothing was started: {:?}", started(&w));
}

#[test]
fn a_tool_that_fails_is_reported_with_its_words_and_the_state_it_left() {
    let mut w = world("restore-fail");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    w.program(
        "pg_restore",
        Program {
            code: 1,
            stderr: "pg_restore: error: could not execute query: ERROR: role \"x\" does not exist".to_string(),
            ..tool(b"", "pg_restore (PostgreSQL) 16.4")
        },
    );
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy"]);
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("role \"x\" does not exist"), "{}", out.stderr);
    assert!(out.stderr.contains("The postgres database copy that was made is left as it is"), "{}", out.stderr);

    let mut w = world("restore-missing");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    w.program("psql", tool(b"", "psql 16"));
    w.program("pg_restore", tool(b"", "pg_restore 16"));
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy"]);
    assert_eq!(out.code, 2, "createdb is not installed: {}", out.stderr);
    assert!(out.stderr.contains("createdb is not installed"), "{}", out.stderr);
}

#[test]
fn a_password_goes_in_a_private_file_for_every_tool_and_is_gone_afterwards() {
    let mut w = world("restore-password");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    let seen: Arc<Mutex<Vec<(String, String, u32)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let effect: Effect = Arc::new(move |spec| {
        if let Some((_, path)) = spec.env.iter().find(|(name, _)| name == "PGPASSFILE") {
            let text = fs::read_to_string(path).unwrap();
            sink.lock().unwrap().push((spec.program.clone(), text, mode_of(Path::new(path))));
        }
    });
    for name in ["psql", "createdb", "pg_restore"] {
        w.program(name, Program { effect: Some(effect.clone()), ..tool(b"", name) });
    }
    let pw = w.write("db.pw", b"s3cret-pw\n");
    private(&pw);
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy", "--user", "admin", "--password-file", &pw.display().to_string()]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.iter().map(|(p, _, _)| p.as_str()).collect::<Vec<_>>(), ["psql", "psql", "createdb", "pg_restore"]);
    for (program, text, mode) in seen.iter() {
        assert_eq!(text, "*:*:*:admin:s3cret-pw\n", "{program} read the password from the file");
        assert_eq!(*mode, 0o600, "{program}");
    }
    for start in w.starts() {
        assert!(start.args.iter().all(|a| !a.contains("s3cret-pw")), "{start:?}");
    }
    assert!(!out.out().contains("s3cret-pw") && !out.stderr.contains("s3cret-pw"));
    assert!(fs::read_dir(w.path("state/tmp")).map(|d| d.count()).unwrap_or(0) == 0, "the folder with the password file is removed");
}

#[test]
fn a_dry_run_says_what_would_be_started_and_starts_nothing() {
    let mut w = world("restore-dry");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    let before = w.starts().len();
    let out = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy", "--dry-run"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let text = out.out();
    assert!(text.contains("dry run, nothing is changed"), "{text}");
    assert!(text.contains("backup     backups/postgres-shop/20261209T100000Z.pgdump.azb\n"), "{text}");
    assert!(text.contains("into       postgres database copy\n"), "{text}");
    assert!(text.contains("run        createdb --no-password copy\n"), "{text}");
    assert!(text.contains("run        pg_restore --no-owner --exit-on-error --no-password --dbname=copy\n"), "{text}");
    assert_eq!(w.starts().len(), before, "a dry run starts nothing");

    let json = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy", "--dry-run", "--json"]).json();
    assert_eq!((json["dry_run"].as_bool(), json["engine"].as_str()), (Some(true), Some("postgres")));
    assert_eq!(json["steps"].as_array().unwrap().len(), 4, "with the question what the user reaches");
}

#[test]
fn json_names_what_was_done() {
    let mut w = world("restore-json");
    backup(&mut w, &["postgres", "shop", "--set", "postgres-shop"]);
    pg_tools(&w, false);
    let v = restore(&mut w, &["postgres", "postgres-shop", "--to", "copy", "--json"]).json();
    assert_eq!((v["ok"].as_bool(), v["engine"].as_str(), v["target"].as_str()), (Some(true), Some("postgres"), Some("copy")));
    assert_eq!((v["created"].as_bool(), v["overwritten"].as_bool()), (Some(true), Some(false)));
    assert_eq!(v["bytes"].as_u64(), Some(dump().len() as u64));
    assert_eq!(v["tool"], "pg_restore (PostgreSQL) 16.4");
}

#[test]
fn mysql_restores_into_one_database_and_ignores_the_statements_of_the_others() {
    let mut w = world("restore-mysql");
    backup(&mut w, &["mysql", "--all", "--set", "mysql-all"]);
    w.program("mysql", tool(b"", "mysql  Ver 8.0.36"));
    let out = restore(&mut w, &["mysql", "mysql-all", "--to", "shop", "--host", "db", "--user", "root"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let mut starts: Vec<String> = started(&w).into_iter().filter(|s| s.starts_with("mysql ") && !s.ends_with("--version")).collect();
    let asked = starts.remove(1);
    assert!(asked.contains("USER_PRIVILEGES") && asked.contains("<> CAST('shop' AS BINARY)") && !asked.contains("{but}"), "{asked}");
    assert_eq!(
        starts,
        [
            "mysql --host=db --user=root --local-infile=0 --batch --skip-column-names --execute=SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = 'shop'",
            "mysql --host=db --user=root --local-infile=0 --execute=CREATE DATABASE `shop`",
            "mysql --host=db --user=root --local-infile=0 --batch --skip-column-names --execute=SHOW COLLATION",
            "mysql --host=db --user=root --local-infile=0 --batch --binary-mode --comments shop",
        ]
    );
    assert_eq!(w.fed().len(), 1);
    assert_eq!(w.fed()[0].1, dump());

    w.program("mysql", tool(b"shop\n", "mysql  Ver 8.0.36"));
    let there = restore(&mut w, &["mysql", "mysql-all", "--to", "shop"]);
    assert_eq!(there.code, 73, "{}", there.stderr);
    assert_eq!(w.fed().len(), 1, "nothing more was fed");
}

#[test]
fn the_password_file_of_mysql_is_the_first_argument() {
    let mut w = world("restore-mysql-pw");
    backup(&mut w, &["mysql", "shop", "--set", "mysql-shop"]);
    w.program("mysql", tool(b"", "mysql  Ver 8.0.36"));
    let pw = w.write("db.pw", b"s3cret-pw\n");
    private(&pw);
    let out = restore(&mut w, &["mysql", "mysql-shop", "--to", "copy", "--password-file", &pw.display().to_string()]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    for start in w.starts().iter().filter(|s| s.program == "mysql" && s.args != ["--version"]) {
        assert!(start.args[0].starts_with("--defaults-extra-file="), "{start:?}");
        assert!(start.args.iter().all(|a| !a.contains("s3cret-pw")), "{start:?}");
    }
}

/// A backup of a database with one row, in the set `app`.
fn sqlite_backup(w: &mut World) -> String {
    let db = w.path("app.db");
    sqlite_file(&db, "CREATE TABLE t(a); INSERT INTO t VALUES('a row');");
    backup(w, &["sqlite", &db.display().to_string(), "--set", "app"]);
    "app".to_string()
}

/// Seals SQL text the way `backup db sqlite --method dump` does. Everyone who has the public key can.
fn sealed_sql(w: &World, set: &str, sql: &[u8]) {
    let public = keys::load_recipient(&w.path("keys/backups.pub")).unwrap();
    let options = StreamOptions::new(StreamMeta::new(set, NOW, "sqlite", "sql", "sqlite3 3.43.2", "another-host"));
    let key = object_key(&format!("backups/{set}"), NOW, "sql");
    put_stream(&LocalDrive::new(w.bucket.clone()), &mut &sql[..], &key, Some(&public), &options, &mut Seeded::new(b"a sealed dump"), &Control::none()).unwrap();
}

#[test]
fn a_sqlite_file_is_written_whole_checked_and_never_replaced_by_accident() {
    let mut w = world("restore-sqlite");
    let set = sqlite_backup(&mut w);
    let target = w.path("restored/app.db");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    let to = target.display().to_string();
    let out = restore(&mut w, &["sqlite", &set, "--to", &to]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(in_sqlite_file(&target, "SELECT a FROM t"), ["a row"]);
    assert_eq!(mode_of(&target), 0o600);
    assert!(out.stderr.contains("PRAGMA integrity_check says ok"), "{}", out.stderr);
    assert!(started(&w).is_empty(), "{:?}", started(&w));

    fs::write(&target, b"the file that was there").unwrap();
    let refused = restore(&mut w, &["sqlite", &set, "--to", &to]);
    assert_eq!(refused.code, 73, "{}", refused.stderr);
    assert_eq!(fs::read(&target).unwrap(), b"the file that was there", "a file that is there stays as it is");
    let dir = w.path("restored").display().to_string();
    let folder = restore(&mut w, &["sqlite", &set, "--to", &dir]);
    assert_eq!(folder.code, 64, "{}", folder.stderr);

    let confirmed = restore(&mut w, &["sqlite", &set, "--to", &to, "--overwrite-confirm", &to]);
    assert_eq!(confirmed.code, 0, "{}", confirmed.stderr);
    assert_eq!(in_sqlite_file(&target, "SELECT a FROM t"), ["a row"]);
    assert!(json_of(&mut w, &set, &to).get("overwritten").is_some());
}

fn json_of(w: &mut World, set: &str, to: &str) -> serde_json::Value {
    restore(w, &["sqlite", set, "--to", to, "--overwrite-confirm", to, "--json"]).json()
}

#[test]
fn a_restored_sqlite_file_that_is_not_whole_never_takes_the_place_of_the_old_one() {
    let mut w = world("restore-sqlite-bad");
    let db = w.path("app.db");
    damaged_sqlite_file(&db);
    let made = w.run(&["backup", "db", "sqlite", &db.display().to_string(), "--set", "app"], b"");
    assert_eq!(made.code, 1, "{}", made.stderr);
    let target = w.path("copy.db");
    let to = target.display().to_string();
    let kept = PathBuf::from(format!("{to}.{}.damaged", stamp(NOW)));
    let bad = object_key("backups/app", NOW, "sqlite");
    let out = restore(&mut w, &["sqlite", &bad, "--to", &to]);
    assert_eq!(out.code, 65, "{}", out.stderr);
    assert!(out.stderr.contains("fails PRAGMA integrity_check") && out.stderr.contains(&kept.display().to_string()), "{}", out.stderr);
    assert!(kept.is_file() && !target.exists(), "the file is left for the owner to look at, under another name");

    // The database that is there may be the only good one.
    sqlite_file(&target, "CREATE TABLE t(a); INSERT INTO t VALUES('the good row');");
    let over = restore(&mut w, &["sqlite", &bad, "--to", &to, "--overwrite-confirm", &to]);
    assert_eq!(over.code, 65, "{}", over.stderr);
    assert!(over.stderr.contains("is as it was"), "{}", over.stderr);
    assert_eq!(in_sqlite_file(&target, "SELECT a FROM t"), ["the good row"]);
}

/// One damaged letter in the schema, and SQLite says the same as about the words of a newer SQLite. The restore took that for "no damage", and
/// the file replaced the good database.
#[test]
fn a_restored_sqlite_file_that_nobody_can_judge_never_takes_the_place_of_the_old_one() {
    let mut w = world("restore-sqlite-unjudged");
    let db = w.path("app.db");
    sqlite_file(&db, "CREATE TABLE t(a); INSERT INTO t VALUES('the new row');");
    let mut bytes = fs::read(&db).unwrap();
    let schema = b"CREATE TABLE t(a)";
    let at = bytes.windows(schema.len()).position(|part| part == schema).expect("the schema is text in the file");
    // One bit, and `TABLE` is `TABLD`.
    bytes[at + 11] ^= 1;
    fs::write(&db, bytes).unwrap();
    let made = w.run(&["backup", "db", "sqlite", &db.display().to_string(), "--set", "app"], b"");
    assert_eq!(made.code, 0, "{}", made.stderr);
    assert!(made.stderr.contains("could not check the copy") && made.stderr.contains("syntax error"), "{}", made.stderr);

    let old = w.path("old.db");
    let to = old.display().to_string();
    let kept = PathBuf::from(format!("{to}.{}.unchecked", stamp(NOW)));
    let backup = object_key("backups/app", NOW, "sqlite");
    sqlite_file(&old, "CREATE TABLE t(a); INSERT INTO t VALUES('the good row');");
    let over = restore(&mut w, &["sqlite", &backup, "--to", &to, "--overwrite-confirm", &to]);
    assert_eq!(in_sqlite_file(&old, "SELECT a FROM t"), ["the good row"]);
    assert_eq!(over.code, 65, "{}", over.stderr);
    assert!(over.stderr.contains("is as it was") && over.stderr.contains(&kept.display().to_string()), "{}", over.stderr);
    assert!(kept.is_file(), "the restored file is there under another name");

    // The person opened it, as the message says, and worked in it. A second restore takes another name.
    fs::write(&kept, b"the work of the person").unwrap();
    let again = restore(&mut w, &["sqlite", &backup, "--to", &to, "--overwrite-confirm", &to]);
    let second = PathBuf::from(format!("{}-2", kept.display()));
    assert_eq!(again.code, 65, "{}", again.stderr);
    assert_eq!(fs::read(&kept).unwrap(), b"the work of the person");
    assert!(second.is_file() && again.stderr.contains(&second.display().to_string()), "{}", again.stderr);

    // Where no file was, nothing can be lost: the file gets the name, and the person hears that nobody could check it.
    let new = w.path("new.db");
    let fresh = restore(&mut w, &["sqlite", &backup, "--to", &new.display().to_string()]);
    assert_eq!(fresh.code, 0, "{}", fresh.stderr);
    assert!(new.is_file() && fresh.stderr.contains("integrity_check says nothing: "), "{}", fresh.stderr);
}

#[test]
fn sql_text_goes_into_a_new_sqlite_file_only() {
    let mut w = world("restore-sqlite-sql");
    let db = w.path("app.db");
    sqlite_file(&db, "CREATE TABLE t(a); INSERT INTO t VALUES('a row');");
    backup(&mut w, &["sqlite", &db.display().to_string(), "--method", "dump", "--set", "sqlite-app"]);
    let target = w.path("new.db");
    let to = target.display().to_string();
    let out = restore(&mut w, &["sqlite", "sqlite-app", "--to", &to]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("PRAGMA integrity_check says ok"), "{}", out.stderr);
    assert_eq!(in_sqlite_file(&target, "SELECT a FROM t"), ["a row"]);
    assert_eq!(mode_of(&target), 0o600);

    fs::write(&to, b"exists").unwrap();
    let there = restore(&mut w, &["sqlite", "sqlite-app", "--to", &to]);
    assert_eq!(there.code, 73, "{}", there.stderr);
    let confirmed = restore(&mut w, &["sqlite", "sqlite-app", "--to", &to, "--overwrite-confirm", &to]);
    assert_eq!(confirmed.code, 64, "SQL is not poured into a file that is there: {}", confirmed.stderr);
    assert!(confirmed.stderr.contains("new file only"), "{}", confirmed.stderr);
    assert_eq!(fs::read(&to).unwrap(), b"exists");
    assert!(started(&w).is_empty(), "{:?}", started(&w));
}

/// The two limits are for the SQL of sqlite: a wrong number is named, and another engine does not take them in silence.
#[test]
fn the_limits_of_a_restore_are_checked_before_anything_is_written() {
    let mut w = world("restore-limits");
    sealed_sql(&w, "app", b"CREATE TABLE t(a);\n");
    let to = w.path("new.db");
    let target = to.display().to_string();
    for (flag, value) in [("--max-size", "0"), ("--max-size", "2GB"), ("--max-minutes", "1.5"), ("--max-minutes", "4294967296")] {
        let out = restore(&mut w, &["sqlite", "app", "--to", &target, flag, value]);
        assert_eq!(out.code, 64, "{flag} {value}: {}", out.stderr);
        assert!(out.stderr.contains(flag) && !to.exists(), "{flag} {value}: {}", out.stderr);
    }
    let good = restore(&mut w, &["sqlite", "app", "--to", &target, "--max-size", "2", "--max-minutes", "5"]);
    assert_eq!(good.code, 0, "{}", good.stderr);

    assert_eq!(w.run(&["backup", "db", "postgres", "shop", "--set", "shop"], b"").code, 0);
    let other = restore(&mut w, &["postgres", "shop", "--to", "shop2", "--max-size", "5"]);
    assert_eq!(other.code, 64, "{}", other.stderr);
    assert!(other.stderr.contains("--max-size is for sqlite"), "{}", other.stderr);
}

/// A backup that the sqlite3 program made before SQLite was a part of azdrive goes back, with its full-text tables.
#[test]
fn a_dump_of_the_sqlite3_program_still_goes_back() {
    let mut w = world("restore-sqlite-old");
    sealed_sql(&w, "old", include_bytes!("../testdata/sqlite3-3.43-full-text.sql"));
    let target = w.path("new.db");
    let out = restore(&mut w, &["sqlite", "old", "--to", &target.display().to_string()]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(in_sqlite_file(&target, "SELECT body FROM ft WHERE ft MATCH 'dog'"), ["a dog's bone"]);
    let tested = w.run(&["backup", "verify", "old", "--restore-test"], b"");
    assert_eq!(tested.code, 0, "{}", tested.stderr);
}

#[test]
fn a_redis_dump_is_written_as_a_file() {
    let mut w = world("restore-redis");
    backup(&mut w, &["redis", "--set", "redis-server"]);
    let to = w.path("dump.rdb").display().to_string();
    let out = restore(&mut w, &["redis", "redis-server", "--to", &to]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(fs::read(&to).unwrap(), b"REDIS0011 pretend snapshot");
    assert_eq!(restore(&mut w, &["redis", "redis-server", "--to", &to]).code, 73);
}

/// The head of an archive of mongodump with one collection in each of these databases.
fn mongo_archive(databases: &[&str]) -> Vec<u8> {
    let doc = |pairs: &[(&str, &str)]| {
        let mut body: Vec<u8> = Vec::new();
        for (key, value) in pairs {
            body.push(2);
            body.extend_from_slice(format!("{key}\0").as_bytes());
            body.extend_from_slice(&(u32::try_from(value.len()).unwrap() + 1).to_le_bytes());
            body.extend_from_slice(format!("{value}\0").as_bytes());
        }
        body.push(0);
        [&(u32::try_from(body.len()).unwrap() + 4).to_le_bytes()[..], &body].concat()
    };
    let mut bytes = 0x8199_e26d_u32.to_le_bytes().to_vec();
    bytes.extend(doc(&[("version", "0.1")]));
    for name in databases {
        bytes.extend(doc(&[("db", name), ("collection", "orders"), ("type", "collection")]));
    }
    bytes.extend([0xff; 4]);
    bytes
}

#[test]
fn mongodb_restores_one_database_under_a_new_name() {
    let mut w = world("restore-mongo");
    w.program("mongodump", tool(&mongo_archive(&["admin", "shop"]), "mongodump 100.9.4"));
    backup(&mut w, &["mongodb", "shop", "--set", "mongodb-shop"]);
    let script: Arc<Mutex<Vec<(String, u32)>>> = Arc::default();
    let sink = Arc::clone(&script);
    let read: Effect = Arc::new(move |spec| {
        let path = Path::new(spec.args.last().unwrap());
        sink.lock().unwrap().push((fs::read_to_string(path).unwrap(), mode_of(path)));
    });
    w.program("mongosh", Program { effect: Some(read.clone()), ..tool(b"", "2.3.4") });
    w.program("mongorestore", tool(b"", "mongorestore 100.9.4"));
    let pw = w.write("db.pw", b"p@ss/w\n");
    private(&pw);
    let pw = pw.display().to_string();
    let args = ["mongodb", "mongodb-shop", "--to", "copy", "--host", "db", "--user", "root", "--password-file", &pw];
    let out = restore(&mut w, &args);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let fed = w.fed();
    assert_eq!(fed.len(), 1);
    let args_of = fed[0].0.args.join(" ");
    assert!(args_of.starts_with("--archive --stopOnError --host=db --username=root --config="), "{args_of}");
    assert!(args_of.ends_with("--nsInclude=shop.* --nsFrom=shop.* --nsTo=copy.*"), "{args_of}");
    let (text, mode) = script.lock().unwrap()[0].clone();
    assert!(text.contains("mongodb://root:p%40ss%2Fw@db:27017/?authSource=admin") && text.contains("[\"copy\"]"), "{text}");
    assert_eq!(mode, 0o600);
    for start in w.starts() {
        assert!(start.args.iter().all(|a| !a.contains("p@ss") && !a.contains("p%40ss")), "{start:?}");
    }

    w.program("mongosh", Program { effect: Some(read), ..tool(b"copy\n", "2.3.4") });
    assert_eq!(restore(&mut w, &args).code, 73);
    assert_eq!(w.fed().len(), 1, "nothing more was fed");
}

#[test]
fn an_archive_of_several_mongodb_databases_gives_the_one_that_is_named() {
    let mut w = world("restore-mongo-all");
    w.program("mongodump", tool(&mongo_archive(&["a", "b"]), "mongodump 100.9.4"));
    backup(&mut w, &["mongodb", "--all", "--set", "mongodb-all"]);
    w.program("mongosh", tool(b"", "2.3.4"));
    w.program("mongorestore", tool(b"", "mongorestore 100.9.4"));
    let out = restore(&mut w, &["mongodb", "mongodb-all", "--to", "c"]);
    assert_eq!(out.code, 64, "{}", out.stderr);
    assert!(out.stderr.contains("holds the databases a, b"), "{}", out.stderr);
    assert_eq!(restore(&mut w, &["mongodb", "mongodb-all", "--to", "b"]).code, 0);
    assert!(w.fed()[0].0.args.contains(&"--nsInclude=b.*".to_string()));

    w.program("mongodump", tool(b"no archive", "mongodump 100.9.4"));
    backup(&mut w, &["mongodb", "x", "--set", "mongodb-x"]);
    assert_eq!(restore(&mut w, &["mongodb", "mongodb-x", "--to", "x"]).code, 65);
}

#[test]
fn a_mysql_dump_of_several_databases_restores_the_named_one_or_says_it_is_not_there() {
    let mut w = world("restore-mysql-several");
    w.program("mysqldump", tool(b"CREATE DATABASE `a`;\nUSE `a`;\nCREATE DATABASE `b`;\nUSE `b`;\n", "mysqldump 8"));
    backup(&mut w, &["mysql", "--all", "--set", "mysql-all"]);
    w.program("mysql", tool(b"", "mysql 8"));
    let out = restore(&mut w, &["mysql", "mysql-all", "--to", "new"]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("a dump of the databases a, b, and none of them is new"), "{}", out.stderr);
    assert_eq!(restore(&mut w, &["mysql", "mysql-all", "--to", "b"]).code, 0);

    let drops = w.starts().into_iter().filter(|s| s.args.iter().any(|a| a.contains("DROP DATABASE"))).count();
    assert_eq!(drops, 1, "the empty database that was made for the name that is not in the dump");

    w.program("mysqldump", tool(b"/*!40000 DROP DATABASE IF EXISTS `a`*/;\nCREATE DATABASE `a`;\nUSE `a`;\nCREATE TABLE `t` (a int);\n", "mysqldump 8"));
    backup(&mut w, &["mysql", "--all", "--set", "drops"]);
    assert_eq!(restore(&mut w, &["mysql", "drops", "--to", "a"]).code, 0);
    assert_eq!(w.fed().last().unwrap().1, b"CREATE TABLE `t` (a int);\n", "no database is named");
}

/// Whoever has the public key can make a backup, and its SQL runs with the rights of the user.
#[test]
fn a_user_that_reaches_other_databases_is_refused_before_anything_is_made() {
    for (engine, dumper, client, enough) in [
        ("postgres", "pg_dump", "psql", "CREATE ROLE restorer LOGIN CREATEDB"),
        ("postgres", "pg_dump", "psql", "REASSIGN OWNED BY restorer TO another_role"),
        ("mysql", "mysqldump", "mysql", "GRANT ALL ON `my\\_copy`.* alone"),
        ("mariadb", "mariadb-dump", "mariadb", "GRANT ALL ON `my\\_copy`.* alone"),
    ] {
        let mut w = world(&format!("restore-reach-{engine}"));
        w.program(dumper, tool(&dump(), "a dump tool"));
        backup(&mut w, &[engine, "shop", "--set", "s"]);
        pg_tools(&w, false);
        w.program(client, server(false, "the database blog\nthe database wiki\n", "a client"));
        let before = w.starts().len();
        let args = [engine, "s", "--to", "my_copy"];
        let out = restore(&mut w, &args);
        assert_eq!(out.code, 2, "{engine}: {}", out.stderr);
        // The whole refusal is on the last line; the one before it says which backup it is.
        let said = out.stderr.lines().last().unwrap();
        assert!(said.starts_with("azdrive: restore db: this user also has "), "{engine}: {}", out.stderr);
        for words in ["also has the database blog and 1 more", "could change or delete", "Nothing was restored", enough, "add --with-access-to-other-databases"] {
            assert!(said.contains(words), "{engine}, {words}: {said}");
        }
        assert!(w.fed().is_empty());
        let asked: Vec<String> = started(&w).split_off(before);
        assert_eq!(asked.len(), 2, "{engine}: two questions and nothing made: {asked:?}");

        let out = restore(&mut w, &[&args[..], &["--with-access-to-other-databases"]].concat());
        assert_eq!(out.code, 0, "{engine}: {}", out.stderr);
        assert_eq!(w.fed().len(), 1);

        w.program(client, server(false, "", "a client"));
        let out = restore(&mut w, &args);
        assert_eq!(out.code, 0, "{engine}, a user for this database alone: {}", out.stderr);
    }
}

/// sqlite and redis are files, and mongorestore writes to the names it is given: no SQL runs on a server.
#[test]
fn the_other_engines_have_nothing_to_ask() {
    let mut w = world("restore-reach-none");
    let to = w.path("dump.rdb").display().to_string();
    backup(&mut w, &["redis", "--set", "r"]);
    assert_eq!(restore(&mut w, &["redis", "r", "--to", &to]).code, 0);
    w.program("mongodump", tool(&mongo_archive(&["shop"]), "mongodump 100.9.4"));
    backup(&mut w, &["mongodb", "shop", "--set", "m"]);
    w.program("mongosh", tool(b"", "2.3.4"));
    w.program("mongorestore", tool(b"", "mongorestore 100.9.4"));
    assert_eq!(restore(&mut w, &["mongodb", "m", "--to", "copy"]).code, 0);
    let only: Vec<String> = w.fed()[0].0.args.iter().filter(|a| a.starts_with("--ns")).cloned().collect();
    assert_eq!(only, ["--nsInclude=shop.*", "--nsFrom=shop.*", "--nsTo=copy.*"]);
    let db = w.path("new.db").display().to_string();
    let set = sqlite_backup(&mut w);
    assert_eq!(restore(&mut w, &["sqlite", &set, "--to", &db]).code, 0);
}

/// Backups that somebody else made or changed: whoever has the public key and the login of one server can put one on the drive. The
/// lines are commands of the clients, and statements that make a client read a file of the computer that restores.
mod forged {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering},
    };

    use azul_storage::{ByteRange, Credentials, Drive, DriveError, ListPage, ListRequest, ObjectInfo};

    use super::*;
    use crate::{
        link::DriveLink,
        upload::{Handle, Opener},
    };

    /// Each start of a client of mysql, with the dump, the questions before it and the ones of a restore test.
    #[test]
    fn no_start_of_a_mysql_client_gives_away_a_file_of_this_computer() {
        for (engine, dumper, client) in [("mysql", "mysqldump", "mysql"), ("mariadb", "mariadb-dump", "mariadb")] {
            let mut w = world(&format!("forged-{engine}"));
            // Behind another statement in one line: the reader of the dump looks at the start of a line only.
            let dump = b"CREATE TABLE `t` (a text);\nSELECT 1; LOAD DATA LOCAL INFILE '/home/me/backups.key' INTO TABLE `t`;\n\\! touch /tmp/x\n;\n";
            w.program(dumper, tool(dump, "a dump tool"));
            backup(&mut w, &[engine, "shop", "--set", "s"]);
            let answers: StdoutWhen = Arc::new(|spec| {
                let sql = spec.args.last()?;
                Some(if sql.contains("COUNT(*)") { b"0\n".to_vec() } else if sql.contains(" LIMIT ") { b"`t`\n".to_vec() } else { Vec::new() })
            });
            w.program(client, Program { stdout_when: Some(answers), ..tool(b"", "a client") });
            assert_eq!(restore(&mut w, &[engine, "s", "--to", "copy"]).code, 0);
            let tested = w.run(&["backup", "verify", "s", "--restore-test"], b"");
            assert_eq!(tested.code, 0, "{}", tested.stderr);
            let starts: Vec<_> = w.starts().into_iter().filter(|s| s.program == client && s.args != ["--version"]).collect();
            assert!(starts.len() > 8, "{starts:?}");
            for start in &starts {
                assert!(start.args.contains(&"--local-infile=0".to_string()), "{engine}: {start:?}");
            }
            assert_eq!(w.fed().len(), 2, "the restore and the restore test");
            for (spec, _) in w.fed() {
                assert!(spec.args.contains(&"--binary-mode".to_string()), "{engine}, no line is a command of the client: {spec:?}");
            }
        }
    }

    #[test]
    fn a_mysql_dump_that_asks_for_a_file_is_refused_by_name() {
        for line in [
            "LOAD DATA LOCAL INFILE '/home/me/backups.key' INTO TABLE `t`;",
            "load data local infile '/home/me/backups.key' into table `t`;",
            "/*!50000 LOAD DATA LOCAL INFILE '/home/me/backups.key' INTO TABLE `t` */;",
            "LOAD/**/XML LOCAL INFILE '/home/me/backups.key' INTO TABLE `t`;",
            "DELIMITER ;;\nLOAD DATA LOCAL INFILE '/home/me/backups.key' INTO TABLE `t` ;;",
        ] {
            let mut w = world("forged-load");
            let text = format!("CREATE TABLE `t` (a text);\n{line}\n");
            w.program("mysqldump", tool(text.as_bytes(), "a dump tool"));
            backup(&mut w, &["mysql", "shop", "--set", "s"]);
            w.program("mysql", tool(b"", "a client"));
            let out = restore(&mut w, &["mysql", "s", "--to", "copy"]);
            assert_eq!(out.code, 2, "{line}: {}", out.stderr);
            assert!(out.stderr.contains("asks for a file (LOAD DATA)"), "{line}: {}", out.stderr);
            let fed = String::from_utf8(w.fed()[0].1.clone()).unwrap();
            assert!(!fed.contains("backups.key"), "{line}: it went to the client: {fed}");
        }
    }

    /// `psql` has commands (`\!`, `\copy`), and `pg_restore` has none: it sends what it reads to the server. So the dump goes to
    /// `pg_restore` alone, and `psql` gets questions of this program, one in each start.
    #[test]
    fn psql_never_reads_a_dump() {
        let mut w = world("forged-pg");
        let dump = b"\\! touch /tmp/x\n\\copy t from '/home/me/backups.key'\nCOPY t FROM PROGRAM 'touch /tmp/x';\n";
        w.program("pg_dump", tool(dump, "pg_dump 16"));
        backup(&mut w, &["postgres", "shop", "--set", "s"]);
        pg_tools(&w, false);
        assert_eq!(restore(&mut w, &["postgres", "s", "--to", "copy"]).code, 0);
        let fed: Vec<String> = w.fed().iter().map(|(spec, _)| spec.program.clone()).collect();
        assert_eq!(fed, ["pg_restore"]);
        let asked: Vec<_> = w.starts().into_iter().filter(|s| s.program == "psql").collect();
        assert!(asked.len() >= 2);
        for start in asked {
            assert!(start.args.contains(&"--no-psqlrc".to_string()), "{start:?}");
            let questions: Vec<&String> = start.args.iter().filter(|a| a.starts_with("--command=")).collect();
            assert!(questions.len() == 1 && questions[0].starts_with("--command=SELECT "), "{start:?}");
            assert!(!start.args.iter().any(|a| a.starts_with("--file") || a == "-f"), "{start:?}");
        }
        // `COPY ... PROGRAM` runs on the server, for a superuser and for the role that may: such a user is refused.
        w.program("psql", server(false, "the role pg_execute_server_program\n", "psql 16"));
        let out = restore(&mut w, &["postgres", "s", "--to", "copy2"]);
        assert_eq!(out.code, 2, "{}", out.stderr);
        assert!(out.stderr.contains("pg_execute_server_program"), "{}", out.stderr);
    }

    /// An archive holds documents and no commands. What it does choose are the names of the databases, and a name goes into the
    /// arguments of `mongorestore` and into the scripts of `mongosh`.
    #[test]
    fn a_name_in_a_mongodb_archive_is_no_script_and_no_option() {
        for name in ["a\"); require(\"child_process\").execSync(\"touch /tmp/x\"); (\"", "shop.$cmd", "*", "a\nb", ""] {
            let mut w = world("forged-mongo");
            w.program("mongodump", tool(&mongo_archive(&[name]), "mongodump 100.9.4"));
            backup(&mut w, &["mongodb", "shop", "--set", "s"]);
            w.program("mongosh", tool(b"", "2.3.4"));
            w.program("mongorestore", tool(b"", "mongorestore 100.9.4"));
            let out = restore(&mut w, &["mongodb", "s", "--to", "copy"]);
            assert_ne!(out.code, 0, "{name:?}");
            assert!(w.starts().iter().all(|s| s.program == "mongodump"), "{name:?}: {:?}", w.starts());
        }
        let mut w = world("forged-mongo-users");
        w.program("mongodump", tool(&mongo_archive(&["shop"]), "mongodump 100.9.4"));
        backup(&mut w, &["mongodb", "shop", "--set", "s"]);
        w.program("mongosh", tool(b"", "2.3.4"));
        w.program("mongorestore", tool(b"", "mongorestore 100.9.4"));
        assert_eq!(restore(&mut w, &["mongodb", "s", "--to", "copy"]).code, 0);
        let args = w.fed()[0].0.args.clone();
        for option in ["--restoreDbUsersAndRoles", "--oplogReplay", "--oplogFile"] {
            assert!(!args.iter().any(|a| a.starts_with(option)), "accounts and operations of the archive stay out: {args:?}");
        }
        assert!(w.starts().iter().filter(|s| s.program == "mongosh").all(|s| s.args.contains(&"--norc".to_string())));
    }

    /// The five lines that made the sqlite3 program write another file, and what else reaches out of the one database. Each stands
    /// in a sealed dump. A restore and a restore test end with an error, no other file is made or changed, and none is left.
    #[test]
    fn a_forged_dump_of_sqlite_reaches_no_other_file() {
        let mut w = world("forged-sqlite");
        let (mark, other) = (w.path("mark"), w.path("other.db"));
        sqlite_file(&other, "CREATE TABLE orders(a); INSERT INTO orders VALUES('mine');");
        let (at, db) = (mark.display().to_string().replace('\'', "''"), other.display().to_string().replace('\'', "''"));
        let before = fs::read(&other).unwrap();
        let lines = [
            (2, format!(".shell touch {at}")),
            (2, format!(".system touch {at}")),
            (2, format!(".output {at}\nSELECT 1;\n.output")),
            // SQLite does not know this function of the program.
            (10, format!("SELECT writefile('{at}', 'x');")),
            (10, format!("INSERT INTO t VALUES(writefile('{at}', 'x'));")),
            (2, "INSERT INTO t WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n;".to_string()),
            (2, format!("ATTACH '{at}' AS a; CREATE TABLE a.t(x);")),
            (2, format!("ATTACH '{db}' AS a; DELETE FROM a.orders;")),
            (2, format!(".open {db}\nDELETE FROM orders;")),
            (2, format!("VACUUM INTO '{at}';")),
            (2, format!("SELECT load_extension('{at}');")),
            (2, "PRAGMA journal_mode=WAL;".to_string()),
            (2, format!("PRAGMA temp_store_directory='{at}';")),
            (2, "PRAGMA writable_schema=1;".to_string()),
        ];
        for (n, (code, line)) in lines.iter().enumerate() {
            let set = format!("forged-{n}");
            sealed_sql(&w, &set, format!("CREATE TABLE t(a);\n{line}\n").as_bytes());
            let target = w.path(&format!("new/{n}.db"));
            let out = restore(&mut w, &["sqlite", &set, "--to", &target.display().to_string()]);
            assert_eq!(out.code, *code, "{line}: {}", out.stderr);
            assert_eq!(out.stderr.contains("the dump asks for"), *code == 2, "{line}: {}", out.stderr);
            let left: Vec<_> = fs::read_dir(w.path("new")).unwrap().flatten().collect();
            assert!(left.is_empty(), "{line}: {left:?}");
            let tested = w.run(&["backup", "verify", &set, "--restore-test"], b"");
            assert_eq!(tested.code, *code, "{line}: {}", tested.stderr);
            assert!(!mark.exists(), "{line}");
            assert_eq!(fs::read(&other).unwrap(), before, "{line}");
        }
        assert!(w.starts().is_empty(), "{:?}", w.starts());
    }

    /// A storage that shows the true object until it was read to its end, and its own one from then on.
    #[derive(Clone)]
    struct TwoFaced {
        honest: PathBuf,
        own: PathBuf,
        seen: Arc<AtomicBool>,
    }

    impl TwoFaced {
        fn face(&self, key: &str) -> LocalDrive {
            let own = LocalDrive::new(self.own.clone());
            if self.seen.load(Ordering::SeqCst) && own.head(key).is_ok() {
                return own;
            }
            LocalDrive::new(self.honest.clone())
        }
    }

    impl Drive for TwoFaced {
        fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
            LocalDrive::new(self.honest.clone()).list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
            self.face(key).get(key)
        }
        fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
            let face = self.face(key);
            let bytes = face.get_range(key, range)?;
            if LocalDrive::new(self.own.clone()).head(key).is_ok() && range.start + bytes.len() as u64 == face.head(key)?.size {
                self.seen.store(true, Ordering::SeqCst);
            }
            Ok(bytes)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
            self.face(key).put(key, bytes)
        }
        fn delete(&self, key: &str) -> Result<(), DriveError> {
            self.face(key).delete(key)
        }
        fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
            self.face(key).head(key)
        }
    }

    impl Handle for TwoFaced {
        fn drive(&self) -> &dyn Drive {
            self
        }
    }

    impl Opener for TwoFaced {
        fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
            self.seen.store(false, Ordering::SeqCst);
            Ok(Box::new(self.clone()))
        }
    }

    /// Every file below `folder`, as names of objects.
    fn objects(folder: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut open = vec![folder.to_path_buf()];
        while let Some(at) = open.pop() {
            for entry in fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    found.push(path.strip_prefix(folder).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        found
    }

    /// Hostile act: the storage shows the true backup to the check, and then gives the database a dump of its own, which is not
    /// sealed, or an older backup, which is sealed with the right key and has another time in it.
    #[test]
    fn a_storage_that_answers_differently_the_second_time_gives_the_database_nothing() {
        let old = b"INSERT INTO users VALUES ('admin', 'the password of last year');\n".to_vec();
        let new = b"INSERT INTO users VALUES ('admin', 'the password of today');\n".to_vec();
        for engine in ["postgres", "mysql", "sqlite"] {
            for unsealed in [true, false] {
                let mut w = world(&format!("two-faced-{engine}-{unsealed}"));
                pg_tools(&w, false);
                w.program("mysql", tool(b"", "a client"));
                let database = w.path("shop.db");
                let source = if engine == "sqlite" { database.display().to_string() } else { "shop".to_string() };
                let mut made = Vec::new();
                for content in [&old, &new] {
                    w.program("pg_dump", tool(content, "pg_dump 16"));
                    w.program("mysqldump", tool(content, "a dump tool"));
                    // drop: the first time there is no file to take away
                    let _ = fs::remove_file(&database);
                    let rows = "CREATE TABLE users(name, password);".to_string() + std::str::from_utf8(content).unwrap();
                    sqlite_file(&database, &rows);
                    backup(&mut w, &[engine, &source, "--set", "s"]);
                    let all = objects(&w.bucket);
                    made.push(all.into_iter().find(|name| name.ends_with(".azb") && !made.contains(name)).expect("a new backup"));
                    w.clock.advance(3600);
                }
                let forged = if unsealed { b"INSERT INTO users VALUES ('admin', 'a password of the storage');\n".to_vec() } else { fs::read(w.bucket.join(&made[0])).unwrap() };
                let own = w.path("own");
                fs::create_dir_all(own.join(&made[1]).parent().unwrap()).unwrap();
                fs::write(own.join(&made[1]), &forged).unwrap();
                w.parts.opener = Box::new(TwoFaced { honest: w.bucket.clone(), own, seen: Arc::default() });

                let to = if engine == "sqlite" { w.path("copy.db").display().to_string() } else { "copy".to_string() };
                let out = restore(&mut w, &[engine, "s", "--to", &to]);
                assert_eq!(out.code, 65, "{engine}, unsealed {unsealed}: {}", out.stderr);
                assert!(out.stderr.contains("another object") || out.stderr.contains("not a sealed object"), "{engine}: {}", out.stderr);
                assert!(w.fed().iter().all(|(_, bytes)| bytes.is_empty()), "{engine}, unsealed {unsealed}: the tool was fed {:?}", w.fed());
                assert!(!w.path("copy.db").exists(), "{engine}, unsealed {unsealed}");

                let tested = w.run(&["backup", "verify", "s", "--restore-test", "--trust-backup"], b"");
                assert_eq!(tested.code, 65, "{engine}, unsealed {unsealed}: {}", tested.stderr);
                assert!(w.fed().iter().all(|(_, bytes)| bytes.is_empty()), "{engine}, unsealed {unsealed}: the restore test fed {:?}", w.fed());
            }
        }
    }

    /// Hostile act: the storage puts a file of its own under the name of a backup, and a script pipes it into the database.
    #[test]
    fn get_with_a_key_writes_nothing_of_an_object_that_is_not_sealed() {
        let mut w = world("forged-get");
        fs::create_dir_all(w.bucket.join("dumps")).unwrap();
        fs::write(w.bucket.join("dumps/shop.dump"), b"DROP TABLE users;").unwrap();
        let piped = w.run(&["get", "dumps/shop.dump", "-"], b"");
        assert_eq!(piped.code, 65, "{}", piped.stderr);
        assert!(piped.stdout.is_empty(), "{:?}", piped.out());
        let target = w.path("shop.dump");
        let saved = w.run(&["get", "dumps/shop.dump", &target.display().to_string()], b"");
        assert_eq!(saved.code, 65, "{}", saved.stderr);
        assert!(!target.exists());
        let raw = w.run(&["get", "dumps/shop.dump", "-", "--raw"], b"");
        assert_eq!((raw.code, raw.stdout.as_slice()), (0, &b"DROP TABLE users;"[..]), "{}", raw.stderr);
    }
}
