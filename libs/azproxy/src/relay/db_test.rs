//! The rows of the review of 5b4944d2ad that only a real database shows. They run on a server named by the environment, and are ignored
//! without one:
//!
//! ```text
//! AZL_TEST_DB=mysql://USER@127.0.0.1:3306/DATABASE AZL_TEST_DB_PASSWORD_FILE=FILE AZL_TEST_DB_CA=FILE cargo test -p azlin-azproxy -- --ignored real_database
//! ```

use std::{collections::BTreeMap, sync::Arc, thread, time::Duration};

use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use super::{
    backend::{BackendKind, BindValue, DbAddress, RelayError, SqlBackend, TlsMode},
    build_pool_with,
    mysql::{Dialer, MySqlBackend},
    store::{BrowserAccess, RelayConfig, WritePolicy},
    visitor_rules, Relay, VisitorClaims,
};
use crate::sqlgate::{
    allowlist::{Allowlist, Entry, Kind},
    normalize::{normalize, Dialect, Limits, Value as SqlValue},
};

fn setting(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: see the start of this file"))
}

fn config() -> super::BackendConfig {
    config_of("AZL_TEST_DB")
}

fn config_of(user: &str) -> super::BackendConfig {
    let password = std::fs::read_to_string(setting("AZL_TEST_DB_PASSWORD_FILE")).unwrap();
    DbAddress::parse(BackendKind::MySql, &setting(user)).unwrap().with_secret(Zeroizing::new(password.trim().to_string()), TlsMode::VerifyCa(setting("AZL_TEST_DB_CA").into()), Duration::from_secs(5))
}

/// The owner, who makes the tables of a test. Each test has its own, with its name in them.
fn owner() -> MySqlBackend {
    match config() {
        super::BackendConfig::MySql { host, port, user, password, database, tls, timeout } => MySqlBackend::connect(&host, port, &user, password, database.as_deref(), &tls, timeout).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn run(db: &MySqlBackend, statements: &[&str]) {
    for sql in statements {
        db.execute(sql, &[], 10).unwrap_or_else(|error| panic!("{sql}: {error}"));
    }
}

fn relay_of(statements: &[(&str, Kind)]) -> (Relay, Vec<String>) {
    relay_as("AZL_TEST_DB", statements)
}

fn relay_as(user: &str, statements: &[(&str, Kind)]) -> (Relay, Vec<String>) {
    let mut list = Allowlist::new(false, 100);
    let mut handles = Vec::new();
    for (sql, kind) in statements {
        let mut entry = Entry::from_source(&normalize(sql, Dialect::default(), Limits::default()).unwrap(), sql, "main", "test", b"0123456789abcdef0123456789abcdef").unwrap();
        entry.kind = *kind;
        handles.push(entry.handle.clone());
        list.insert(entry).unwrap();
    }
    let cfg = RelayConfig { site: "shop.test".into(), engine: BackendKind::MySql, browser: BrowserAccess::Write, who_may_write: WritePolicy::Any, stmts_per_10s: 100_000, conns_per_token: 64, cache_enabled: false, ..RelayConfig::default() };
    let pool = build_pool_with(&config_of(user), 4, visitor_rules(&cfg)).unwrap();
    (Relay::new(cfg, list, pool, None), handles)
}

fn ask(relay: &Relay, handle: &str, args: Json) -> (u16, Json) {
    let answer = relay.handle_http(json!({ "handle": handle, "args": args }).to_string().as_bytes(), &VisitorClaims::anonymous());
    (answer.status, serde_json::from_slice(&answer.body).unwrap())
}

/// Row 1, and that a text finds the number it names in every column of numbers.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
fn real_database_a_number_matches_no_text_and_a_text_matches_its_number() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_links", "CREATE TABLE azl_links (id BIGINT PRIMARY KEY, token VARCHAR(40), price DECIMAL(20,4), f DOUBLE)", "INSERT INTO azl_links VALUES (1234567890123456789, 'secret-a', 12.5, 0.5), (1234567890123456788, 'secret-b', 7, 1), (3, 'secret-c', 0, 2)"]);
    let (relay, handles) = relay_of(&[("SELECT id FROM azl_links WHERE token = ?", Kind::Read), ("SELECT token FROM azl_links WHERE id = ?", Kind::Read), ("SELECT id FROM azl_links WHERE price = ? OR f = ? ORDER BY id", Kind::Read), ("SELECT id FROM azl_links ORDER BY id LIMIT ?, ?", Kind::Read), ("DELETE FROM azl_links WHERE token = ?", Kind::Write)]);
    for given in [json!(0), json!(false), json!(0.0), json!("0"), json!("wrong")] {
        assert_eq!(ask(&relay, &handles[0], json!([given])).1["rows"], json!([]), "{given}");
        assert_eq!(ask(&relay, &handles[4], json!([given])).1["affected"], json!(0), "{given}");
    }
    assert_eq!(ask(&relay, &handles[0], json!(["secret-a"])).1["rows"], json!([["1234567890123456789"]]));
    assert_eq!(ask(&relay, &handles[1], json!(["1234567890123456789"])).1["rows"], json!([["secret-a"]]), "every digit counts");
    assert_eq!(ask(&relay, &handles[1], json!([3])).1["rows"], json!([["secret-c"]]));
    assert_eq!(ask(&relay, &handles[2], json!([12.5, 1])).1["rows"], json!([["1234567890123456788"], ["1234567890123456789"]]));
    assert_eq!(ask(&relay, &handles[3], json!([0, "2"])).1["rows"], json!([[3], ["1234567890123456788"]]));
    run(&db, &["DROP TABLE azl_links"]);
}

/// Rows 3, 4 and 14.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
fn real_database_refuses_a_write_that_is_called_a_read_and_a_value_that_does_not_fit() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_users", "CREATE TABLE azl_users (name VARCHAR(5), n INT)", "INSERT INTO azl_users VALUES ('a', 1), ('b', 2)"]);
    let (relay, handles) = relay_of(&[("DELETE FROM azl_users WHERE n = ?", Kind::Read), ("INSERT INTO azl_users VALUES (?, ?)", Kind::Write), ("SELECT name, n FROM azl_users ORDER BY n", Kind::Read)]);
    let (status, answer) = ask(&relay, &handles[0], json!([1]));
    assert_eq!((status, answer["message"].as_str()), (502, Some("MySQL error 1792")), "the session of a read is read only, also where visitors may write");
    for args in [json!(["hello world", 3]), json!(["c", 99_999_999_999i64]), json!(["c", "abc"])] {
        assert_eq!(ask(&relay, &handles[1], args.clone()).0, 502, "{args}");
    }
    assert_eq!(ask(&relay, &handles[1], json!(["hello", 3])).0, 200);
    assert_eq!(ask(&relay, &handles[2], json!([])).1["rows"], json!([["a", 1], ["b", 2], ["hello", 3]]));
    drop(relay);
    assert_eq!(db.execute("SELECT COUNT(*) FROM azl_users", &[], 1).unwrap().rows, vec![vec![BindValue::Int(3)]], "the write is there after its connection is gone");
    run(&db, &["DROP TABLE azl_users"]);
}

/// Row 5: eight visitors at once. `LAST_INSERT_ID()` is refused, and the answer of each insert says the id of this insert.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
fn real_database_tells_each_visitor_the_id_of_his_own_row() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_orders", "CREATE TABLE azl_orders (id INT AUTO_INCREMENT PRIMARY KEY, who VARCHAR(20))"]);
    let (relay, handles) = relay_of(&[("INSERT INTO azl_orders (who) VALUES (?)", Kind::Write), ("SELECT who FROM azl_orders WHERE id = ?", Kind::Read)]);
    let (relay, handles) = (Arc::new(relay), Arc::new(handles));
    let visitors: Vec<_> = (0..8).map(|who| {
        let (relay, handles) = (Arc::clone(&relay), Arc::clone(&handles));
        thread::spawn(move || for n in 0..25 {
            let name = format!("{who}-{n}");
            let (status, answer) = ask(&relay, &handles[0], json!([name]));
            assert_eq!(status, 200, "{answer}");
            assert_eq!(ask(&relay, &handles[1], json!([answer["last_insert_id"]])).1["rows"], json!([[name]]));
        })
    }).collect();
    visitors.into_iter().for_each(|visitor| visitor.join().unwrap());
    run(&db, &["DROP TABLE azl_orders"]);
}

/// Rows 12 and 17.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
fn real_database_names_what_it_cannot_run_and_writes_a_value_the_same_in_both_forms() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_times", "CREATE TABLE azl_times (n INT, f FLOAT, d DATETIME(3), e DATETIME, t TIME(2), y DATE)", "INSERT INTO azl_times VALUES (1, 1.1, '2026-03-04 05:06:07.120', '2026-03-04 00:00:00', '-25:00:00.50', '2026-03-04'), (1, -0.25, '2026-03-04 00:00:00.000', '2026-03-04 05:06:07', '00:00:00.00', '2026-12-31')"]);
    for sql in ["SELECT GROUP_CONCAT(n SEPARATOR ?) FROM azl_times", "SELECT n AS ? FROM azl_times", "SHOW TABLES LIKE ?", "SELECT n FROM azl_nothing"] {
        assert!(matches!(db.prepare(sql), Err(RelayError::Backend(_))), "{sql}");
    }
    db.prepare("SELECT n FROM azl_times WHERE f = ?").unwrap();
    let both = "SELECT f, d, e, t, y FROM azl_times";
    let text = db.execute(both, &[], 10).unwrap().rows;
    assert_eq!(db.execute(&format!("{both} WHERE n = ?"), &[BindValue::Int(1)], 10).unwrap().rows, text);
    assert_eq!(text[0][1], BindValue::Text("2026-03-04 05:06:07.120".into()));
    run(&db, &["DROP TABLE azl_times"]);
}

/// A claim of a visitor who is nobody (0) finds no row by its text either.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
fn real_database_a_claim_of_zero_matches_no_text() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_notes", "CREATE TABLE azl_notes (owner VARCHAR(20), note VARCHAR(20))", "INSERT INTO azl_notes VALUES ('anna', 'x')"]);
    let mut entry = Entry::from_source(&normalize("SELECT note FROM azl_notes WHERE owner = ?", Dialect::default(), Limits::default()).unwrap(), "n", "main", "test", &[1; 32]).unwrap();
    entry.rules = vec![crate::sqlgate::allowlist::Rule::Set("user.id".into())];
    let handle = entry.handle.clone();
    let mut list = Allowlist::new(false, 10);
    list.insert(entry).unwrap();
    let cfg = RelayConfig { engine: BackendKind::MySql, ..RelayConfig::default() };
    let relay = Relay::new(cfg.clone(), list, build_pool_with(&config(), 1, visitor_rules(&cfg)).unwrap(), None);
    let who = VisitorClaims { claims: BTreeMap::from([("user.id".to_string(), SqlValue::Int(0))]), ..VisitorClaims::anonymous() };
    let answer = relay.handle_http(json!({ "handle": handle, "args": ["x"] }).to_string().as_bytes(), &who);
    assert_eq!(serde_json::from_slice::<Json>(&answer.body).unwrap()["rows"], json!([]));
    run(&db, &["DROP TABLE azl_notes"]);
    let _ = Dialer::of(&config()).unwrap();
}

/// Security review of 978f180c9f, rows 1 and 10: a hexadecimal number of the owner is a number, and the ways the help names for a column of
/// bits and for large sums work.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real database")]
fn real_database_reads_a_hexadecimal_number_as_it_is_written() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_flags", "CREATE TABLE azl_flags (id INT PRIMARY KEY, flags INT, b BIT(8), cents DECIMAL(30,0))", "INSERT INTO azl_flags VALUES (1, 1, 0, 9007199254740993), (2, 2, 0, 0), (3, 3, 0, 0)"]);
    let (relay, handles) = relay_of(&[
        ("SELECT id FROM azl_flags WHERE flags & 0x01 = 0", Kind::Read),
        ("SELECT id FROM azl_flags WHERE flags = 0x02 OR HEX(flags) = X'33'", Kind::Read),
        ("UPDATE azl_flags SET b = ? + 0, cents = cents + CAST(? AS DECIMAL(65)) WHERE id = 1", Kind::Write),
        ("SELECT b + 0, CAST(cents AS CHAR) FROM azl_flags WHERE id = 1", Kind::Read),
        ("DELETE FROM azl_flags WHERE flags & 0x01 = 0", Kind::Write),
    ]);
    assert_eq!(ask(&relay, &handles[0], json!([])).1["rows"], json!([[2]]));
    assert_eq!(ask(&relay, &handles[1], json!([])).1["rows"], json!([[2], [3]]));
    assert_eq!(ask(&relay, &handles[2], json!([true, 1])).0, 200);
    let sums = ask(&relay, &handles[3], json!([])).1["rows"].clone();
    assert_eq!((sums[0][0].to_string().trim_matches('"'), &sums[0][1]), ("1", &json!("9007199254740994")));
    assert_eq!(ask(&relay, &handles[4], json!([])).1["affected"], json!(1));
    run(&db, &["DROP TABLE azl_flags"]);
}

/// `AZL_TEST_DB_READER` is the same database with a user who has SELECT alone.
#[test]
#[cfg_attr(not(feature = "real-relay-database"), ignore = "needs a real TiDB")]
fn real_tidb_answers_a_visitor_with_a_user_who_only_reads_and_counts_the_rows_of_a_list() {
    let db = owner();
    run(&db, &["DROP TABLE IF EXISTS azl_list", "CREATE TABLE azl_list (id INT PRIMARY KEY, a VARCHAR(20)) DEFAULT CHARSET utf8mb4 COLLATE utf8mb4_unicode_ci", "INSERT INTO azl_list VALUES (1, 'x'), (2, 'X'), (3, 'y'), (4, 'x'), (5, 'x')"]);
    let statements = [
        ("SELECT SQL_CALC_FOUND_ROWS id FROM azl_list WHERE a = ? AND id > ? ORDER BY id LIMIT ?, ?", Kind::Read),
        ("SELECT SQL_CALC_FOUND_ROWS id FROM azl_list WHERE a = ? ORDER BY id", Kind::Read),
        ("SELECT id FROM azl_list WHERE a COLLATE utf8mb4_unicode_520_ci = ? ORDER BY id LIMIT 1", Kind::Read),
        ("DELETE FROM azl_list WHERE id = ?", Kind::Read),
        ("DELETE FROM azl_list WHERE id > ?", Kind::Write),
    ];
    let (relay, handles) = relay_as("AZL_TEST_DB_READER", &statements);
    let first = ask(&relay, &handles[0], json!(["X", 1, 0, 2])).1;
    assert_eq!((&first["rows"], &first["found_rows"]), (&json!([[2], [4]]), &json!(3)));
    let all = ask(&relay, &handles[1], json!(["x"])).1;
    assert_eq!((all["rows"].as_array().unwrap().len(), &all["found_rows"]), (4, &json!(4)));
    assert_eq!(ask(&relay, &handles[2], json!(["X"])).1["rows"], json!([[1]]));
    // Whatever it is approved as, nothing is written.
    for handle in &handles[3..] {
        assert_eq!(ask(&relay, handle, json!([1])).0, 502);
    }
    assert_eq!(db.execute("SELECT COUNT(*) FROM azl_list", &[], 1).unwrap().rows, vec![vec![BindValue::Int(5)]]);
    // The same statements with a user who may write: not even a read.
    let (relay, handles) = relay_as("AZL_TEST_DB", &statements);
    let (status, answer) = ask(&relay, &handles[1], json!(["x"]));
    assert_eq!((status, answer["message"].as_str()), (502, Some("the database does not answer")), "and nobody outside reads why");
    // The check lets the server read a statement in its own words.
    let pool = super::check_pool(&config()).unwrap();
    pool.prepare(statements[0].0).unwrap();
    run(&db, &["DROP TABLE azl_list"]);
}
