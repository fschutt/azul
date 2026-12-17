//! The hit counts read from the counter database, against the fake of the tests (the same fake as for the cache, a file of its own).

use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
};

use super::*;
use crate::scratch::Scratch;
use crate::{cache_db::Stmt, cache_store::schema_statements};

const KEY_A: &str = "33-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const KEY_B: &str = "33-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const NOW: u64 = 1_797_400_000;

struct Fake {
    child: Child,
    url: String,
    _folder: Scratch,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fake(name: &str) -> Fake {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-cache/fake-cache.py");
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-hits-{name}-{}", std::process::id())));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let mut child = Command::new("python3")
        .args(["-B", "-I"])
        .arg(script)
        .arg(folder.join("hits.sqlite"))
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 is needed for the fake");
    let mut url = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut url).unwrap();
    Fake { child, url: url.trim().to_string(), _folder: folder }
}

fn with_table(fake: &Fake) -> (Db, Db) {
    let write = Db::new(&fake.url, "write-token").unwrap();
    let statements: Vec<Stmt> = schema_statements(SCHEMA).iter().map(|s| Stmt::new(s, vec![])).collect();
    write.run(&statements).unwrap();
    (write, Db::new(&fake.url, "read-token").unwrap())
}

fn add(db: &Db, day: &str, key: &str, n: i64) {
    db.one("INSERT INTO hits (day, key, n) VALUES (?1, ?2, ?3)", vec![Arg::text(day), Arg::text(key), Arg::Int(n)]).unwrap();
}

#[test]
fn the_first_day_that_counts_is_ninety_days_back() {
    assert_eq!(cache_meta::day_of(NOW), "2026-12-16");
    assert_eq!(first_day(NOW), "2026-09-17");
}

#[test]
fn the_sums_of_the_last_ninety_days_come_from_the_counter_database_with_a_read_token() {
    let fake = fake("sums");
    let (write, read_db) = with_table(&fake);
    add(&write, "2026-12-16", KEY_A, 4);
    add(&write, "2026-12-15", KEY_A, 3);
    add(&write, "2026-11-01", KEY_B, 7);
    add(&write, "2026-09-16", KEY_B, 100);
    add(&write, "2026-12-16", "not an id", 9);
    let hits = read(&read_db, NOW).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[KEY_A], hits[KEY_B]), (7, 7), "the day 91 days back does not count and a key that is no id is left out");
    // the read token cannot count
    let why = read_db.one("INSERT INTO hits (day, key, n) VALUES ('2026-12-16', ?1, 1)", vec![Arg::text(KEY_A)]).unwrap_err();
    assert!(why.contains("readonly"), "{why}");
}

#[test]
fn a_database_without_the_table_says_which_command_makes_it_and_a_wrong_token_is_refused() {
    let fake = fake("missing");
    let read_db = Db::new(&fake.url, "read-token").unwrap();
    let why = read(&read_db, NOW).unwrap_err();
    assert!(why.contains("init-hits-db"), "{why}");
    let wrong = Db::new(&fake.url, "another-token").unwrap();
    let why = read(&wrong, NOW).unwrap_err();
    assert!(why.contains("refused the token"), "{why}");
    let closed = Db::new("http://127.0.0.1:1", "read-token").unwrap();
    assert!(read(&closed, NOW).unwrap_err().contains("did not answer"));
}

#[test]
fn the_schema_text_runs_again_without_harm_and_names_no_visitor() {
    let fake = fake("schema");
    let (write, _) = with_table(&fake);
    let again: Vec<Stmt> = schema_statements(SCHEMA).iter().map(|s| Stmt::new(s, vec![])).collect();
    write.run(&again).unwrap();
    let columns = write.one("SELECT name FROM pragma_table_info('hits') ORDER BY cid", vec![]).unwrap();
    assert_eq!(columns.rows.iter().map(|r| r[0].text()).collect::<Vec<_>>(), ["day", "key", "n"]);
}
