use std::{fs, sync::Arc};

use serde_json::Value;

use crate::{
    tools::proc::ProcSpec,
    tools_harness::{Effect, Out, Program, World, NOW},
};

fn sqlite3(stdout: &[u8], copy: Option<&'static [u8]>) -> Program {
    let effect: Effect = Arc::new(move |spec: &ProcSpec| {
        let wanted = spec.args.iter().find_map(|a| a.strip_prefix(".backup '"));
        if let (Some(path), Some(bytes)) = (wanted, copy) {
            fs::write(path.trim_end_matches('\''), bytes).unwrap();
        }
    });
    Program {
        stdout: stdout.to_vec(),
        version: String::from("3.45.1"),
        effect: Some(effect),
        ..Program::default()
    }
}

fn world(name: &str) -> World {
    let mut w = World::new(name);
    w.keygen("backups");
    w
}

fn backup(w: &mut World, db: &str, more: &[&str]) -> Out {
    let mut args = vec!["backup", "db", "sqlite", db];
    args.extend_from_slice(more);
    w.run(&args, b"")
}

fn stored(w: &World, set: &str) -> usize {
    fs::read_dir(w.bucket.join("backups").join(set)).map_or(0, |d| d.count())
}

fn status(w: &World, set: &str) -> Value {
    let text = fs::read_to_string(w.path(&format!("state/status/{set}.json"))).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// sqlite3 ends with 0 after a dump it broke off (a locked database, a damaged page): its text ends
/// with ROLLBACK. It was stored as a good backup, and the keep rules removed a good one for it.
#[test]
fn a_dump_that_was_broken_off_is_no_backup_and_removes_none() {
    let mut w = world("backup-cut-dump");
    let whole = b"BEGIN TRANSACTION;\nCREATE TABLE t(a);\nINSERT INTO t VALUES(1);\nCOMMIT;\n";
    w.program("sqlite3", sqlite3(whole, None));
    let how = ["--method", "dump", "--keep-last", "1"];
    let good = backup(&mut w, "/srv/app.db", &how);
    assert_eq!(good.code, 0, "{}", good.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1);

    w.program(
        "sqlite3",
        sqlite3(b"BEGIN TRANSACTION;\nROLLBACK; -- due to errors\n", None),
    );
    w.clock.set(NOW + 86_400);
    let cut = backup(&mut w, "/srv/app.db", &how);
    assert_eq!(cut.code, 10, "{}", cut.stderr);
    assert!(
        cut.stderr.contains("does not end with COMMIT;"),
        "{}",
        cut.stderr
    );
    assert_eq!(
        stored(&w, "sqlite-app"),
        1,
        "the good one is still there, alone"
    );
    assert_eq!(status(&w, "sqlite-app")["ok"], false);
    assert_eq!(status(&w, "sqlite-app")["last_success"], NOW);
}

/// `.backup` copies damaged pages as they are and ends with 0. The copy may be all there is, so it is
/// stored; it takes no older backup's place, and the run ends with an error.
#[test]
fn a_copy_of_a_damaged_database_is_stored_and_removes_no_older_one() {
    let mut w = world("backup-damaged-copy");
    let pages: Option<&'static [u8]> = Some(b"SQLite format 3\0 pages");
    w.program("sqlite3", sqlite3(b"ok\n", pages));
    let keep = ["--keep-last", "1"];
    assert_eq!(backup(&mut w, "/srv/app.db", &keep).code, 0);

    let said = b"*** in database main ***\nPage 2: btreeInitPage() returns error code 11\n";
    let malformed = Program {
        code_when: Some(Arc::new(|spec| {
            i32::from(spec.args.iter().any(|a| a.contains("quick_check")))
        })),
        stderr: String::from("Error: stepping, database disk image is malformed (11)"),
        ..sqlite3(b"", pages)
    };
    for (at, program) in [(1, sqlite3(said, pages)), (2, malformed)] {
        w.program("sqlite3", program);
        w.clock.set(NOW + at * 60);
        let out = backup(&mut w, "/srv/app.db", &keep);
        assert_eq!(out.code, 1, "{}", out.stderr);
        assert!(
            out.stderr.contains("the database is damaged"),
            "{}",
            out.stderr
        );
        assert_eq!(
            stored(&w, "sqlite-app"),
            1 + at as usize,
            "stored beside the good one"
        );
        assert_eq!(status(&w, "sqlite-app")["code"], "database-damaged");
        assert_eq!(status(&w, "sqlite-app")["last_success"], NOW);
    }
}

/// A database whose program brings a collation of its own is whole: sqlite3 only cannot say so.
#[test]
fn a_copy_that_cannot_be_checked_is_a_backup_with_a_warning() {
    let mut w = world("backup-unchecked-copy");
    let own_collation = Program {
        code_when: Some(Arc::new(|spec| {
            i32::from(spec.args.iter().any(|a| a.contains("quick_check")))
        })),
        stderr: String::from("Error: in prepare, no such collation sequence: icu_root"),
        ..sqlite3(b"", Some(b"SQLite format 3\0 pages"))
    };
    w.program("sqlite3", own_collation);
    let out = backup(&mut w, "/srv/app.db", &["--keep-last", "1"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("no such collation"), "{}", out.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1);
    // A settings file of the user's must not dress the answer up.
    let asked = w
        .starts()
        .into_iter()
        .find(|s| s.args.iter().any(|a| a.contains("quick_check")))
        .unwrap();
    assert!(
        asked.args.contains(&"-noheader".to_string()) && asked.args.contains(&"-list".to_string())
    );
    let read_only = asked.args.contains(&"-readonly".to_string());
    assert!(
        !read_only,
        "the sqlite3 of a Mac opens no WAL copy read-only"
    );

    // A NULL where the table says NOT NULL by now: the file is whole.
    w.program(
        "sqlite3",
        sqlite3(b"NULL value in t.a\n", Some(b"SQLite format 3\0 pages")),
    );
    w.clock.set(NOW + 60);
    let out = backup(&mut w, "/srv/app.db", &["--keep-last", "1"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(out.stderr.contains("NULL value in t.a"), "{}", out.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1, "the keep rules went on");
}

/// Two databases with one file name had one set: the keep rules of the one removed the backups of
/// the other.
#[test]
fn a_second_database_of_the_same_name_needs_a_set_of_its_own() {
    let mut w = world("backup-same-name");
    w.program(
        "sqlite3",
        sqlite3(b"ok\n", Some(b"SQLite format 3\0 pages")),
    );
    let keep = ["--keep-last", "1"];
    assert_eq!(backup(&mut w, "/srv/blog/db.sqlite3", &keep).code, 0);
    w.clock.set(NOW + 60);
    let other = backup(&mut w, "/srv/shop/db.sqlite3", &keep);
    assert_eq!(other.code, 64, "{}", other.stderr);
    assert!(
        other.stderr.contains("/srv/blog/db.sqlite3") && other.stderr.contains("--set NAME"),
        "{}",
        other.stderr
    );
    assert_eq!(
        stored(&w, "sqlite-db"),
        1,
        "the blog's backup is still there"
    );
    assert_eq!(status(&w, "sqlite-db")["ok"], true, "and so is its status");

    let named = backup(
        &mut w,
        "/srv/shop/db.sqlite3",
        &["--set", "shop", "--keep-last", "1"],
    );
    assert_eq!(named.code, 0, "{}", named.stderr);
    w.clock.set(NOW + 120);
    let again = backup(&mut w, "/srv/shop/../blog/./db.sqlite3", &keep);
    assert_eq!(
        again.code, 0,
        "the first one goes on, however it is spelled: {}",
        again.stderr
    );

    w.program(
        "pg_dump",
        Program {
            stdout: b"a dump".to_vec(),
            ..Program::default()
        },
    );
    for (at, more) in [&[][..], &["--host", "localhost"], &["--port", "5432"]]
        .into_iter()
        .enumerate()
    {
        w.clock.set(NOW + 200 + at as u64);
        let out = w.run(
            &[&["backup", "db", "postgres", "shop"][..], more].concat(),
            b"",
        );
        assert_eq!(out.code, 0, "{more:?}: {}", out.stderr);
    }
    let elsewhere = w.run(&["backup", "db", "postgres", "shop", "--host", "db2"], b"");
    assert_eq!(elsewhere.code, 64, "{}", elsewhere.stderr);
}

/// Two databases of one name in two folders of the drive never shared a backup: the second one was
/// refused every night, because they share a status file.
#[test]
fn two_databases_of_one_name_in_two_folders_are_both_backed_up() {
    let mut w = world("backup-two-folders");
    w.program(
        "sqlite3",
        sqlite3(b"ok\n", Some(b"SQLite format 3\0 pages")),
    );
    for (night, (db, folder)) in [
        ("/srv/blog/db.sqlite3", "backups/blog"),
        ("/srv/shop/db.sqlite3", "backups/shop"),
        ("/srv/blog/db.sqlite3", "backups/blog"),
    ]
    .into_iter()
    .enumerate()
    {
        w.clock.set(NOW + night as u64 * 60);
        let out = backup(&mut w, db, &["--folder", folder, "--keep-last", "5"]);
        assert_eq!(out.code, 0, "{db}: {}", out.stderr);
    }
    let count = |folder: &str| {
        fs::read_dir(w.bucket.join(folder).join("sqlite-db"))
            .unwrap()
            .count()
    };
    assert_eq!((count("backups/blog"), count("backups/shop")), (2, 1));
}

/// Two servers with a database of one name share a set on one drive: the keep rules of the later one
/// removed the backup the earlier one had made that day, every day.
#[test]
fn the_keep_rules_wait_when_another_computer_writes_into_the_set() {
    let mut w = world("backup-two-servers");
    let dump = Program {
        stdout: b"a dump".to_vec(),
        ..Program::default()
    };
    w.program("pg_dump", dump);
    let theirs = |w: &World, at: u64| {
        let key = azul_storage::verbs::retention::object_key("backups/postgres-shop", at, "pgdump");
        fs::write(w.bucket.join(key), b"the other server's backup").unwrap();
    };
    let night = ["backup", "db", "postgres", "shop", "--keep-last", "1"];
    assert_eq!(w.run(&night, b"").code, 0);
    theirs(&w, NOW + 300);
    w.clock.set(NOW + 86_400);
    let out = w.run(&night, b"");
    assert_eq!(out.code, 1, "{}", out.stderr);
    assert!(out.stderr.contains("another computer"), "{}", out.stderr);
    assert_eq!(
        stored(&w, "postgres-shop"),
        3,
        "nothing was removed, and today's is stored"
    );

    // Several computers may share a set that was named for it.
    let named = [
        "backup",
        "db",
        "postgres",
        "shop",
        "--set",
        "postgres-shop",
        "--keep-last",
        "1",
    ];
    theirs(&w, NOW + 86_700);
    w.clock.set(NOW + 2 * 86_400);
    let out = w.run(&named, b"");
    assert!(!out.stderr.contains("another computer"), "{}", out.stderr);
}

/// A job that ran every night with a password in a form that is refused for new jobs goes on, and says so.
#[test]
fn an_old_job_with_a_password_in_it_still_runs_and_warns() {
    let mut w = world("backup-old-password");
    w.program(
        "mysqldump",
        Program {
            stdout: b"a dump".to_vec(),
            ..Program::default()
        },
    );
    let out = w.run(&["backup", "db", "mysql", "shop", "--", "-pSECRET"], b"");
    assert_eq!(out.code, 0, "{}", out.stderr);
    assert!(
        out.stderr.contains("--password-file") && !out.stderr.contains("SECRET"),
        "{}",
        out.stderr
    );
}
