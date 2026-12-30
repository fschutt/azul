//! The engines' command lines (pure: nothing is started), the status files, the ping helpers, and the
//! real process runner against the shell of this computer.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use azlin_run_program::End;
use zeroize::Zeroizing;

use crate::{
    testdir::TestDir,
    tools::{
        backup_report::{self, Kind},
        engines::{self, DbOptions, How, Method},
        proc::{ChildReader, ExitInfo, ProcSpec, Runner, SystemRunner, CAPTURE_MAX},
        status::{self, RunRecord},
    },
    tools_harness::{FakeRunner, Program},
};

fn options(engine: &str) -> DbOptions {
    DbOptions {
        engine: engine.to_string(),
        database: Some("shop".to_string()),
        all: false,
        host: None,
        port: None,
        user: None,
        password: None,
        method: Method::Backup,
        extra: Vec::new(),
        work_dir: PathBuf::from("/work/run-1"),
    }
}

fn plan(o: &DbOptions) -> engines::DumpPlan {
    engines::plan(o, &FakeRunner::default()).unwrap()
}

/// The program that a plan starts.
fn tool(p: &engines::DumpPlan) -> &ProcSpec {
    match &p.how {
        How::Program(spec) => spec,
        other => panic!("no program is started: {other:?}"),
    }
}

fn refused(o: &DbOptions) -> String {
    let failure = engines::plan(o, &FakeRunner::default()).unwrap_err();
    assert_eq!(failure.exit, 64, "{}", failure.message);
    failure.message
}

#[test]
fn the_engines_have_names_and_aliases() {
    for (word, engine) in [
        ("postgres", "postgres"),
        ("PostgreSQL", "postgres"),
        ("pg", "postgres"),
        ("mysql", "mysql"),
        ("mariadb", "mariadb"),
        ("sqlite3", "sqlite"),
        ("mongo", "mongodb"),
        ("redis", "redis"),
    ] {
        assert_eq!(engines::engine_of(word), Some(engine), "{word}");
    }
    assert_eq!(engines::engine_of("oracle"), None);
    assert_eq!(engines::engine_list(), "postgres, mysql, mariadb, sqlite, mongodb, redis");
    assert!(refused(&options("oracle")).contains("is not an engine"));
}

#[test]
fn postgres_is_dumped_in_the_custom_format_without_a_password_prompt() {
    let mut o = options("postgres");
    o.host = Some("db.internal".to_string());
    o.port = Some(5433);
    o.user = Some("shop".to_string());
    let p = plan(&o);
    assert_eq!((p.engine.as_str(), p.kind.as_str()), ("postgres", "pgdump"));
    assert_eq!(tool(&p).program, "pg_dump");
    assert_eq!(
        tool(&p).args,
        ["--format=custom", "--no-password", "--dbname=shop", "--host=db.internal", "--port=5433", "--username=shop"]
    );
    assert!(tool(&p).env.is_empty() && p.secret_files.is_empty() && p.output_file.is_none());
    assert_eq!(p.probe.as_ref().unwrap().args, ["--version"]);

    let mut all = options("postgres");
    all.all = true;
    all.database = None;
    let p = plan(&all);
    assert_eq!((tool(&p).program.as_str(), p.kind.as_str()), ("pg_dumpall", "sql"));

    let mut none = options("postgres");
    none.database = None;
    assert!(refused(&none).contains("name the database"));
}

#[test]
fn a_password_is_a_file_or_a_variable_of_the_child_and_never_an_argument() {
    let secret = "pa:ss\\w'rd\"";
    let mut o = options("postgres");
    o.user = Some("shop".to_string());
    o.password = Some(Zeroizing::new(secret.to_string()));
    let p = plan(&o);
    let file = &p.secret_files[0];
    assert_eq!(file.path, Path::new("/work/run-1/pgpass"));
    assert_eq!(std::str::from_utf8(&file.bytes).unwrap(), "*:*:*:shop:pa\\:ss\\\\w'rd\"\n");
    assert_eq!(tool(&p).env, [("PGPASSFILE".to_string(), "/work/run-1/pgpass".to_string())]);

    let mut o = options("mysql");
    o.password = Some(Zeroizing::new(secret.to_string()));
    let p = plan(&o);
    assert_eq!(tool(&p).args[0], "--defaults-extra-file=/work/run-1/client.cnf", "it must be the first argument");
    assert_eq!(std::str::from_utf8(&p.secret_files[0].bytes).unwrap(), "[client]\npassword=\"pa:ss\\\\w'rd\\\"\"\n");

    let mut o = options("mongodb");
    o.password = Some(Zeroizing::new(secret.to_string()));
    let p = plan(&o);
    assert!(tool(&p).args.contains(&"--config=/work/run-1/mongo.yaml".to_string()));

    let mut o = options("redis");
    o.database = None;
    o.password = Some(Zeroizing::new(secret.to_string()));
    let p = plan(&o);
    assert_eq!(tool(&p).env, [("REDISCLI_AUTH".to_string(), secret.to_string())]);

    for engine in ["postgres", "mysql", "mariadb", "mongodb", "redis"] {
        let mut o = options(engine);
        if engine == "redis" {
            o.database = None;
        }
        o.password = Some(Zeroizing::new("hunter2".to_string()));
        let p = plan(&o);
        assert!(tool(&p).args.iter().all(|a| !a.contains("hunter2")), "{engine}: {:?}", tool(&p).args);
        let shown = format!("{p:?}");
        assert!(!shown.contains("hunter2"), "{engine}: the debug text of a plan shows no secret");
    }
}

#[test]
fn mysql_and_mariadb_dump_in_one_transaction() {
    let p = plan(&options("mysql"));
    assert_eq!(tool(&p).program, "mysqldump");
    assert_eq!(p.kind, "sql");
    assert!(tool(&p).args.contains(&"--single-transaction".to_string()));
    assert_eq!(tool(&p).args.last().map(String::as_str), Some("shop"));

    let runner = FakeRunner::default();
    assert_eq!(tool(&engines::plan(&options("mariadb"), &runner).unwrap()).program, "mysqldump");
    runner.table.lock().unwrap().insert("mariadb-dump".to_string(), Program::default());
    let p = engines::plan(&options("mariadb"), &runner).unwrap();
    assert_eq!((tool(&p).program.as_str(), p.engine.as_str()), ("mariadb-dump", "mariadb"));

    let mut all = options("mysql");
    all.all = true;
    all.database = None;
    assert!(tool(&plan(&all)).args.contains(&"--all-databases".to_string()));
}

#[test]
fn sqlite_is_a_copy_of_the_file_or_sql_text() {
    let mut o = options("sqlite");
    o.database = Some("/var/lib/app/app.db".to_string());
    let p = plan(&o);
    assert_eq!(p.kind, "sqlite");
    let How::SqliteCopy { database, copy } = &p.how else { panic!("{p:?}") };
    assert_eq!((database.as_path(), copy.as_path()), (Path::new("/var/lib/app/app.db"), Path::new("/work/run-1/sqlite.db")));

    o.method = Method::Dump;
    let p = plan(&o);
    assert_eq!(p.kind, "sql");
    assert!(matches!(&p.how, How::SqliteText { database } if database == Path::new("/var/lib/app/app.db")), "{p:?}");

    // What was for the sqlite3 program has nobody to read it: it is refused, and the message says what to remove.
    o.extra = vec!["-cmd".to_string(), ".timeout 5".to_string()];
    let why = refused(&o);
    assert!(why.contains("backup db sqlite /var/lib/app/app.db") && why.contains("-- -cmd .timeout 5"), "{why}");

    let mut host = options("sqlite");
    host.host = Some("db".to_string());
    assert!(refused(&host).contains("no host"));
    let mut none = options("sqlite");
    none.database = None;
    assert!(refused(&none).contains("path of the database file"));
}

#[test]
fn mongodb_and_redis_write_to_standard_output_or_a_file() {
    let mut o = options("mongodb");
    o.host = Some("mongo.internal".to_string());
    o.user = Some("backup".to_string());
    let p = plan(&o);
    assert_eq!((tool(&p).program.as_str(), p.kind.as_str()), ("mongodump", "archive"));
    assert_eq!(tool(&p).args, ["--archive", "--host=mongo.internal", "--username=backup", "--db=shop"]);
    o.all = true;
    assert!(!tool(&plan(&o)).args.iter().any(|a| a.starts_with("--db")));

    let mut r = options("redis");
    r.database = None;
    r.host = Some("cache".to_string());
    r.port = Some(6380);
    let p = plan(&r);
    assert_eq!((tool(&p).program.as_str(), p.kind.as_str()), ("redis-cli", "rdb"));
    assert_eq!(tool(&p).args, ["-h", "cache", "-p", "6380", "--rdb", "/work/run-1/dump.rdb"]);
    assert_eq!(p.output_file.as_deref(), Some(Path::new("/work/run-1/dump.rdb")));
    assert!(refused(&options("redis")).contains("no database to name"));
}

#[test]
fn names_that_reach_a_command_line_are_checked() {
    for bad in ["-rf", "a b", "user@host", "x'y", "a\"b", "a\\b", "", "line\nbreak"] {
        let mut o = options("postgres");
        o.database = Some(bad.to_string());
        refused(&o);
        let mut o = options("mysql");
        o.host = Some(bad.to_string());
        refused(&o);
    }
    let mut long = options("postgres");
    long.database = Some("d".repeat(engines::NAME_CHARS_MAX + 1));
    refused(&long);
}

#[test]
fn a_password_after_the_double_dash_is_refused() {
    for extra in [
        vec!["--password=abc"],
        vec!["--Password"],
        vec!["--pass=abc"],
        vec!["-W"],
        vec!["--uri=mongodb://user:secret@host/db"],
        vec!["postgresql://u:p@host/db"],
    ] {
        let mut o = options("postgres");
        o.extra = extra.iter().map(|s| (*s).to_string()).collect();
        let failure = engines::plan(&o, &FakeRunner::default()).unwrap_err();
        assert_eq!(failure.code, "password-on-command-line", "{extra:?}");
    }
    // As the tools themselves read their flags; and flags that only look like one.
    for (engine, extra, refused) in [
        ("mysql", "-vpSECRET", true),
        ("mysql", "--passw=SECRET", true),
        ("mariadb", "-p", true),
        ("mysql", "-hprod", false),
        ("mysql", "-P3307", false),
        ("mysql", "-w", false),
        ("mongodb", "-vp", true),
        ("mongodb", "-dshop", false),
        ("redis", "-a", true),
        ("redis", "redis://SECRET@host", true),
        ("postgres", "--dbname=host=h password=SECRET", true),
        ("postgres", "-p5433", false),
        ("postgres", "-w", false),
    ] {
        let extra = [extra.to_string()];
        assert_eq!(engines::check_extra(engine, &extra).is_err(), refused, "{engine} {extra:?}");
    }
    let mut ok = options("postgres");
    ok.extra = vec!["--schema=public".to_string(), "--uri=mongodb://host/db".to_string()];
    let p = plan(&ok);
    assert!(tool(&p).args.ends_with(&["--schema=public".to_string(), "--uri=mongodb://host/db".to_string()]));
}

fn record(ok: bool, finished: u64) -> RunRecord {
    RunRecord {
        set: "postgres-shop".to_string(),
        engine: "postgres".to_string(),
        kind: "pgdump".to_string(),
        tool: "pg_dump 16".to_string(),
        ok,
        started: finished.saturating_sub(12),
        finished,
        key: ok.then(|| "backups/postgres-shop/x.pgdump.azb".to_string()),
        bytes: 1000,
        stored: 300,
        code: (!ok).then(|| "tool-failed".to_string()),
        error: (!ok).then(|| "it failed".to_string()),
        ..RunRecord::default()
    }
}

#[test]
fn a_failed_run_keeps_the_time_of_the_last_good_one() {
    let dir = TestDir::new("status-last");
    let status_dir = dir.join("status");
    assert_eq!(status::write_status(&status_dir, &record(false, 500)).unwrap(), None);
    assert_eq!(status::write_status(&status_dir, &record(true, 1000)).unwrap(), Some(1000));
    assert_eq!(status::write_status(&status_dir, &record(false, 2000)).unwrap(), Some(1000));
    let text = std::fs::read_to_string(status_dir.join("postgres-shop.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["last_success"], 1000);
    assert_eq!(v["finished"], 2000);
    assert_eq!(v["seconds"], 12);
    assert_eq!(v["code"], "tool-failed");
    assert_eq!(v["version"], 1);
}

#[test]
fn the_prometheus_file_says_what_the_node_exporter_needs() {
    let good = status::prometheus(&record(true, 1000), Some(1000));
    assert!(good.contains("azdrive_backup_success{set=\"postgres-shop\",engine=\"postgres\"} 1\n"), "{good}");
    assert!(good.contains("azdrive_backup_last_success_timestamp_seconds{set=\"postgres-shop\",engine=\"postgres\"} 1000\n"));
    assert!(good.contains("azdrive_backup_duration_seconds{set=\"postgres-shop\",engine=\"postgres\"} 12\n"));
    assert!(good.contains("azdrive_backup_bytes{set=\"postgres-shop\",engine=\"postgres\"} 1000\n"));
    assert!(good.contains("# TYPE azdrive_backup_success gauge\n"));
    let bad = status::prometheus(&record(false, 2000), None);
    assert!(bad.contains("azdrive_backup_success{set=\"postgres-shop\",engine=\"postgres\"} 0\n"));
    assert!(!bad.contains("last_success") && !bad.contains("azdrive_backup_bytes"));

    let mut odd = record(true, 10);
    odd.set = "a\"b".to_string();
    assert!(status::prometheus(&odd, None).contains("set=\"a\\\"b\""));
    let dir = TestDir::new("status-prom");
    let path = status::write_prometheus(&dir.join("textfiles"), &record(true, 1000), Some(1000)).unwrap();
    assert!(path.ends_with("azdrive-postgres-shop.prom"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), good);
    let mut bad_set = record(true, 10);
    bad_set.set = "../x".to_string();
    assert_eq!(status::write_prometheus(&dir.join("t"), &bad_set, None).unwrap_err().exit, 64);
    assert_eq!(status::write_status(&dir.join("s"), &bad_set).unwrap_err().exit, 64);
}

#[test]
fn set_names_are_file_names() {
    for good in ["postgres-shop", "a", "app.db_1"] {
        assert!(status::valid_set(good), "{good}");
    }
    let long = "n".repeat(65);
    for bad in ["", ".x", "a/b", "a b", "ä", long.as_str()] {
        assert!(!status::valid_set(bad), "{bad}");
    }
}

#[test]
fn a_ping_url_gets_its_suffix_and_never_shows_in_a_message() {
    assert_eq!(backup_report::url_for("https://hc.example/abc", Kind::Start), "https://hc.example/abc/start");
    assert_eq!(backup_report::url_for("https://hc.example/abc/", Kind::Success), "https://hc.example/abc");
    assert_eq!(backup_report::url_for("https://hc.example/abc", Kind::Fail), "https://hc.example/abc/fail");
    assert!(backup_report::valid_url("https://hc-ping.com/1234"));
    assert!(backup_report::valid_url("http://localhost:8080/x"));
    assert!(backup_report::valid_url("http://[::1]:8080/x"));
    for bad in ["http://hc.example/x", "http://localhost.example/x", "http://127.0.0.1.example/x", "http://localhost@hc.example/x", "ftp://x", "https://a b", "", "https://x\n"] {
        assert!(!backup_report::valid_url(bad), "{bad:?}");
    }
    assert_eq!(backup_report::without("GET https://hc.example/abc failed", "https://hc.example/abc"), "GET <ping url> failed");
    assert_eq!(backup_report::without("x", ""), "x");
}

#[cfg(unix)]
fn sh() -> SystemRunner {
    SystemRunner {
        path: Some("/bin:/usr/bin".to_string()),
        path_of_children: None,
    }
}

/// A dump script calls `gzip` by its name: it has to be the one of the folders that are left.
#[cfg(unix)]
#[test]
fn a_child_searches_in_the_folders_that_the_run_keeps_to() {
    let mut runner = sh();
    runner.keep_to("/usr/bin:/bin");
    let out = runner.capture(&ProcSpec::new("/bin/sh", &["-c", "printf %s \"$PATH\""])).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "/usr/bin:/bin");
}

#[cfg(unix)]
#[test]
fn a_real_child_streams_its_output_and_a_failure_comes_at_the_end() {
    let runner = sh();
    let ok = runner
        .start(&ProcSpec::new("/bin/sh", &["-c", "printf 'hello '; printf world"]))
        .unwrap();
    let mut reader = ChildReader::new("sh", ok);
    let mut text = String::new();
    reader.read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello world");
    assert!(reader.failure().is_none());

    let failing = runner
        .start(&ProcSpec::new("/bin/sh", &["-c", "printf partial; echo 'boom: it broke' >&2; exit 3"]))
        .unwrap();
    let mut reader = ChildReader::new("tool", failing);
    let mut bytes = Vec::new();
    let error = reader.read_to_end(&mut bytes).unwrap_err();
    assert_eq!(bytes, b"partial", "what was printed is delivered, the end carries the verdict");
    assert!(error.to_string().contains("tool ended with status 3: boom: it broke"), "{error}");
    let exit: &ExitInfo = reader.failure().unwrap();
    assert_eq!(exit.end, End::Code(3));
    assert!(exit.stderr_tail.contains("boom"));
}

#[cfg(unix)]
#[test]
fn a_real_child_gets_its_variables_and_closed_input_and_a_missing_program_is_not_found() {
    let runner = sh();
    let mut spec = ProcSpec::new("/bin/sh", &["-c", "printf '%s' \"$AZDRIVE_TEST_VALUE\"; cat"]);
    spec.env.push(("AZDRIVE_TEST_VALUE".to_string(), "from-env".to_string()));
    let captured = runner.capture(&spec).unwrap();
    assert!(captured.exit.success());
    assert_eq!(captured.stdout, b"from-env", "cat reads a closed standard input and ends");

    let error = runner.start(&ProcSpec::new("/nonexistent/azdrive-tool", &[])).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    let signal = runner.capture(&ProcSpec::new("/bin/sh", &["-c", "kill -9 $$"])).unwrap();
    assert_eq!(signal.exit.how(), "ended with a signal");

    assert_eq!(runner.find("sh"), Some(PathBuf::from("/bin/sh")));
    assert_eq!(runner.find("azdrive-no-such-tool"), None);
    assert_eq!(runner.find("/bin/sh"), Some(PathBuf::from("/bin/sh")));
    assert_eq!(SystemRunner::default().find("sh"), None, "no PATH, nothing is searched");
}

#[cfg(unix)]
#[test]
fn a_child_that_is_not_read_to_the_end_is_stopped_when_its_reader_is_dropped() {
    let runner = sh();
    let child = runner.start(&ProcSpec::new("/bin/sh", &["-c", "while true; do printf x; done"])).unwrap();
    let mut reader = ChildReader::new("loop", child);
    let mut buf = [0u8; 16];
    assert!(reader.read(&mut buf).unwrap() > 0);
    drop(reader);
}

/// A hook that starts a service again: the service holds the output open for as long as it runs, and the backup goes on without its end.
#[cfg(unix)]
#[test]
fn a_command_that_leaves_a_service_running_is_not_waited_for() {
    let began = std::time::Instant::now();
    let captured = sh().work(&ProcSpec::new("/bin/sh", &["-c", "sleep 40 & echo started"])).unwrap();
    assert!(captured.exit.success());
    assert_eq!(captured.stdout, b"started\n");
    assert!(began.elapsed() < std::time::Duration::from_secs(20), "{:?}", began.elapsed());
}

#[cfg(unix)]
#[test]
fn only_the_beginning_of_a_long_output_is_kept() {
    let captured = sh().capture(&ProcSpec::new("/bin/sh", &["-c", "head -c 300000 /dev/zero"])).unwrap();
    assert!(captured.cut);
    assert_eq!(captured.stdout.len(), CAPTURE_MAX);
}

#[test]
fn the_stderr_of_a_failure_is_kept_short_and_clean() {
    let exit = ExitInfo {
        end: End::Code(1),
        stderr_tail: "a\tb".to_string(),
    };
    assert_eq!(ChildReader::failure_message("pg_dump", &exit), "pg_dump ended with status 1: a\tb");
    let none = ExitInfo {
        end: End::Signal(9),
        stderr_tail: "  \n".to_string(),
    };
    assert_eq!(ChildReader::failure_message("pg_dump", &none), "pg_dump ended with a signal");
}
