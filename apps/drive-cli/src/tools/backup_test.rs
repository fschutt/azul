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

    w.program("sqlite3", sqlite3(b"BEGIN TRANSACTION;\nROLLBACK; -- due to errors\n", None));
    w.clock.set(NOW + 86_400);
    let cut = backup(&mut w, "/srv/app.db", &how);
    assert_eq!(cut.code, 10, "{}", cut.stderr);
    assert!(cut.stderr.contains("not whole"), "{}", cut.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 1, "the good one is still there, alone");
    assert_eq!(status(&w, "sqlite-app")["ok"], false);
    assert_eq!(status(&w, "sqlite-app")["last_success"], NOW);
}

/// `.backup` copies damaged pages as they are and ends with 0.
#[test]
fn a_copy_of_a_damaged_database_is_no_backup() {
    let mut w = world("backup-damaged-copy");
    let said = b"*** in database main ***\nPage 2: btreeInitPage() returns error code 11\n";
    w.program("sqlite3", sqlite3(said, Some(b"SQLite format 3\0 damaged pages")));
    let out = backup(&mut w, "/srv/app.db", &[]);
    assert_eq!(out.code, 10, "{}", out.stderr);
    assert!(out.stderr.contains("Page 2"), "{}", out.stderr);
    assert_eq!(stored(&w, "sqlite-app"), 0);
}

/// Two databases with one file name had one set: the keep rules of the one removed the backups of
/// the other.
#[test]
fn a_second_database_of_the_same_name_needs_a_set_of_its_own() {
    let mut w = world("backup-same-name");
    w.program("sqlite3", sqlite3(b"ok\n", Some(b"SQLite format 3\0 pages")));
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
    assert_eq!(stored(&w, "sqlite-db"), 1, "the blog's backup is still there");

    let named = backup(&mut w, "/srv/shop/db.sqlite3", &["--set", "shop", "--keep-last", "1"]);
    assert_eq!(named.code, 0, "{}", named.stderr);
    w.clock.set(NOW + 120);
    let again = backup(&mut w, "/srv/blog/db.sqlite3", &keep);
    assert_eq!(again.code, 0, "the first one goes on: {}", again.stderr);
}
