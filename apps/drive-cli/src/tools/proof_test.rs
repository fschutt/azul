//! `backup verify --restore-test` with pretend tools: what is started, in which order, and that the
//! scratch database goes away. The real databases are in testbeds/restore.sh.

use std::{fs, sync::Arc};

use crate::tools_harness::{sqlite_file, Effect, Out, Program, StdoutWhen, World};

fn tool(stdout: &[u8], version: &str) -> Program {
    Program {
        stdout: stdout.to_vec(),
        version: version.to_string(),
        ..Program::default()
    }
}

fn world(name: &str, engine: &str, dump: Program, program: &str) -> World {
    let mut w = World::new(name);
    w.keygen("backups");
    w.program(program, dump);
    let mut args = vec!["backup", "db", engine];
    if engine != "redis" {
        args.push("shop");
    }
    args.extend_from_slice(&["--set", "s"]);
    let out = w.run(&args, b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    w
}

fn test(w: &mut World, more: &[&str]) -> Out {
    let mut args = vec!["backup", "verify", "s", "--restore-test"];
    args.extend_from_slice(more);
    w.run(&args, b"")
}

/// The starts after the backup, with the random part of the scratch name taken out.
fn started(w: &World) -> Vec<String> {
    let all: Vec<String> = w.starts().iter().skip(1).map(|s| format!("{} {}", s.program, s.args.join(" "))).collect();
    let tag = all.iter().find_map(|s| {
        let at = s.find("azdrive_test_20261209t100000z_")?;
        s.get(at..at + 38).map(str::to_string)
    });
    all.iter().map(|s| tag.as_ref().map_or_else(|| s.clone(), |t| s.replace(t.as_str(), "SCRATCH"))).collect()
}

/// A pretend server: what it says to the question what the user reaches, to the question for the
/// tables, and to the question for the rows.
fn answers(reach: &'static str, tables: &'static str, rows: &'static str) -> StdoutWhen {
    Arc::new(move |spec| {
        let sql = spec.args.last()?;
        let text = if sql.contains("pg_has_role") || sql.contains("USER_PRIVILEGES") {
            reach
        } else if sql.contains("COUNT(*)") {
            rows
        } else if sql.contains(" LIMIT ") {
            tables
        } else {
            ""
        };
        Some(text.as_bytes().to_vec())
    })
}

fn postgres(name: &str) -> World {
    let w = world(name, "postgres", tool(b"PGDMP pretend", "pg_dump 16"), "pg_dump");
    w.program("psql", Program { stdout_when: Some(answers("", "public.a\npublic.b\n", "3\n")), ..tool(b"", "psql 16") });
    for name in ["createdb", "dropdb", "pg_restore"] {
        w.program(name, tool(b"", &format!("{name} 16")));
    }
    w
}

#[test]
fn postgres_goes_into_a_scratch_database_that_is_counted_and_dropped() {
    let mut w = postgres("proof-pg");
    let out = test(&mut w, &["--host", "db", "--user", "t", "--json"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let proof = &out.json()["restore_test"];
    assert_eq!((proof["things"].as_str(), proof["count"].as_u64(), proof["rows"].as_u64()), (Some("tables"), Some(2), Some(3)), "{proof}");
    let starts = started(&w);
    assert!(starts[0].starts_with("psql ") && starts[0].contains("--dbname=postgres --command=SELECT 'the powers of a superuser'"), "{starts:?}");
    assert_eq!(starts[1], "createdb --no-password --host=db --username=t SCRATCH");
    assert_eq!(
        starts[2],
        "pg_restore --no-privileges --no-publications --no-subscriptions --no-owner --exit-on-error --no-password --dbname=SCRATCH --host=db --username=t"
    );
    assert!(starts[3].contains("--dbname=SCRATCH") && starts[3].ends_with("LIMIT 100 OFFSET 0"), "{starts:?}");
    assert!(starts[4].ends_with("--command=SELECT (SELECT COUNT(*) FROM public.a) + (SELECT COUNT(*) FROM public.b)"), "{starts:?}");
    assert_eq!(starts[5], "dropdb --no-password --if-exists --host=db --username=t SCRATCH");
    assert_eq!(starts.len(), 6);
}

#[test]
fn a_user_that_reaches_more_than_scratch_databases_is_refused_before_anything_is_made() {
    let mut w = postgres("proof-pg-power");
    w.program("psql", Program { stdout_when: Some(answers("the powers of a superuser\nthe database shop\n", "a\n", "3\n")), ..tool(b"", "psql 16") });
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("this one has the powers of a superuser and 1 more") && out.stderr.contains("--trust-backup"), "{}", out.stderr);
    assert_eq!(started(&w).len(), 1, "only the question: {:?}", started(&w));
    assert!(w.fed().is_empty());
    let out = test(&mut w, &["--trust-backup"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
}

#[test]
fn a_backup_that_goes_back_with_fewer_tables_fails() {
    let dump = b"CREATE TABLE `a` (b int);\nCREATE TABLE `c` (b int);\n";
    let mut w = world("proof-fewer", "mysql", tool(dump, "mysqldump 8"), "mysqldump");
    w.program("mysql", Program { stdout_when: Some(answers("", "`a`\n", "5\n")), ..tool(b"", "mysql 8") });
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 65, "{}", out.stderr);
    assert!(out.stderr.contains("the backup holds 2 tables and 1 came back"), "{}", out.stderr);
    assert!(started(&w).last().unwrap().contains("DROP DATABASE"));
}

#[test]
fn a_scratch_database_is_dropped_when_the_restore_fails_and_named_when_it_stays() {
    let mut w = postgres("proof-pg-fails");
    w.program("pg_restore", Program { code: 1, stderr: "pg_restore: error: broken".to_string(), ..tool(b"", "pg_restore 16") });
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("pg_restore: error: broken"), "{}", out.stderr);
    assert!(started(&w).last().unwrap().starts_with("dropdb "), "{:?}", started(&w));

    let mut w = postgres("proof-pg-stays");
    w.program("dropdb", Program { code: 1, ..tool(b"", "dropdb 16") });
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("the scratch database azdrive_test_20261209t100000z_"), "{}", out.stderr);
}

#[test]
fn a_backup_that_goes_back_empty_proves_nothing() {
    let mut w = postgres("proof-pg-empty");
    w.program("psql", Program { stdout_when: Some(answers("", "", "")), ..tool(b"", "psql 16") });
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 65, "{}", out.stderr);
    assert!(out.stderr.contains("Is it the database you meant?"), "{}", out.stderr);
}

#[test]
fn mysql_names_no_database_of_the_dump() {
    let dump = b"CREATE DATABASE `shop`;\nUSE `shop`;\nCREATE TABLE `a` (b int);\n/*!50001 CREATE ALGORITHM=UNDEFINED */\n/*!50001 VIEW `v` AS select 1 */;\n";
    let mut w = world("proof-mysql", "mysql", tool(dump, "mysqldump 8"), "mysqldump");
    // The scratch database itself stays empty, and the one of the dump has the table.
    let by_name: StdoutWhen = Arc::new(|spec| {
        let sql = spec.args.last()?;
        let own = spec.args.iter().any(|a| a.starts_with("--database=") && a.ends_with("_1"));
        Some(if sql.contains("COUNT(*)") { b"5\n".to_vec() } else if own && sql.contains(" LIMIT ") { b"`a`\n".to_vec() } else { Vec::new() })
    });
    w.program("mysql", Program { stdout_when: Some(by_name), ..tool(b"", "mysql 8") });
    let out = test(&mut w, &["--json"]);
    assert_eq!(out.code, 0, "{} {}", out.out(), out.stderr);
    let proof = &out.json()["restore_test"];
    assert_eq!((proof["count"].as_u64(), proof["rows"].as_u64(), proof["left_out"].as_u64()), (Some(1), Some(5), Some(1)), "{proof}");
    let fed = String::from_utf8(w.fed()[0].1.clone()).unwrap();
    assert!(!fed.contains("`shop`") && !fed.contains("VIEW") && fed.contains("CREATE DATABASE `azdrive_test_20261209t100000z_"), "{fed}");
    let starts = started(&w);
    assert!(starts.iter().any(|s| s.ends_with("--batch --binary-mode --comments SCRATCH")), "{starts:?}");
    let drops: Vec<&String> = starts.iter().filter(|s| s.contains("DROP DATABASE")).collect();
    assert_eq!(drops.len(), 2, "the scratch database and the one of the dump: {starts:?}");
    assert!(drops[0].ends_with("`SCRATCH`") && drops[1].ends_with("`SCRATCH_1`"), "{drops:?}");
}

#[test]
fn redis_starts_a_server_of_its_own() {
    let write: Effect = Arc::new(|spec| {
        if let Some(at) = spec.args.iter().position(|a| a == "--rdb") {
            fs::write(&spec.args[at + 1], b"REDIS0011 pretend").unwrap();
        }
    });
    let mut w = world("proof-redis", "redis", Program { effect: Some(write), ..tool(b"", "redis-cli 7") }, "redis-cli");
    let missing = test(&mut w, &[]);
    assert_eq!(missing.code, 2, "{}", missing.stderr);
    w.program("redis-server", tool(b"", "Redis server v=7"));
    w.program("redis-cli", tool(b"PONG", "redis-cli 7"));
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 65, "a server without a key: {}", out.stderr);
    let server = w.starts().into_iter().find(|s| s.program == "redis-server").unwrap();
    assert_eq!(server.args[..2], ["--port", "0"], "no port is opened");
}

#[test]
fn a_backup_of_a_command_cannot_be_tested() {
    let mut w = World::new("proof-command");
    w.keygen("backups");
    w.program("tar", tool(b"bytes", "tar 1"));
    assert_eq!(w.run(&["backup", "command", "--set", "s", "--", "tar", "-c"], b"").code, 0);
    let out = test(&mut w, &[]);
    assert_eq!(out.code, 64, "{}", out.stderr);
}

/// SQLite counts the rows of a table whose collation it lacks, and cannot check them: the test called such a
/// backup proven.
#[test]
fn a_sqlite_backup_that_nobody_could_check_is_not_called_proven() {
    let mut w = World::new("proof-sqlite-unchecked");
    w.keygen("backups");
    let db = w.path("app.db");
    let schema = "CREATE TABLE t(a TEXT COLLATE nocase, b, c, d); INSERT INTO t VALUES('x', 1, 2, 3); CREATE INDEX i ON t(a);";
    sqlite_file(&db, schema);
    let path = db.display().to_string();
    assert_eq!(w.run(&["backup", "db", "sqlite", &path, "--set", "s"], b"").code, 0);
    let whole = test(&mut w, &["--json"]);
    assert_eq!(whole.code, 0, "{}", whole.stderr);
    assert!(whole.json()["restore_test"]["not_checked"].is_null(), "{}", whole.json());

    sqlite_file(&db, "PRAGMA writable_schema=ON; UPDATE sqlite_schema SET sql = replace(sql, 'COLLATE nocase', 'COLLATE icu_root');");
    w.clock.set(crate::tools_harness::NOW + 60);
    assert_eq!(w.run(&["backup", "db", "sqlite", &path, "--set", "s"], b"").code, 0);
    let out = test(&mut w, &["--json"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let proof = &out.json()["restore_test"];
    assert_eq!(proof["rows"].as_u64(), Some(1), "{proof}");
    assert!(proof["not_checked"].as_str().is_some_and(|why| why.contains("no such collation")), "{proof}");
    let told = test(&mut w, &[]);
    assert!(told.stderr.contains("could not say whether the database is whole"), "{}", told.stderr);
}
