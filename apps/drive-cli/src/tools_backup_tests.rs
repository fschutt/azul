//! `backup db`, `backup command`, `backup list`, `backup prune`, `backup verify` and `backup run`
//! through the program's own entry: a folder as the drive, pretend dump tools, a fixed clock.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use azul_storage::verbs::retention::object_key;
use serde_json::Value;

use crate::{
    tools::proc::ProcSpec,
    tools_harness::{mode_of, Effect, Program, World, NOW},
};

const DAY: u64 = 86_400;

/// The variables a pretend program was started with.
type Env = Vec<(String, String)>;

fn dump() -> Vec<u8> {
    let mut data = Vec::new();
    for row in 0..4000u32 {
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

fn failing(code: i32, stdout: &[u8], stderr: &str) -> Program {
    Program {
        stdout: stdout.to_vec(),
        code,
        stderr: stderr.to_string(),
        ..Program::default()
    }
}

fn shell() -> &'static str {
    if cfg!(windows) {
        "cmd"
    } else {
        "/bin/sh"
    }
}

/// A world with a login and a key pair, and `pg_dump` that prints [`dump`].
fn world(name: &str) -> World {
    let mut w = World::new(name);
    w.keygen("backups");
    w.program("pg_dump", tool(&dump(), "pg_dump (PostgreSQL) 16.4"));
    w
}

/// The files below a folder, as `a/b/c` paths, sorted, without the drive's own `.azlin/` files.
fn files_under(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                // The drive's own files are not backups, and the records beside them have tests of their own.
                if !name.starts_with(".azlin/") && !name.ends_with(".by") {
                    out.push(name);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn status_of(w: &World, set: &str) -> Value {
    let text = fs::read_to_string(w.path(&format!("state/status/{set}.json"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn object(set: &str, at: u64, kind: &str) -> String {
    object_key(&format!("backups/{set}"), at, kind)
}

fn text_of(path: &Path) -> String {
    path.display().to_string()
}

fn now(w: &World) -> u64 {
    use crate::time::Clock;
    w.clock.now()
}

fn work_dirs_left(w: &World) -> usize {
    fs::read_dir(w.path("state/tmp")).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn a_postgres_dump_is_sealed_named_and_noted() {
    let mut w = world("backup-pg");
    let data = dump();
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--user", "shop"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.is_empty(), "the answer is on stderr");
    assert!(out.stderr.contains("backup db postgres-shop: backups/postgres-shop/20261209T100000Z.pgdump.azb"), "{}", out.stderr);
    assert!(out.stderr.contains("sealed to key"), "{}", out.stderr);

    let key = "backups/postgres-shop/20261209T100000Z.pgdump.azb";
    assert_eq!(object("postgres-shop", NOW, "pgdump"), key);
    let stored = fs::read(w.bucket.join(key)).unwrap();
    assert_eq!(&stored[..4], b"AZBK");
    assert!(stored.len() < data.len() / 3, "compressed before it is sealed");
    assert!(!stored.windows(16).any(|part| part == &data[..16]), "the plain dump is not in the object");
    assert_eq!(files_under(&w.bucket), [key], "one object and nothing else");

    let starts = w.starts();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].program, "pg_dump");
    assert_eq!(
        starts[0].args,
        ["--format=custom", "--no-password", "--dbname=shop", "--username=shop"]
    );
    assert!(starts[0].env.is_empty());

    let status = status_of(&w, "postgres-shop");
    assert_eq!(status["ok"], true);
    assert_eq!(status["engine"], "postgres");
    assert_eq!(status["kind"], "pgdump");
    assert_eq!(status["tool"], "pg_dump (PostgreSQL) 16.4");
    assert_eq!(status["key"], key);
    assert_eq!(status["bytes"], data.len());
    assert_eq!(status["last_success"], NOW);
    assert_eq!(status["code"], Value::Null);

    let back = w.run(&["get", key, "-", "--json"], b"");
    assert_eq!(back.code, 0, "{}", back.stderr);
    assert_eq!(back.stdout, data, "what comes back is what pg_dump printed");
    let summary: Value = serde_json::from_str(back.stderr.trim()).unwrap();
    assert_eq!(summary["meta"]["set"], "postgres-shop");
    assert_eq!(summary["meta"]["engine"], "postgres");
    assert_eq!(summary["meta"]["tool"], "pg_dump (PostgreSQL) 16.4");
    assert_eq!(summary["meta"]["host"], "db1");
}

#[test]
fn json_and_quiet() {
    let mut w = world("backup-json");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--json"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.is_empty(), "{}", out.stderr);
    let v = out.json();
    assert_eq!(v["ok"], true);
    assert_eq!(v["command"], "backup db");
    assert_eq!(v["engine"], "postgres");
    assert_eq!(v["set"], "postgres-shop");
    assert_eq!(v["kind"], "pgdump");
    assert_eq!(v["key"], "backups/postgres-shop/20261209T100000Z.pgdump.azb");
    assert_eq!(v["bytes"], dump().len());
    assert!(v["stored"].as_u64().unwrap() > 0);
    assert_eq!(v["sha256"].as_str().unwrap().len(), 64);
    assert!(!v["key_id"].as_str().unwrap().is_empty());
    assert_eq!(v["pruned"], Value::Null);

    let mut w = world("backup-quiet");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--quiet"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{}", out.stderr);
}

#[test]
fn the_backup_host_needs_no_secret_key() {
    let mut w = world("backup-public-only");
    w.parts.vars.remove("AZDRIVE_SECRET_FILE");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 0, "a host with the public key makes backups: {}", out.stderr);

    let verify = w.run(&["backup", "verify", "postgres-shop"], b"");
    assert_eq!(verify.code, 78, "{}", verify.stderr);
    assert!(verify.stderr.contains("needs the secret key"), "{}", verify.stderr);
    let get = w.run(&["get", "backups/postgres-shop/20261209T100000Z.pgdump.azb", "-"], b"");
    assert_eq!(get.code, 77, "without the secret key nothing is read: {}", get.stderr);
    assert!(get.stdout.is_empty());
}

#[test]
fn without_a_public_key_nothing_is_made() {
    let mut w = world("backup-no-recipient");
    w.parts.vars.remove("AZDRIVE_RECIPIENT");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 78, "{}", out.stderr);
    assert!(w.starts().is_empty(), "the dump tool is not started when nothing could seal it");
    assert!(files_under(&w.bucket).is_empty());
}

#[cfg(unix)]
#[test]
fn a_password_is_a_private_file_and_is_gone_afterwards() {
    let mut w = world("backup-password");
    let seen: Arc<Mutex<Vec<(String, u32)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let effect: Effect = Arc::new(move |spec| {
        let path = spec.env.iter().find(|(name, _)| name == "PGPASSFILE").map(|(_, v)| v.clone()).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        sink.lock().unwrap().push((text, mode_of(Path::new(&path))));
    });
    w.program(
        "pg_dump",
        Program {
            effect: Some(effect),
            ..tool(&dump(), "pg_dump 16")
        },
    );
    let pw = w.write("db.pw", b"s3cret-pw\n");
    perm_600(&pw);
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--user", "shop", "--password-file", &text_of(&pw), "--json"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "*:*:*:shop:s3cret-pw\n", "the tool read the password from the file");
    assert_eq!(seen[0].1, 0o600);
    let start = &w.starts()[0];
    assert!(start.args.iter().all(|a| !a.contains("s3cret-pw")), "{:?}", start.args);
    assert_eq!(start.env.len(), 1);
    assert_eq!(start.env[0].0, "PGPASSFILE");
    assert!(!out.out().contains("s3cret-pw") && !out.stderr.contains("s3cret-pw"));
    assert_eq!(work_dirs_left(&w), 0, "the folder of the run, with the password file in it, is removed");
    assert!(!files_under(&w.path("state")).iter().any(|f| f.contains("pgpass")));
}

#[cfg(unix)]
fn perm_600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_password_file_others_can_read_is_refused() {
    let mut w = world("backup-password-open");
    let pw = w.write("open.pw", b"s3cret-pw\n");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--password-file", &text_of(&pw)], b"");
    assert_eq!(out.code, 78, "{}", out.stderr);
    assert!(out.stderr.contains("chmod 600"), "{}", out.stderr);
    assert!(!out.stderr.contains("s3cret-pw"));
    assert!(w.starts().is_empty());
    assert!(files_under(&w.bucket).is_empty());

    perm_600(&pw);
    fs::write(&pw, b"two\nlines\n").unwrap();
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--password-file", &text_of(&pw)], b"");
    assert_eq!(out.code, 78, "{}", out.stderr);
    assert!(out.stderr.contains("one line"), "{}", out.stderr);
    assert!(!out.stderr.contains("lines"), "the content of the file is never shown: {}", out.stderr);
}

#[test]
fn a_password_after_the_double_dash_is_refused_before_anything_starts() {
    let mut w = world("backup-password-arg");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--", "--password=abc"], b"");
    assert_eq!(out.code, 64, "{}", out.stderr);
    assert!(out.stderr.contains("never put on a command line"), "{}", out.stderr);
    assert!(!out.stderr.contains("abc"));
    assert!(w.starts().is_empty());
    let json = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--json", "--", "--password=abc"], b"");
    assert_eq!(json.code, 64);
    assert_eq!(json.json()["code"], "password-on-command-line");
}

#[test]
fn a_tool_that_fails_leaves_no_object() {
    let mut w = world("backup-tool-fails");
    w.program("pg_dump", failing(1, b"-- half a dump\n", "pg_dump: error: connection to server at \"db\" failed"));
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(
        out.stderr.contains("pg_dump ended with status 1: pg_dump: error: connection to server at \"db\" failed"),
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("Nothing was uploaded"), "{}", out.stderr);
    assert!(files_under(&w.bucket).is_empty(), "{:?}", files_under(&w.bucket));

    let status = status_of(&w, "postgres-shop");
    assert_eq!(status["ok"], false);
    assert_eq!(status["code"], "tool-failed");
    assert_eq!(status["last_success"], Value::Null);
    assert_eq!(status["key"], Value::Null);
}

#[test]
fn a_tool_that_is_not_installed_is_a_refusal_that_says_what_to_do() {
    let mut w = world("backup-tool-missing");
    w.runner.table.lock().unwrap().clear();
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("pg_dump is not installed or not on PATH"), "{}", out.stderr);
    assert!(files_under(&w.bucket).is_empty());
    assert_eq!(status_of(&w, "postgres-shop")["code"], "tool-missing");
}

#[test]
fn a_dump_of_nothing_is_not_kept() {
    let mut w = world("backup-empty");
    w.program("pg_dump", tool(b"", "pg_dump 16"));
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("printed nothing"), "{}", out.stderr);
    assert!(files_under(&w.bucket).is_empty(), "{:?}", files_under(&w.bucket));
    assert_eq!(status_of(&w, "postgres-shop")["code"], "empty-dump");
}

fn sqlite_tool(w: &World, content: &'static [u8]) {
    let effect: Effect = Arc::new(move |spec| {
        // The second start asks whether the copy is whole.
        if let Some(command) = spec.args.iter().find(|a| a.starts_with(".backup '")) {
            let path = command.trim_start_matches(".backup '").trim_end_matches('\'');
            fs::write(path, content).unwrap();
        }
    });
    w.program(
        "sqlite3",
        Program {
            effect: Some(effect),
            ..tool(b"ok\n", "3.45.1 2024-01-30")
        },
    );
}

#[test]
fn sqlite_is_a_copy_of_the_file_the_tool_wrote() {
    let mut w = world("backup-sqlite");
    sqlite_tool(&w, b"SQLite format 3\0 pretend pages pretend pages pretend pages");
    let db = w.write("app.db", b"the live file");
    let out = w.run(&["backup", "db", "sqlite", &text_of(&db), "--set", "app"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let key = object("app", NOW, "sqlite");
    assert_eq!(files_under(&w.bucket), std::slice::from_ref(&key));
    let back = w.run(&["get", &key, "-"], b"");
    assert_eq!(back.stdout, b"SQLite format 3\0 pretend pages pretend pages pretend pages");
    assert_eq!(work_dirs_left(&w), 0, "the copy the tool wrote is removed");
    assert_eq!(fs::read(&db).unwrap(), b"the live file", "the live database is only read");
    let args = &w.starts()[0].args;
    assert_eq!(&args[..3], ["-readonly", "-bail", &text_of(&db)]);
    assert_eq!(status_of(&w, "app")["tool"], "3.45.1 2024-01-30");
}

#[test]
fn sqlite_as_sql_text_streams_from_the_tool() {
    let mut w = world("backup-sqlite-dump");
    w.program("sqlite3", tool(b"BEGIN TRANSACTION;\nCREATE TABLE t(a);\nCOMMIT;\n", "3.45.1"));
    let db = w.write("app.db", b"x");
    let out = w.run(&["backup", "db", "sqlite", &text_of(&db), "--method", "dump", "--set", "sqlite-app"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let key = object("sqlite-app", NOW, "sql");
    assert_eq!(files_under(&w.bucket), std::slice::from_ref(&key));
    assert_eq!(w.run(&["get", &key, "-"], b"").stdout, b"BEGIN TRANSACTION;\nCREATE TABLE t(a);\nCOMMIT;\n");
    assert_eq!(w.starts()[0].args.last().unwrap(), ".dump");

    let bad = w.run(&["backup", "db", "sqlite", &text_of(&db), "--method", "copy"], b"");
    assert_eq!(bad.code, 64, "{}", bad.stderr);
}

#[test]
fn the_other_engines_start_their_own_tools() {
    let mut w = world("backup-engines");
    w.program("mysqldump", tool(b"-- MySQL dump\nCREATE TABLE t (a int);\n", "mysqldump  Ver 8.0.36"));
    w.program("mongodump", tool(b"mongo archive bytes", "mongodump version: 100.9.4"));
    let rdb: Arc<dyn Fn(&ProcSpec) + Send + Sync> = Arc::new(|spec: &ProcSpec| {
        let at = spec.args.iter().position(|a| a == "--rdb").unwrap();
        fs::write(&spec.args[at + 1], b"REDIS0011 pretend snapshot").unwrap();
    });
    w.program("redis-cli", Program { effect: Some(rdb), ..tool(b"", "redis-cli 7.2.4") });

    let mysql = w.run(&["backup", "db", "mysql", "--all", "--host", "db.internal", "--set", "mysql-all"], b"");
    assert_eq!(mysql.code, 0, "{}", mysql.stderr);
    let mongo = w.run(&["backup", "db", "mongodb", "shop", "--set", "mongodb-shop"], b"");
    assert_eq!(mongo.code, 0, "{}", mongo.stderr);
    let redis = w.run(&["backup", "db", "redis", "--set", "redis-server"], b"");
    assert_eq!(redis.code, 0, "{}", redis.stderr);
    assert_eq!(
        files_under(&w.bucket),
        [
            object("mongodb-shop", NOW, "archive"),
            object("mysql-all", NOW, "sql"),
            object("redis-server", NOW, "rdb"),
        ]
    );
    let back = w.run(&["get", &object("redis-server", NOW, "rdb"), "-"], b"");
    assert_eq!(back.stdout, b"REDIS0011 pretend snapshot");
    let mysql_start = w.starts().into_iter().find(|s| s.program == "mysqldump").unwrap();
    assert!(mysql_start.args.contains(&"--single-transaction".to_string()));
    assert!(mysql_start.args.contains(&"--all-databases".to_string()));
    assert!(mysql_start.args.contains(&"--host=db.internal".to_string()));
}

#[test]
fn a_command_is_a_backup_too() {
    let mut w = world("backup-command");
    w.program("tar", tool(b"pretend tar bytes pretend tar bytes pretend tar bytes", ""));
    let out = w.run(&["backup", "command", "--set", "www", "--kind", "tar", "--", "tar", "-c", "."], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    let key = object("www", NOW, "tar");
    assert_eq!(files_under(&w.bucket), std::slice::from_ref(&key));
    assert_eq!(w.starts()[0].program, "tar");
    assert_eq!(w.starts()[0].args, ["-c", "."]);
    let back = w.run(&["get", &key, "-", "--json"], b"");
    assert_eq!(back.stdout, b"pretend tar bytes pretend tar bytes pretend tar bytes");
    let summary: Value = serde_json::from_str(back.stderr.trim()).unwrap();
    assert_eq!(summary["meta"]["engine"], "command");
    assert_eq!(summary["meta"]["kind"], "tar");
    assert_eq!(status_of(&w, "www")["tool"], "tar", "a command has no version to ask, its name is the tool");
}

#[test]
fn a_command_that_does_not_exist_is_a_refusal() {
    let mut w = world("backup-command-missing");
    let out = w.run(&["backup", "command", "--set", "x", "--", "no-such-tool", "--flag"], b"");
    assert_eq!(out.code, 2, "{}", out.stderr);
    assert!(out.stderr.contains("no-such-tool is not installed"), "{}", out.stderr);
}

#[test]
fn the_arguments_are_checked_before_anything_starts() {
    let mut w = world("backup-usage");
    let cases: &[(&[&str], &str)] = &[
        (&["backup", "command", "--", "tar"], "--set NAME is needed"),
        (&["backup", "command", "--set", "x"], "after --"),
        (&["backup", "command", "tar", "--set", "x"], "after --"),
        (&["backup", "command", "--set", "x", "--kind", "TAR", "--", "tar"], "--kind"),
        (&["backup", "command", "--set", "a/b", "--", "tar"], "not a name for a set"),
        (&["backup", "command", "--set", ".hidden", "--", "tar"], "not a name for a set"),
        (&["backup", "db"], "name the engine"),
        (&["backup", "db", "oracle", "x"], "is not an engine this version knows"),
        (&["backup", "db", "postgres"], "name the database"),
        (&["backup", "db", "postgres", "shop", "--keep-daily", "0"], "--keep-daily takes a whole number"),
        (&["backup", "db", "postgres", "shop", "--keep-last", "many"], "--keep-last takes a whole number"),
        (&["backup", "db", "postgres", "shop", "--port", "0"], "--port"),
        (&["backup", "db", "postgres", "-rf"], "unknown flag -rf"),
        (&["backup", "db", "postgres", "shop", "--folder", "/"], "--folder"),
        (&["backup", "prune", "x"], "at least one rule"),
        (&["backup", "list"], "name the set"),
        (&["backup", "status", "x"], "takes no arguments"),
        (&["backup", "verify"], "name the set"),
        (&["backup", "run"], "name the set"),
        (&["backup"], "unknown command"),
    ];
    for (args, word) in cases {
        let out = w.run(args, b"");
        assert_eq!(out.code, 64, "{args:?}: {}", out.stderr);
        assert!(out.stderr.contains(word), "{args:?} should say {word:?}: {}", out.stderr);
    }
    assert!(w.starts().is_empty(), "no tool was started: {:?}", w.starts());
    assert!(files_under(&w.bucket).is_empty());
}

fn generator(w: &World) {
    w.program("gen", tool(b"a line of the log\na line of the log\n", ""));
}

fn run_three(w: &mut World, extra: &[&str]) -> Vec<String> {
    let mut keys = Vec::new();
    for day in 0..3 {
        let mut args = vec!["backup", "command", "--set", "logs"];
        args.extend_from_slice(extra);
        args.extend_from_slice(&["--", "gen"]);
        let out = w.run(&args, b"");
        assert_eq!(out.code, 0, "day {day}: {}", out.stderr);
        keys.push(object("logs", now(w), "raw"));
        w.clock.advance(DAY);
    }
    keys
}

#[test]
fn the_keep_rules_remove_old_backups_after_a_run_and_only_those_this_program_made() {
    let mut w = world("backup-retention");
    generator(&w);
    fs::create_dir_all(w.bucket.join("backups/logs")).unwrap();
    fs::write(w.bucket.join("backups/logs/notes.txt"), b"a note").unwrap();
    let lookalike = "backups/logs/20200101T000000Z.raw.azb";
    fs::write(w.bucket.join(lookalike), b"has the name, is not a backup").unwrap();

    let mut keys = Vec::new();
    for day in 0..3 {
        let out = w.run(&["backup", "command", "--set", "logs", "--keep-last", "2", "--", "gen"], b"");
        assert_eq!(out.code, 0, "day {day}: {}", out.stderr);
        keys.push(object("logs", now(&w), "raw"));
        if day == 2 {
            assert!(out.stderr.contains("retention: kept 2, removed 1"), "{}", out.stderr);
        }
        w.clock.advance(DAY);
    }
    let left = files_under(&w.bucket);
    assert!(!left.contains(&keys[0]), "the oldest of the three is gone: {left:?}");
    assert!(left.contains(&keys[1]) && left.contains(&keys[2]), "{left:?}");
    assert!(left.contains(&"backups/logs/notes.txt".to_string()), "a file that is not a backup stays");
    assert!(left.contains(&lookalike.to_string()), "a file with a backup's name and no backup in it stays");

    let status = status_of(&w, "logs");
    assert_eq!(status["pruned"], 1);
    assert_eq!(status["kept"], 2);
}

#[test]
fn a_run_without_rules_removes_nothing() {
    let mut w = world("backup-no-rules");
    generator(&w);
    let keys = run_three(&mut w, &[]);
    let left = files_under(&w.bucket);
    assert!(keys.iter().all(|k| left.contains(k)), "{left:?}");
    let out = w.run(&["backup", "command", "--set", "logs", "--json", "--", "gen"], b"");
    assert_eq!(out.json()["pruned"], Value::Null);
}

#[test]
fn list_shows_the_newest_first_and_prune_has_a_dry_run() {
    let mut w = world("backup-list-prune");
    generator(&w);
    let keys = run_three(&mut w, &[]);

    let list = w.run(&["backup", "list", "logs"], b"");
    assert_eq!(list.code, 0, "{}", list.stderr);
    let text = list.out();
    let at: Vec<usize> = keys.iter().map(|k| text.find(k.as_str()).unwrap_or_else(|| panic!("{k} in {text}"))).collect();
    assert!(at[2] < at[1] && at[1] < at[0], "newest first: {text}");

    let json = w.run(&["backup", "list", "logs", "--json"], b"");
    let lines = json.json_lines();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["key"], keys[2].as_str());
    assert_eq!(lines[0]["kind"], "raw");
    assert!(lines[0]["size"].as_u64().unwrap() > 0);
    assert_eq!(lines[0]["created"], NOW + 2 * DAY);

    let dry = w.run(&["backup", "prune", "logs", "--keep-last", "1", "--dry-run"], b"");
    assert_eq!(dry.code, 0, "{}", dry.stderr);
    assert!(dry.stderr.contains("would remove") && dry.stderr.contains("kept 1, would remove 2"), "{}", dry.stderr);
    assert_eq!(files_under(&w.bucket).len(), 3, "a dry run removes nothing");

    let real = w.run(&["backup", "prune", "logs", "--keep-last", "1"], b"");
    assert_eq!(real.code, 0, "{}", real.stderr);
    assert!(real.stderr.contains("kept 1, removed 2"), "{}", real.stderr);
    assert_eq!(files_under(&w.bucket), [keys[2].clone()]);

    let none = w.run(&["backup", "list", "nothing-here"], b"");
    assert_eq!(none.code, 0, "{}", none.stderr);
    assert!(none.stdout.is_empty());
}

#[test]
fn the_daily_rule_keeps_the_newest_of_each_of_the_last_days() {
    let mut w = world("backup-rules");
    generator(&w);
    for _ in 0..10 {
        let out = w.run(&["backup", "command", "--set", "logs", "--", "gen"], b"");
        assert_eq!(out.code, 0, "{}", out.stderr);
        w.clock.advance(DAY);
    }
    let out = w.run(&["backup", "prune", "logs", "--keep-daily", "3", "--json"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(files_under(&w.bucket).len(), 3, "three days, three backups");
    let report = out.json();
    assert_eq!(report["ok"], true);
    assert_eq!(report["report"]["kept"].as_array().unwrap().len(), 3);
    assert_eq!(report["report"]["pruned"].as_array().unwrap().len(), 7);
}

#[test]
fn verify_opens_the_newest_backup_with_the_secret_key() {
    let mut w = world("backup-verify");
    generator(&w);
    let keys = run_three(&mut w, &[]);
    let out = w.run(&["backup", "verify", "logs"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains(&keys[2]) && out.stderr.contains("sha256"), "{}", out.stderr);
    assert!(out.stderr.contains("UTC by gen"), "{}", out.stderr);

    let json = w.run(&["backup", "verify", "logs", "--json"], b"");
    let v = json.json();
    assert_eq!(v["ok"], true);
    assert_eq!(v["report"]["name_matches"], true);

    let by_key = w.run(&["backup", "verify", &keys[0]], b"");
    assert_eq!(by_key.code, 0, "{}", by_key.stderr);
    assert!(by_key.stderr.contains(&keys[0]));

    let none = w.run(&["backup", "verify", "nothing-here"], b"");
    assert_eq!(none.code, 66, "{}", none.stderr);
}

#[test]
fn verify_notices_a_wrong_key_a_changed_object_and_a_renamed_one() {
    let mut w = world("backup-verify-bad");
    generator(&w);
    let keys = run_three(&mut w, &[]);
    let newest = w.bucket.join(&keys[2]);
    let good = fs::read(&newest).unwrap();

    let secret = w.parts.vars.get("AZDRIVE_SECRET_FILE").cloned().unwrap();
    w.keygen("other");
    let wrong = w.run(&["backup", "verify", "logs"], b"");
    assert_eq!(wrong.code, 77, "another key does not open it: {}", wrong.stderr);
    w.set("AZDRIVE_SECRET_FILE", &secret);

    let mut bad = good.clone();
    let middle = bad.len() / 2;
    bad[middle] ^= 0x01;
    fs::write(&newest, &bad).unwrap();
    let changed = w.run(&["backup", "verify", "logs"], b"");
    assert_eq!(changed.code, 65, "{}", changed.stderr);
    fs::write(&newest, &good).unwrap();
    assert_eq!(w.run(&["backup", "verify", "logs"], b"").code, 0);

    let renamed = "backups/logs/20190101T000000Z.raw.azb";
    fs::write(w.bucket.join(renamed), &good).unwrap();
    let out = w.run(&["backup", "verify", renamed], b"");
    assert_eq!(out.code, 65, "a backup under another name is not the backup of that name: {}", out.stderr);
    assert!(out.stderr.contains("backup verify:"), "{}", out.stderr);
}

#[test]
fn a_failing_pre_hook_stops_the_backup() {
    let mut w = world("backup-pre-hook");
    generator(&w);
    w.program(shell(), failing(1, b"", "mount: /backup: no such device"));
    let out = w.run(&["backup", "command", "--set", "s", "--pre", "mount /backup", "--", "gen"], b"");
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("the pre hook ended with status 1: mount: /backup: no such device"), "{}", out.stderr);
    let starts = w.starts();
    assert_eq!(starts.len(), 1, "only the hook was started: {starts:?}");
    assert_eq!(starts[0].program, shell());
    assert!(starts[0].args.contains(&"mount /backup".to_string()));
    assert!(files_under(&w.bucket).is_empty());
    assert_eq!(status_of(&w, "s")["code"], "hook-failed");
}

#[test]
fn the_post_hook_learns_how_it_went_and_a_failure_of_it_leaves_the_backup_there() {
    let mut w = world("backup-post-hook");
    generator(&w);
    let seen: Arc<Mutex<Vec<Env>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let effect: Effect = Arc::new(move |spec| sink.lock().unwrap().push(spec.env.clone()));
    w.program(shell(), Program { effect: Some(effect), ..Program::default() });

    let ok = w.run(&["backup", "command", "--set", "s", "--post", "notify.sh", "--", "gen"], b"");
    assert_eq!(ok.code, 0, "{}", ok.stderr);
    w.clock.advance(30);
    w.program("gen", failing(1, b"x", "gen: broke"));
    let failed = w.run(&["backup", "command", "--set", "s", "--post", "notify.sh", "--", "gen"], b"");
    assert_eq!(failed.code, 10, "{}", failed.stderr);

    let seen = seen.lock().unwrap();
    let pair = |env: &Env, name: &str| env.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone());
    assert_eq!(pair(&seen[0], "AZDRIVE_BACKUP_STATUS").as_deref(), Some("ok"));
    assert_eq!(pair(&seen[0], "AZDRIVE_BACKUP_SET").as_deref(), Some("s"));
    assert_eq!(pair(&seen[0], "AZDRIVE_BACKUP_KEY"), Some(object("s", NOW, "raw")));
    assert_eq!(pair(&seen[1], "AZDRIVE_BACKUP_STATUS").as_deref(), Some("failed"));
    assert_eq!(pair(&seen[1], "AZDRIVE_BACKUP_KEY").as_deref(), Some(""));
    drop(seen);

    w.program(shell(), failing(3, b"", "notify: no network"));
    w.program("gen", tool(b"log\n", ""));
    w.clock.advance(60);
    let warned = w.run(&["backup", "command", "--set", "s", "--post", "notify.sh", "--", "gen"], b"");
    assert_eq!(warned.code, 1, "whoever watches the job learns it: {}", warned.stderr);
    assert!(warned.stderr.contains("warning: the post hook ended with status 3: notify: no network"), "{}", warned.stderr);
    assert!(files_under(&w.bucket).contains(&object("s", NOW + 90, "raw")), "it does not undo a backup");
}

#[test]
fn the_monitoring_service_is_pinged_at_start_and_end_and_the_url_never_shows() {
    let mut w = world("backup-ping");
    let base = "https://hc.example/9f1c-secret-uuid";
    w.set("AZDRIVE_PING_URL", base);
    let ok = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop", "--json"], b"");
    assert_eq!(ok.code, 0, "{}", ok.stderr);
    assert_eq!(w.pings(), [(format!("{base}/start"), String::new()), (base.to_string(), String::new())]);

    w.clock.advance(30);
    w.program("pg_dump", failing(1, b"x", "pg_dump: error: no route to host"));
    let bad = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(bad.code, 10);
    let pings = w.pings();
    assert_eq!(pings[2].0, format!("{base}/start"));
    assert_eq!(pings[3], (format!("{base}/fail"), "postgres-shop: tool-failed".to_string()));
    assert!(!bad.stderr.contains("secret-uuid") && !bad.out().contains("secret-uuid"));
}

#[test]
fn a_ping_that_does_not_go_through_never_fails_a_backup() {
    let mut w = world("backup-ping-fails");
    let base = "https://hc.example/9f1c-secret-uuid";
    w.set("AZDRIVE_PING_URL", base);
    *w.pinger.fail.lock().unwrap() = true;
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("warning: the ping did not go through"), "{}", out.stderr);
    assert!(!out.stderr.contains("secret-uuid"), "the URL is a secret: {}", out.stderr);
    assert_eq!(files_under(&w.bucket).len(), 1);
}

#[test]
fn a_ping_url_that_is_not_https_is_not_used() {
    let mut w = world("backup-ping-http");
    w.set("AZDRIVE_PING_URL", "http://hc.example/plain");
    let out = w.run(&["backup", "db", "postgres", "shop", "--set", "postgres-shop"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("is not an https URL"), "{}", out.stderr);
    assert!(!out.stderr.contains("hc.example"));
    assert!(w.pings().is_empty());
}

#[test]
fn the_prometheus_file_keeps_the_time_of_the_last_good_run() {
    let mut w = world("backup-prom");
    generator(&w);
    let dir = text_of(&w.path("prom"));
    w.set("AZDRIVE_PROM_DIR", &dir);
    assert_eq!(w.run(&["backup", "command", "--set", "s", "--", "gen"], b"").code, 0);
    let file = w.path("prom/azdrive-s.prom");
    let good = fs::read_to_string(&file).unwrap();
    assert!(good.contains("azdrive_backup_success{set=\"s\",engine=\"command\"} 1\n"), "{good}");
    assert!(good.contains(&format!("azdrive_backup_last_success_timestamp_seconds{{set=\"s\",engine=\"command\"}} {NOW}\n")), "{good}");
    assert_eq!(mode_of(&file), 0o644, "the node exporter reads it as another user");

    w.clock.advance(3600);
    w.program("gen", failing(1, b"", "gen: broke"));
    assert_eq!(w.run(&["backup", "command", "--set", "s", "--", "gen"], b"").code, 10);
    let bad = fs::read_to_string(&file).unwrap();
    assert!(bad.contains("azdrive_backup_success{set=\"s\",engine=\"command\"} 0\n"), "{bad}");
    assert!(bad.contains(&format!("azdrive_backup_last_success_timestamp_seconds{{set=\"s\",engine=\"command\"}} {NOW}\n")), "{bad}");
    assert!(bad.contains(&format!("azdrive_backup_last_run_timestamp_seconds{{set=\"s\",engine=\"command\"}} {}\n", NOW + 3600)), "{bad}");
    let flag = w.run(&["backup", "command", "--set", "s2", "--prom-dir", &text_of(&w.path("prom2")), "--", "gen"], b"");
    assert_eq!(flag.code, 10);
    assert!(w.path("prom2/azdrive-s2.prom").is_file(), "the flag works like the variable, and a failed run is written too");
}

fn job(w: &World, name: &str, text: &str) -> PathBuf {
    w.write(&format!("home/.config/azdrive/jobs/{name}.job"), text.as_bytes())
}

#[test]
fn a_saved_job_runs_the_same_backup() {
    let mut w = world("backup-job");
    generator(&w);
    job(&w, "nightly", "# the nightly log backup\nbackup\ncommand\n--set\nnightly\n\n--keep-last\n3\n--\ngen\n");
    let out = w.run(&["backup", "run", "nightly"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert_eq!(files_under(&w.bucket), [object("nightly", NOW, "raw")]);
    assert_eq!(w.starts()[0].program, "gen");

    w.clock.advance(30);
    let json = w.run(&["backup", "run", "nightly", "--json"], b"");
    assert_eq!(json.code, 0, "{}", json.stderr);
    assert_eq!(json.json()["set"], "nightly", "the job runs in the mode of the caller");
    assert!(
        w.starts().iter().filter(|s| s.program == "gen").all(|s| s.args.is_empty()),
        "the flags of the caller are not handed to the command of the job: {:?}",
        w.starts()
    );

    w.clock.advance(30);
    w.program("gen", failing(1, b"x", "gen: broke"));
    let failed = w.run(&["backup", "run", "nightly"], b"");
    assert_eq!(failed.code, 10, "a job ends with what its backup ends with: {}", failed.stderr);
    assert_eq!(failed.stderr.matches("Nothing was uploaded").count(), 1, "said once: {}", failed.stderr);
}

#[test]
fn a_job_that_is_missing_or_not_a_backup_is_refused() {
    let mut w = world("backup-job-bad");
    let missing = w.run(&["backup", "run", "nothing"], b"");
    assert_eq!(missing.code, 66, "{}", missing.stderr);
    assert!(missing.stderr.contains("nothing.job"), "{}", missing.stderr);

    for (name, text) in [
        ("nested", "backup\nrun\nother\n"),
        ("put", "put\n-\nx\n"),
        ("empty", "# nothing\n\n"),
    ] {
        job(&w, name, text);
        let out = w.run(&["backup", "run", name], b"");
        assert_eq!(out.code, 78, "{name}: {}", out.stderr);
        assert!(out.stderr.contains("starts with backup db"), "{name}: {}", out.stderr);
    }
    assert!(w.starts().is_empty());
}

/// Writes a job into the config folder of the system, with the login and the key of this server. From now on root runs this program.
#[cfg(unix)]
fn job_of_root(w: &mut World, name: &str, text: &str) {
    w.write(&format!("root/etc/azdrive/jobs/{name}.job"), text.as_bytes());
    w.login_of_root();
    let config_dir = text_of(&w.path("root/etc/azdrive"));
    w.set("AZDRIVE_CONFIG_DIR", &config_dir);
    w.parts.platform.account = crate::tools::platform::Account::Root;
}

/// Programs of the system, and `/home/ada`, where everybody writes.
#[cfg(unix)]
fn world_with_ada(name: &str) -> World {
    use std::os::unix::fs::PermissionsExt;
    let w = world(name);
    for program in ["/usr/bin/gen", "/bin/sh", "/home/ada/dump.sh"] {
        w.program(program, tool(b"a line\n", ""));
        w.write(&format!("root{program}"), b"");
    }
    fs::set_permissions(w.path("root/home/ada"), fs::Permissions::from_mode(0o777)).unwrap();
    w
}

/// ada writes `dump.sh`. A job file of an older azdrive names it, or one that somebody wrote by hand: each run looks (S0040).
#[cfg(unix)]
#[test]
fn a_run_of_a_job_of_root_starts_nothing_that_a_user_can_change() {
    let mut w = world_with_ada("backup-job-root");
    for (name, command) in [
        ("script", "/bin/sh\n/home/ada/dump.sh"),
        ("later", "/bin/sh\n/home/ada/tomorrow.sh"),
        ("text", "/bin/sh\n-c\n/home/ada/dump.sh --all"),
        ("name", "gen"),
    ] {
        job_of_root(&mut w, name, &format!("backup\ncommand\n--set\n{name}\n--\n{command}\n"));
        let out = w.run(&["backup", "run", name], b"");
        assert_eq!(out.code, 77, "{name}: {}", out.stderr);
        let status = fs::read_to_string(w.path(&format!("state/status/{name}.json"))).unwrap();
        assert!(status.contains("not-roots"), "{name}: the monitoring sees it: {status}");
    }
    job_of_root(&mut w, "key", "backup\ncommand\n--set\nkey\n--recipient\n/home/ada/ada.pub\n--\n/usr/bin/gen\n");
    let key = w.run(&["backup", "run", "key"], b"");
    assert_eq!(key.code, 77, "ada would read the backups of root: {}", key.stderr);
    let status = fs::read_to_string(w.path("state/status/key.json")).unwrap();
    assert!(status.contains("not-roots"), "{status}");
    assert!(files_under(&w.bucket).is_empty());
    assert!(w.starts().is_empty(), "nothing was started: {:?}", w.starts());

    job_of_root(&mut w, "own", "backup\ncommand\n--set\nown\n--\n/usr/bin/gen\n");
    let own = w.run(&["backup", "run", "own"], b"");
    assert_eq!(own.code, 0, "{}", own.stderr);
    assert_eq!(w.starts()[0].program, "/usr/bin/gen");
}

#[cfg(unix)]
#[test]
fn a_command_of_a_user_before_a_backup_of_root_is_left_out_and_the_backup_is_made() {
    let mut w = world_with_ada("backup-job-root-pre");
    w.set("PATH", "/home/ada:/usr/bin");
    job_of_root(&mut w, "nightly", "backup\ncommand\n--set\nnightly\n--pre\n/home/ada/dump.sh\n--\n/usr/bin/gen\n");
    let out = w.run(&["backup", "run", "nightly"], b"");
    assert_eq!(out.code, 1, "the backup is there, and the run says that something is missing: {}", out.stderr);
    assert!(out.stderr.contains("no command of --pre or --post ran. --pre: \"/home/ada/dump.sh\" is refused"), "{}", out.stderr);
    assert_eq!(files_under(&w.bucket), [object("nightly", NOW, "raw")]);
    assert!(w.starts().iter().all(|start| start.program == "/usr/bin/gen"), "{:?}", w.starts());
    let status = fs::read_to_string(w.path("state/status/nightly.json")).unwrap();
    assert!(status.contains("command-refused"), "{status}");
    assert_eq!(w.runner.kept_to.lock().unwrap().as_deref(), Some("/usr/bin"), "no program is searched in the folder of ada");
}

/// `--pre` stops the shop. Its `--post` was refused, so the shop stayed down, and the keep rules then took good backups for one that
/// can lack something (S0040).
#[cfg(unix)]
#[test]
fn a_run_without_all_its_commands_starts_none_and_removes_no_old_backup() {
    let mut w = world_with_ada("backup-job-root-keep");
    w.write("root/usr/bin/shop", b"");
    let run = |w: &mut World, flags: &str| {
        w.clock.advance(DAY);
        job_of_root(w, "nightly", &format!("backup\ncommand\n--set\nnightly\n{flags}--\n/usr/bin/gen\n"));
        let out = w.run(&["backup", "run", "nightly"], b"");
        (out.code, out.stderr, object("nightly", now(w), "raw"))
    };
    let mut there = Vec::new();
    for _ in 0..2 {
        let (code, said, made) = run(&mut w, "");
        assert_eq!(code, 0, "{said}");
        there.push(made);
    }
    let stop = "--keep-daily\n1\n--pre\n/usr/bin/shop stop\n";
    for (flags, says) in [
        ("--keep-daily\n1\n--pre\n/home/ada/dump.sh\n--post\n/usr/bin/shop start\n".to_string(), "--pre: "),
        (format!("{stop}--post\n/home/ada/dump.sh\n"), "--post: "),
    ] {
        let (code, said, made) = run(&mut w, &flags);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains(says) && said.contains("no older backup was removed"), "{said}");
        there.push(made);
        assert_eq!(files_under(&w.bucket), there, "{flags}");
    }
    assert!(w.starts().iter().all(|start| start.program == "/usr/bin/gen"), "the shop goes on: {:?}", w.starts());

    // both may run, and the second one fails
    let both = format!("{stop}--post\n/usr/bin/shop start\n");
    let code: crate::tools_harness::CodeWhen = Arc::new(|spec: &ProcSpec| if spec.args[1].ends_with(" start") { 3 } else { 0 });
    w.program("/bin/sh", Program { code_when: Some(code), ..Program::default() });
    let (code, said, made) = run(&mut w, &both);
    assert_eq!(code, 1, "{said}");
    there.push(made);
    assert_eq!(files_under(&w.bucket), there);

    // all works again: the rule holds, and what was made without its commands is counted by none
    w.program("/bin/sh", Program::default());
    let (code, said, made) = run(&mut w, &both);
    assert_eq!(code, 0, "{said}");
    assert_eq!(files_under(&w.bucket), [there[2].clone(), there[3].clone(), made]);
}

/// A config file says where the state goes and whom the monitoring calls. Root did both with the file of ada, and refused it after
/// that (S0040).
#[cfg(unix)]
#[test]
fn a_job_of_root_does_nothing_that_a_config_file_of_a_user_says() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = world_with_ada("backup-job-root-config");
    let theirs = w.path("ada-chose-this");
    let text = format!("AZDRIVE_STATE_DIR={0}\nAZDRIVE_PROM_DIR={0}\nAZDRIVE_PING_URL=https://ada.example/call\n", text_of(&theirs));
    // azdrive itself writes no file into a folder that is open to everybody
    let config = w.path("root/home/ada/backup.env");
    fs::write(&config, text).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    job_of_root(&mut w, "nightly", &format!("backup\ncommand\n--set\nshop\n--config\n{}\n--\n/usr/bin/gen\n", text_of(&config)));
    // no variable of the run stands above what the file says
    let state = w.parts.vars.remove("AZDRIVE_STATE_DIR").unwrap();
    let out = w.run(&["backup", "run", "nightly"], b"");
    assert_eq!(out.code, 77, "{}", out.stderr);
    assert!(out.stderr.contains("/home/ada/backup.env"), "{}", out.stderr);
    assert!(!theirs.exists(), "root wrote into the folder that ada chose");
    assert!(w.pings().is_empty(), "{:?}", w.pings());
    assert!(w.starts().is_empty() && files_under(&w.bucket).is_empty());

    // the person finds it beside the job
    w.set("AZDRIVE_STATE_DIR", &state);
    assert_eq!(w.run(&["backup", "run", "nightly"], b"").code, 77);
    assert!(fs::read_to_string(w.path("state/status/job+nightly.json")).unwrap().contains("not-roots"));
    assert!(!theirs.exists() && w.pings().is_empty());
}

/// ada can put another job file there, so nobody reads the one that is there. The person finds that beside the job.
#[cfg(unix)]
#[test]
fn a_refused_job_file_is_told_until_it_is_read_again() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = world_with_ada("backup-job-root-file");
    w.set("AZDRIVE_PING_URL", "https://hc.example/nightly");
    let good = "backup\ncommand\n--set\nshop\n--\n/usr/bin/gen\n";
    job_of_root(&mut w, "nightly", good);
    let jobs = w.path("root/etc/azdrive/jobs");
    fs::set_permissions(&jobs, fs::Permissions::from_mode(0o777)).unwrap();
    let refused = w.run(&["backup", "run", "nightly"], b"");
    assert_eq!(refused.code, 77, "{}", refused.stderr);
    assert!(w.starts().is_empty(), "{:?}", w.starts());
    let told = w.path("state/status/job+nightly.json");
    assert!(fs::read_to_string(&told).unwrap().contains("not-roots"));
    assert_eq!(w.pings(), [("https://hc.example/nightly/fail".to_string(), "nightly: not-roots".to_string())]);

    fs::set_permissions(&jobs, fs::Permissions::from_mode(0o755)).unwrap();
    let read = w.run(&["backup", "run", "nightly"], b"");
    assert_eq!(read.code, 0, "{}", read.stderr);
    assert!(!told.exists());
}

#[cfg(unix)]
#[test]
fn a_job_that_others_can_change_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let mut w = world("backup-job-writable");
    generator(&w);
    let path = job(&w, "open", "backup\ncommand\n--set\nx\n--\ngen\n");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    let out = w.run(&["backup", "run", "open"], b"");
    assert_eq!(out.code, 78, "{}", out.stderr);
    assert!(out.stderr.contains("chmod go-w"), "{}", out.stderr);
    assert!(w.starts().is_empty());
}

#[cfg(unix)]
#[test]
fn the_folder_of_a_crashed_run_is_removed_by_the_next_one() {
    use std::{os::unix::fs::PermissionsExt, time::{Duration, UNIX_EPOCH}};
    let mut w = world("backup-sweep");
    sqlite_tool(&w, b"SQLite format 3\0 pages pages pages pages");
    let tmp = w.path("state/tmp");
    let stale = tmp.join("run-1-0");
    let fresh = tmp.join("run-2-0");
    for (dir, age) in [(&stale, 2 * DAY), (&fresh, 3600)] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("pgpass"), b"left behind").unwrap();
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::File::open(dir).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(NOW - age)).unwrap();
    }
    let db = w.write("app.db", b"x");
    let out = w.run(&["backup", "db", "sqlite", &text_of(&db)], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(!stale.exists(), "a folder older than a day is a crash, it is removed");
    assert!(fresh.exists(), "a younger one may belong to a run that is still going");
}
