use std::fs;

use super::*;
use crate::{
    testdir::TestDir,
    tools_harness::{in_sqlite_file, sqlite_file},
};

/// What the sqlite3 program 3.43.2 wrote with `.dump`: two full-text tables, a counter, statistics.
static OLD_DUMP: &[u8] = include_bytes!("../../testdata/sqlite3-3.43-full-text.sql");

fn dump_of(file: &Path) -> Vec<u8> {
    let read = dump(file, |from| {
        let mut all = Vec::new();
        from.read_to_end(&mut all).map(|_| all)
    });
    read.unwrap().unwrap()
}

/// Runs `sql` into the new file `to`, `piece` bytes at a time.
fn restore(to: &Path, sql: &[u8], piece: usize) -> Result<(), Problem> {
    restore_within(Limits::for_a_dump_of(sql.len() as u64), to, sql, piece)
}

fn restore_within(limits: Limits, to: &Path, sql: &[u8], piece: usize) -> Result<(), Problem> {
    fs::write(to, b"").unwrap();
    let mut into = Restore::into_empty(to, Allowance::of(limits, to))?;
    for part in sql.chunks(piece) {
        if into.write_all(part).is_err() {
            return Err(into.problem().expect("a write that fails has a reason"));
        }
    }
    into.finish().map(|_| ())
}

fn health_of(file: &Path) -> Health {
    check(file, Depth::Full, &mut Allowance::without_end()).unwrap()
}

fn refused(sql: &str) -> Problem {
    let dir = TestDir::new("sqlite-refused");
    restore(&dir.join("new.db"), sql.as_bytes(), 4096).expect_err(sql)
}

#[test]
fn a_dump_brings_back_every_kind_of_value_and_table() {
    let dir = TestDir::new("sqlite-round");
    let (live, back) = (dir.join("live.db"), dir.join("back.db"));
    sqlite_file(
        &live,
        r#"
        PRAGMA user_version=7; PRAGMA application_id=-5;
        CREATE TABLE vals(id INTEGER PRIMARY KEY, v);
        INSERT INTO vals(v) VALUES (NULL), (9223372036854775807), (-9223372036854775808), (0.1), (1.0), (-0.0),
            (0.1 + 0.2), (1e300), (5e-324), (1.7976931348623157e308), (9e999), (-9e999),
            ('it''s; -- no comment /* here'), ('two' || char(10) || 'lines' || char(13)), (''), ('.shell x'),
            (CAST(X'610062' AS TEXT)), (CAST(X'ff27fe' AS TEXT)), ('Grüße 🎄'), (X''), (X'00ff27');
        CREATE TABLE "odd ""name"("a ""b" TEXT, [select] INT, sum AS ([select] * 2) STORED);
        INSERT INTO "odd ""name" VALUES('x', 4);
        CREATE TABLE pairs(a, b, PRIMARY KEY(b, a)) WITHOUT ROWID;
        INSERT INTO pairs VALUES(1, 'z'), (2, 'a');
        CREATE TABLE counted(id INTEGER PRIMARY KEY AUTOINCREMENT, x);
        INSERT INTO counted(x) VALUES('one'), ('two'), ('three');
        DELETE FROM counted WHERE id = 3;
        CREATE TABLE noted(x -- a comment; with an end
        );
        CREATE INDEX by_value ON vals(v) WHERE v NOT NULL;
        CREATE VIEW small AS SELECT id FROM vals WHERE id < 3;
        CREATE TRIGGER keep AFTER INSERT ON pairs BEGIN
            INSERT INTO noted VALUES(CASE WHEN new.a THEN 'end;' ELSE ';' END);
            DELETE FROM noted WHERE x = 'gone';
        END;
        CREATE VIRTUAL TABLE words USING fts5(title, body);
        INSERT INTO words VALUES('one', 'a cat'), ('two', 'a dog''s bone');
        ANALYZE;
        "#,
    );
    let sql = dump_of(&live);
    restore(&back, &sql, 4096).unwrap();
    assert_eq!(health_of(&back), Health::Whole);

    for ask in [
        "SELECT id || typeof(v) || ' ' || CASE typeof(v) WHEN 'real' THEN printf('%!.17g', v) ELSE hex(v) END FROM vals ORDER BY id",
        "SELECT \"a \"\"b\" || [select] || sum FROM \"odd \"\"name\"",
        "SELECT a || b FROM pairs",
        "SELECT x FROM noted",
        "SELECT name || seq FROM sqlite_sequence",
        "SELECT type || name || sql FROM sqlite_schema WHERE sql NOT NULL ORDER BY type, name",
        "SELECT title FROM words WHERE words MATCH 'dog'",
        "SELECT tbl || ifnull(idx, '') || stat FROM sqlite_stat1 ORDER BY 1",
        "PRAGMA user_version",
        "PRAGMA application_id",
    ] {
        let had = in_sqlite_file(&live, ask);
        assert!(!had.is_empty() || ask.contains("noted"), "{ask}");
        assert_eq!(in_sqlite_file(&back, ask), had, "{ask}");
    }
    let rows = |file: &Path| count(file, &mut Allowance::without_end()).unwrap();
    assert_eq!(rows(&back), rows(&live));

    // The counter goes on after the row that was deleted, and the trigger works.
    sqlite_file(&back, "INSERT INTO counted(x) VALUES('four'); INSERT INTO pairs VALUES(3, 'q');");
    assert_eq!(in_sqlite_file(&back, "SELECT max(id) FROM counted"), ["4"]);
    assert_eq!(in_sqlite_file(&back, "SELECT x FROM noted"), ["end;"]);
}

#[test]
fn a_dump_of_the_sqlite3_program_goes_back_with_its_full_text_tables() {
    let dir = TestDir::new("sqlite-old");
    let of_today = String::from_utf8(OLD_DUMP.to_vec()).unwrap();
    let older = of_today.replace("INSERT INTO sqlite_schema(", "INSERT INTO sqlite_master(");
    assert_ne!(of_today, older);
    // Windows wrote its own line ends.
    let of_windows = of_today.replace('\n', "\r\n");
    for (n, sql) in [of_today, older, of_windows].iter().enumerate() {
        // Byte by byte: each end of a statement lies on the border of a piece.
        for piece in [1, 65536] {
            let back = dir.join(&format!("{n}-{piece}.db"));
            restore(&back, sql.as_bytes(), piece).unwrap();
            assert_eq!(health_of(&back), Health::Whole);
            assert_eq!(in_sqlite_file(&back, "SELECT title FROM ft WHERE ft MATCH 'dog'"), ["two"]);
            assert_eq!(in_sqlite_file(&back, "SELECT x FROM f4 WHERE f4 MATCH 'world'"), ["hello world"]);
            assert_eq!(in_sqlite_file(&back, "SELECT v FROM n ORDER BY id"), ["0.1", "inf"]);
            assert_eq!(in_sqlite_file(&back, "SELECT seq FROM sqlite_sequence"), ["3"]);
        }
    }
}

/// sqlite3 3.55 writes a table for its counters, `unistr` for text with control characters, and several rows
/// in one `INSERT` after `.mode insert --multiinsert 200`.
#[test]
fn a_dump_of_a_newer_sqlite3_program_goes_back() {
    let dir = TestDir::new("sqlite-newer");
    let one = include_bytes!("../../testdata/sqlite3-3.55.sql").as_slice();
    let several = include_bytes!("../../testdata/sqlite3-3.55-several-rows.sql").as_slice();
    assert!(String::from_utf8_lossy(several).contains("VALUES(1,'one',0.1),"));
    for (n, sql) in [one, several].into_iter().enumerate() {
        let back = dir.join(&format!("{n}.db"));
        restore(&back, sql, 4096).unwrap();
        assert_eq!(health_of(&back), Health::Whole);
        assert_eq!(
            in_sqlite_file(&back, "SELECT ifnull(note, 'none') FROM plain ORDER BY id"),
            ["one", "two\nlines", "none", "it's; so", "tab\t\u{1b}[1m"]
        );
        assert_eq!(in_sqlite_file(&back, "SELECT v FROM plain ORDER BY id"), ["0.1", "inf", "-1.5", "1e300", "3.0"]);
        assert_eq!(in_sqlite_file(&back, "SELECT \"a b\" || hex(x) FROM \"odd name\""), ["k00FF", "l000000"]);
        assert_eq!(in_sqlite_file(&back, "SELECT a + b FROM gen"), ["3", "6", "9"]);
        assert_eq!(in_sqlite_file(&back, "SELECT t FROM words WHERE words MATCH 'dog'"), ["a dog"]);
        assert_eq!(in_sqlite_file(&back, "SELECT seq FROM sqlite_sequence"), ["5"]);
        assert_eq!(in_sqlite_file(&back, "SELECT count(*) FROM sqlite_stat1"), ["8"]);
    }
}

/// Two real dumps of one ordinary database, by sqlite3 3.43 and by 3.55 with several rows in one `INSERT`.
fn ordinary(name: &str, then: impl Fn(&Path)) {
    let dir = TestDir::new(name);
    let old = include_bytes!("../../testdata/ordinary-3.43.sql").as_slice();
    let new = include_bytes!("../../testdata/ordinary-3.55-several-rows.sql").as_slice();
    for (n, sql) in [old, new].into_iter().enumerate() {
        let back = dir.join(&format!("{n}.db"));
        restore(&back, sql, 4096).unwrap();
        assert_eq!(health_of(&back), Health::Whole);
        then(&back);
    }
}

#[test]
fn a_view_and_a_trigger_with_a_select_come_back_and_work() {
    ordinary("sqlite-views", |back| {
        assert_eq!(in_sqlite_file(back, "SELECT name || n FROM open_items ORDER BY id"), ["apple5", "fig5"]);
        assert_eq!(in_sqlite_file(back, "SELECT i FROM counted"), ["1", "2", "3", "4", "5"]);
        // The restore itself set off no trigger.
        assert!(in_sqlite_file(back, "SELECT what FROM log").is_empty());
        sqlite_file(back, "INSERT INTO open_items(name) VALUES('kiwi');");
        assert_eq!(in_sqlite_file(back, "SELECT what FROM log"), ["added kiwi"]);
    });
}

#[test]
fn text_that_looks_like_sql_comes_back() {
    ordinary("sqlite-text", |back| {
        assert_eq!(
            in_sqlite_file(back, "SELECT body FROM letters ORDER BY id"),
            [
                "Greetings from Vienna; select one",
                "SELECT * FROM letters; -- all of them",
                "it's \"quoted\"; from\nselect\r\n;end;",
                "/* from */ ' ; ' select",
                "INSERT INTO letters VALUES(9,'x');",
            ]
        );
    });
}

#[test]
fn tables_and_columns_named_like_words_of_sql_come_back() {
    ordinary("sqlite-names", |back| {
        let rows = "SELECT \"select\" || \"from\" || [where;] || \"a\"\"b\" FROM \"from\" ORDER BY \"from\"";
        assert_eq!(in_sqlite_file(back, rows), ["select1fromx", "from2;selecty"]);
        assert_eq!(in_sqlite_file(back, "SELECT id || \"from\" FROM \"select\" ORDER BY id"), ["1from", "2select"]);
    });
}

#[test]
fn computed_columns_rules_and_partial_indexes_come_back() {
    ordinary("sqlite-rules", |back| {
        assert_eq!(in_sqlite_file(back, "SELECT name || total || shout FROM items ORDER BY id"), ["apple6APPLE", "Pear10PEAR", "fig14FIG"]);
        assert_eq!(in_sqlite_file(back, "SELECT name FROM items INDEXED BY items_open WHERE open = 1 ORDER BY name"), ["apple", "fig"]);
        assert_eq!(in_sqlite_file(back, "SELECT name FROM items INDEXED BY items_lower WHERE lower(name) = 'pear'"), ["Pear"]);
        let db = Connection::open(back).unwrap();
        for (row, rule) in [("'plum', -1, 1", "CHECK"), ("'plum', 1, 2", "CHECK"), ("'PEAR', 5, 0", "UNIQUE")] {
            let why = db.execute_batch(&format!("INSERT INTO items(name, price, open) VALUES({row});")).unwrap_err().to_string();
            assert!(why.contains(rule), "{row}: {why}");
        }
    });
}

/// The last table that counts was removed before the backup: sqlite3 3.43 wrote the line that clears the
/// counters all the same.
#[test]
fn a_dump_that_clears_counters_nobody_has_goes_back() {
    let dir = TestDir::new("sqlite-counters");
    let back = dir.join("back.db");
    let sql = b"PRAGMA foreign_keys=OFF;\nBEGIN TRANSACTION;\nCREATE TABLE t(a);\nDELETE FROM sqlite_sequence;\nCOMMIT;\n";
    restore(&back, sql, 4096).unwrap();
    assert_eq!(health_of(&back), Health::Whole);
    sqlite_file(&back, "CREATE TABLE c(id INTEGER PRIMARY KEY AUTOINCREMENT); INSERT INTO c VALUES(7);");
    assert_eq!(in_sqlite_file(&back, "SELECT seq FROM sqlite_sequence"), ["7"]);
}

#[test]
fn text_that_is_no_utf8_comes_back_from_an_old_dump() {
    let dir = TestDir::new("sqlite-bytes");
    let back = dir.join("back.db");
    let sql = b"BEGIN;\nCREATE TABLE t(a, b);\nINSERT INTO t VALUES('caf\xe9''s','ok');\nCOMMIT;\n";
    restore(&back, sql, 7).unwrap();
    assert_eq!(in_sqlite_file(&back, "SELECT typeof(a) || hex(a) || b FROM t"), ["text636166E92773ok"]);
}

#[test]
fn a_dump_that_was_cut_or_broken_off_is_no_backup() {
    let dir = TestDir::new("sqlite-cut");
    let to = dir.join("back.db");
    let whole = "BEGIN TRANSACTION;\nCREATE TABLE t(a);\nINSERT INTO t VALUES('x;y');\nCOMMIT;\n";
    restore(&to, whole.as_bytes(), 4096).unwrap();
    // The COMMIT with its `;` is what makes it whole.
    for end in 0..whole.len() - 1 {
        assert_eq!(restore(&to, &whole.as_bytes()[..end], 4096), Err(Problem::NotWhole), "{end}");
    }
    // sqlite3 ends the dump of a damaged database like this.
    let broken = whole.replace("COMMIT;", "/**** ERROR: (11) database disk image is malformed *****/\nROLLBACK; -- due to errors");
    assert_eq!(restore(&to, broken.as_bytes(), 4096), Err(Problem::Refused(Refusal::Rollback)));
}

#[test]
fn a_dump_writes_to_the_schema_only_the_row_of_a_virtual_table() {
    let row = "INSERT INTO sqlite_schema(type,name,tbl_name,rootpage,sql)VALUES(";
    let good = format!("{row}'table','w','w',0,'CREATE VIRTUAL TABLE w USING fts5(a)');");
    let open = "PRAGMA writable_schema=ON;\n";
    // The good row without the setting in front of it, and after the setting was closed.
    for sql in [good.clone(), format!("{open}PRAGMA writable_schema=OFF;\n{good}")] {
        assert_eq!(refused(&sql), Problem::Refused(Refusal::SchemaRow), "{sql}");
    }
    for values in [
        // A table that points at a page of another one.
        "'table','w','w',2,'CREATE VIRTUAL TABLE w USING fts5(a)');",
        "'table','w','w',0,'CREATE TABLE w(a)');",
        "'trigger','w','w',0,'CREATE TRIGGER w AFTER INSERT ON t BEGIN SELECT 1; END');",
        "'table','w','other',0,'CREATE VIRTUAL TABLE w USING fts5(a)');",
        "'table','w','w',0,'CREATE VIRTUAL TABLE w USING fts5(a)'||'');",
        "'table','w','w',0,'CREATE VIRTUAL TABLE w USING fts5(a)'),('table','x','x',2,'CREATE TABLE x(a)');",
    ] {
        assert_eq!(refused(&format!("{open}{row}{values}")), Problem::Refused(Refusal::SchemaRow), "{values}");
    }
    // Other words for the same table meet SQLite's defensive mode, also while the row is allowed.
    for sql in [
        "INSERT INTO main.sqlite_schema VALUES('table','w','w',2,'CREATE TABLE w(a)');",
        "UPDATE sqlite_schema SET sql = 'x';",
        "DELETE FROM sqlite_master;",
    ] {
        assert!(matches!(refused(&format!("CREATE TABLE t(a);\n{open}{sql}")), Problem::Said(_)), "{sql}");
    }
}

#[test]
fn a_dump_reaches_no_other_file() {
    let dir = TestDir::new("sqlite-reach");
    let other = dir.join("other.db");
    let at = other.display().to_string().replace('\'', "''");
    for (sql, why) in [
        (format!("ATTACH '{at}' AS a;"), Refusal::OtherFile),
        ("DETACH main;".to_string(), Refusal::OtherFile),
        (format!("VACUUM INTO '{at}';"), Refusal::OtherFile),
        (format!("SELECT load_extension('{at}');"), Refusal::Function("load_extension".to_string())),
        (format!("CREATE TABLE t(a); INSERT INTO t VALUES(load_extension('{at}'));"), Refusal::Function("load_extension".to_string())),
        ("PRAGMA trusted_schema=1;".to_string(), Refusal::Setting("trusted_schema".to_string())),
        ("PRAGMA writable_schema = 1;".to_string(), Refusal::Setting("writable_schema".to_string())),
        (format!(".output {at}\nSELECT 1;"), Refusal::Command(".output".to_string())),
        ("  .shell".to_string(), Refusal::Command(".shell".to_string())),
    ] {
        assert_eq!(refused(&sql), Problem::Refused(why), "{sql}");
        // In a transaction SQLite refuses some of them itself, before it asks.
        refused(&format!("BEGIN;\nCREATE TABLE t(a);\n{sql}\n"));
        assert!(!other.exists(), "{sql}");
    }
}

/// A few lines that would make rows until the disk is full. No statement of a dump asks for rows, so none
/// of these runs, in a trigger either.
#[test]
fn a_dump_that_makes_rows_for_ever_does_not_begin() {
    let endless = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n";
    for sql in [
        format!("CREATE TABLE t(a);\nINSERT INTO t {endless};"),
        format!("CREATE TABLE t AS {endless};"),
        format!("{endless};"),
        format!("CREATE TABLE t(a); CREATE TABLE u(a);\nCREATE TRIGGER g AFTER INSERT ON u BEGIN INSERT INTO t {endless}; END;\nINSERT INTO u VALUES(1);"),
        "CREATE TABLE t(a);\nINSERT INTO t SELECT a.a FROM t a, t b, t c;".to_string(),
        "CREATE TABLE t(a); INSERT INTO t VALUES(1); INSERT INTO t SELECT a FROM t;".to_string(),
        "CREATE TABLE t(a); INSERT INTO t SELECT 1 FROM (VALUES(1),(2)) a, (VALUES(1),(2)) b;".to_string(),
        "CREATE TABLE t(a); INSERT INTO t SELECT 1 FROM json_each('[1,2]') a, json_each('[1,2]') b;".to_string(),
        "CREATE TABLE t(a); INSERT INTO t VALUES((SELECT max(a) FROM t));".to_string(),
        // Making the view is fine, reading it in the restore is not.
        "CREATE TABLE t(a); CREATE VIEW v AS SELECT a FROM t; INSERT INTO t SELECT 1 FROM v;".to_string(),
        // Several rows in one VALUES are fine, and what hides among them is not.
        "CREATE TABLE t(a); INSERT INTO t VALUES(1),(2); INSERT INTO t VALUES(3),((SELECT 1));".to_string(),
        "CREATE TABLE t(a); UPDATE t SET a = x.a FROM t x, t y;".to_string(),
        "CREATE TABLE t(a); CREATE TRIGGER g AFTER INSERT ON t BEGIN INSERT INTO t VALUES(1),(2); END; INSERT INTO t VALUES(1);".to_string(),
    ] {
        assert_eq!(refused(&sql), Problem::Refused(Refusal::Question), "{sql}");
    }
}

#[test]
fn a_restore_ends_at_its_size_its_time_and_the_room_of_the_disk() {
    let dir = TestDir::new("sqlite-limits");
    let to = dir.join("back.db");
    let limits = Limits { size: 1 << 20, ..Limits::for_a_dump_of(0) };

    // 40 bytes of the dump are 100 KB of the database.
    let sql = format!("BEGIN;\nCREATE TABLE t(a);\n{}COMMIT;\n", "INSERT INTO t VALUES(zeroblob(100000));\n".repeat(50));
    assert_eq!(restore_within(limits, &to, sql.as_bytes(), 4096), Err(Problem::TooLarge(1 << 20)));
    assert!(fs::metadata(&to).unwrap().len() <= 1 << 20);
    // One value that is far longer than the whole dump.
    let one = b"CREATE TABLE t(a);\nINSERT INTO t VALUES(zeroblob(900000000));\n";
    assert!(matches!(restore(&to, one, 4096), Err(Problem::Said(_))));

    // A time that is over before the next statement.
    let none = Limits { time: Duration::ZERO, ..limits };
    assert_eq!(restore_within(none, &to, b"CREATE TABLE t(a);\n", 4096), Err(Problem::TooLong(Duration::ZERO)));
    // One long statement: SQLite is stopped while it runs.
    fs::write(&to, b"").unwrap();
    let mut into = Restore::into_empty(&to, Allowance::of(Limits::for_a_dump_of(0), &to)).unwrap();
    into.write_all(b"CREATE TABLE t(a);\n").unwrap();
    into.write_all("INSERT INTO t VALUES(1);\n".repeat(3000).as_bytes()).unwrap();
    into.allowance.left = Duration::from_millis(20);
    let slow = b"CREATE INDEX i ON t(length(replace(hex(zeroblob(200000 + a)), '0', 'ab')));\n";
    assert!(into.write_all(slow).is_err());
    assert!(matches!(into.problem(), Some(Problem::TooLong(_))));

    // Another program fills the disk in the meantime.
    fs::write(&to, b"").unwrap();
    let mut into = Restore::into_empty(&to, Allowance::of(limits, &to)).unwrap();
    let folder = to.parent().unwrap().to_path_buf();
    {
        let mut watch = into.watch.get();
        watch.room = Some(Room { folder: folder.clone(), keep: u64::MAX });
        watch.looked = Instant::now().checked_sub(LOOK_AT_THE_DISK).unwrap();
    }
    assert!(into.write_all(b"CREATE TABLE t(a);\n").is_err());
    assert_eq!(into.problem(), Some(Problem::DiskFull(folder, u64::MAX)));
}

/// A query of a few words that never ends. It gives no row, so nothing grows: only the time can end it.
static ENDLESS: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i AS rowid, i AS id, 'x' AS c0 FROM n WHERE i < 0";

/// Making a view runs nothing, so a dump may do it. Where the view has the name of the texts of a full-text
/// table, the check of the new file reads it, and that never came to its end.
#[test]
fn the_check_of_a_restored_database_ends_with_the_time_of_the_restore() {
    let dir = TestDir::new("sqlite-check-ends");
    let (live, back) = (dir.join("live.db"), dir.join("back.db"));
    sqlite_file(&live, "CREATE VIRTUAL TABLE w USING fts5(a, columnsize=0);");
    let whole = String::from_utf8(dump_of(&live)).unwrap();
    let texts = whole.lines().find(|line| line.starts_with("CREATE TABLE 'w_content'")).expect("the table with the texts");
    let forged = whole.replace(texts, "").replace("COMMIT;", &format!("CREATE VIEW w_content AS {ENDLESS};\nCOMMIT;"));
    restore(&back, forged.as_bytes(), 4096).unwrap();
    let time = Duration::from_millis(300);
    let mut allowance = Allowance::of(Limits { time, ..Limits::for_a_dump_of(0) }, &back);
    assert_eq!(check(&back, Depth::Full, &mut allowance), Err(Problem::TooLong(time)));
    // The count of the rows comes after the check and has what the check left.
    assert_eq!(count(&back, &mut allowance), Err(Problem::TooLong(time)));
}

/// The same in the file of a database: here the check is content, and the count of the rows reads the view.
#[test]
fn the_count_of_the_rows_of_a_restored_database_ends_with_the_time_of_the_restore() {
    let dir = TestDir::new("sqlite-count-ends");
    let file = dir.join("forged.db");
    sqlite_file(&file, &format!("CREATE VIEW v AS {ENDLESS}; CREATE VIRTUAL TABLE w USING fts5(c0, content='v', content_rowid='id');"));
    let time = Duration::from_millis(300);
    let mut allowance = Allowance::of(Limits { time, ..Limits::for_a_dump_of(0) }, &file);
    assert_eq!(count(&file, &mut allowance), Err(Problem::TooLong(time)));
}

/// One call of a function, and so one step: SQLite does not ask for the time before it is over. With no limit on
/// the length of its texts it takes about 9 seconds, and a hundred times as long with texts of ten times the length.
static ONE_LONG_STEP: &str = "SELECT 1 AS rowid, 1 AS id, instr(hex(zeroblob(600000)), hex(zeroblob(300000)) || '1') AS c0";

#[test]
fn one_call_of_a_function_cannot_hold_up_the_check_or_the_count() {
    let dir = TestDir::new("sqlite-one-step");
    let allowance = |file: &Path| Allowance::of(Limits::for_a_dump_of(fs::metadata(file).unwrap().len()), file);
    let file = dir.join("forged.db");
    sqlite_file(&file, &format!("CREATE VIEW v AS {ONE_LONG_STEP}; CREATE VIRTUAL TABLE w USING fts5(c0, content='v', content_rowid='id');"));
    let counted = count(&file, &mut allowance(&file));
    assert!(matches!(&counted, Err(Problem::Said(why)) if why.contains("too big")), "{counted:?}");

    let (live, back) = (dir.join("live.db"), dir.join("back.db"));
    sqlite_file(&live, "CREATE VIRTUAL TABLE w USING fts5(a, columnsize=0);");
    let whole = String::from_utf8(dump_of(&live)).unwrap();
    let texts = whole.lines().find(|line| line.starts_with("CREATE TABLE 'w_content'")).expect("the table with the texts");
    let forged = whole.replace(texts, "").replace("COMMIT;", &format!("CREATE VIEW w_content AS {ONE_LONG_STEP};\nCOMMIT;"));
    restore(&back, forged.as_bytes(), 4096).unwrap();
    let checked = check(&back, Depth::Full, &mut allowance(&back));
    assert!(matches!(&checked, Ok(Health::CannotTell(why)) if why.contains("too big")), "{checked:?}");
}

/// The limit on the length grows with the file, and no value is longer than the file it is in.
#[test]
fn a_file_that_is_nearly_one_long_value_is_checked_and_counted() {
    let dir = TestDir::new("sqlite-long-value");
    let file = dir.join("long.db");
    sqlite_file(&file, "CREATE TABLE t(a CHECK (length(hex(a)) = 2 * length(a))); INSERT INTO t VALUES(randomblob(3000000));");
    let mut allowance = Allowance::of(Limits::for_a_dump_of(fs::metadata(&file).unwrap().len()), &file);
    assert_eq!(check(&file, Depth::Full, &mut allowance), Ok(Health::Whole));
    assert_eq!(count(&file, &mut allowance), Ok((1, 1)));
}

/// SQLite sorted a large index in `/var/tmp`, where nobody looked at the free room. It has one folder for the
/// whole program, so this test starts itself again and is alone there.
#[test]
fn temporary_files_go_beside_the_new_database() {
    const CHILD: &str = "AZDRIVE_TEST_SQLITE_FOLDER";
    if std::env::var_os(CHILD).is_some() {
        let dir = TestDir::new("sqlite-temporary");
        let file = dir.join("new.db");
        let folder = file.parent().unwrap().to_str().unwrap();
        let other = Connection::open_in_memory().unwrap();
        let named = || other.query_row("PRAGMA temp_store_directory", [], |row| row.get::<_, String>(0)).unwrap();
        fs::write(&file, b"").unwrap();
        let _into = Restore::into_empty(&file, Allowance::of(Limits::for_a_dump_of(0), &file)).unwrap();
        assert_eq!(named(), folder);
        other.execute_batch("PRAGMA temp_store_directory='';").unwrap();
        count(&file, &mut Allowance::of(Limits::for_a_dump_of(0), &file)).unwrap();
        assert_eq!(named(), folder);
        println!("the child was here");
        return;
    }
    let test = format!("{}::temporary_files_go_beside_the_new_database", module_path!().split_once("::").unwrap().1);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    let out = child.args([test.as_str(), "--exact", "--nocapture"]).env(CHILD, "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("the child was here"), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn a_dump_calls_only_the_functions_that_a_table_needs() {
    let dir = TestDir::new("sqlite-functions");
    let back = dir.join("back.db");
    let usual = r#"BEGIN;
        CREATE TABLE t(id TEXT DEFAULT (LOWER(hex(randomblob(16)))), made TEXT DEFAULT CURRENT_TIMESTAMP, day TEXT DEFAULT (strftime('%Y', 'now')),
            data TEXT CHECK (json_valid(data)), kind TEXT AS (data ->> '$.kind') STORED, mail TEXT CHECK (mail LIKE '%@%' AND mail NOT GLOB '* *'));
        CREATE INDEX i ON t(coalesce(json_extract(data, '$.n'), 0), substr(mail, 1, instr(mail, '@')));
        INSERT INTO t(data, mail) VALUES('{"kind":"a","n":2}', replace('ann|example.org', '|', char(64)));
        COMMIT;"#;
    restore(&back, usual.as_bytes(), 4096).unwrap();
    assert_eq!(in_sqlite_file(&back, "SELECT kind || mail || length(id) FROM t"), ["aann@example.org32"]);

    for (call, name) in [("sqlite_version()", "sqlite_version"), ("rtreecheck('main', 't')", "rtreecheck"), ("last_insert_rowid()", "last_insert_rowid")] {
        let sql = format!("CREATE TABLE t(a);\nINSERT INTO t VALUES({call});");
        assert_eq!(refused(&sql), Problem::Refused(Refusal::Function(name.to_string())), "{call}");
    }
}

/// A database that comes from somebody else can have a schema that does more than it says. SQLite has two
/// settings against that, and each database is opened with both.
#[test]
fn a_database_that_is_opened_cannot_change_its_schema_or_look_around_by_itself() {
    let dir = TestDir::new("sqlite-opened");
    let file = dir.join("foreign.db");
    sqlite_file(&file, "CREATE TABLE t(a); CREATE VIRTUAL TABLE w USING fts5(a); CREATE VIEW v AS SELECT file FROM pragma_database_list;");
    let db = open(&file, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
    let why = |sql: &str| db.execute_batch(sql).expect_err(sql).to_string();
    // The defensive mode: the tables behind a virtual table, and the schema, also when a statement asks to open it.
    let shadow = why("INSERT INTO w_content VALUES(1, 'x');");
    assert!(shadow.contains("may not be modified"), "{shadow}");
    let schema = why("PRAGMA writable_schema=ON; DELETE FROM sqlite_schema;");
    assert!(schema.contains("may not be modified"), "{schema}");
    // The schema is not trusted: a view that asks where the file lies is refused, and the same question from us is answered.
    let view = why("SELECT file FROM v;");
    assert!(view.contains("unsafe use"), "{view}");
    db.execute_batch("SELECT file FROM pragma_database_list;").unwrap();
}

#[test]
fn the_limits_grow_with_the_dump() {
    let small = Limits::for_a_dump_of(300);
    assert_eq!((small.size, small.time.as_secs()), (1 << 30, 3600));
    let large = Limits::for_a_dump_of(100 << 30);
    assert_eq!((large.size, large.time.as_secs()), (2000 << 30, 3600 + 102_400));
}

#[test]
fn a_dump_that_stops_early_is_an_error_for_its_reader() {
    let dir = TestDir::new("sqlite-stops");
    let live = dir.join("live.db");
    crate::tools_harness::damaged_sqlite_file(&live);
    let mut end = None;
    let got = dump(&live, |from| end = Some(std::io::copy(from, &mut std::io::sink())));
    assert!(matches!(got, Err(Problem::Damaged(_))), "{got:?}");
    assert!(end.unwrap().is_err(), "the upload must not take it for a whole dump");
}

#[test]
fn a_reader_that_stops_ends_the_dump() {
    let dir = TestDir::new("sqlite-reader");
    let live = dir.join("live.db");
    // Far more than the pieces that may wait.
    sqlite_file(
        &live,
        "CREATE TABLE t(a); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200) INSERT INTO t SELECT zeroblob(10000) FROM n;",
    );
    let got = dump(&live, |from| {
        let mut few = [0; 10];
        from.read_exact(&mut few).unwrap();
        few
    });
    assert_eq!(&got.unwrap(), b"PRAGMA for");
}

/// A program works with the database while it is copied, and its rows are still in the log.
#[test]
fn an_open_database_with_a_log_is_copied_as_it_is_now() {
    let dir = TestDir::new("sqlite-wal");
    let live = dir.join("live.db");
    let program = Connection::open(&live).unwrap();
    program
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE t(a); INSERT INTO t VALUES('in the log');")
        .unwrap();
    assert!(has_a_wal(&live).unwrap());
    // A change that is not finished belongs to no backup.
    program.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES('half');").unwrap();

    let to = dir.join("copy.db");
    copy(&live, &to).unwrap();
    assert_eq!(in_sqlite_file(&to, "SELECT a FROM t"), ["in the log"]);
    let back = dir.join("back.db");
    restore(&back, &dump_of(&live), 4096).unwrap();
    assert_eq!(in_sqlite_file(&back, "SELECT a FROM t"), ["in the log"]);

    program.execute_batch("COMMIT;").unwrap();
    assert_eq!(in_sqlite_file(&live, "SELECT count(*) FROM t"), ["2"]);
}

#[test]
fn what_is_no_database_says_so() {
    let dir = TestDir::new("sqlite-none");
    let to = dir.join("copy.db");
    let gone = dir.join("gone.db");
    assert!(matches!(copy(&gone, &to), Err(Problem::CannotOpen(_))));
    assert!(!gone.exists(), "a wrong path makes no empty database");
    assert!(matches!(dump(&gone, |_| ()), Err(Problem::CannotOpen(_))));
    assert!(!gone.exists());

    let text = dir.join("text.db");
    fs::write(&text, "a letter, and no database at all. ".repeat(200)).unwrap();
    assert!(matches!(dump(&text, |_| ()), Err(Problem::Damaged(_))));
    assert!(matches!(check(&text, Depth::Quick, &mut Allowance::without_end()), Ok(Health::Damaged(_))));
}

/// A name that looks like an address with settings is a file name.
#[test]
fn a_file_name_is_never_a_uri() {
    let name = Path::new("file:app.db?mode=memory");
    assert_eq!(spelled(name), Path::new(".").join(name));
}

#[test]
fn a_row_too_many_digits_long_keeps_its_number() {
    for value in [0.1, 0.1 + 0.2, 1.0, -0.0, 1e15, 1e22, 1.0 / 3.0, 5e-324, f64::MAX, f64::MIN_POSITIVE] {
        assert_eq!(number(value).parse::<f64>().unwrap().to_bits(), value.to_bits(), "{value}");
        assert!(number(value).contains(['.', 'e']), "{value} is no whole number");
    }
}

#[test]
fn the_end_of_a_statement_is_found() {
    let ends = |sql: &str| {
        let mut splitter = Splitter::default();
        sql.bytes().filter(|byte| splitter.step(*byte)).count()
    };
    for (sql, statements) in [
        ("SELECT 1; SELECT 2;", 2),
        ("SELECT ';', \";\", [;], `;`;", 1),
        ("SELECT 'it''s;';", 1),
        ("-- a;\nSELECT 1; /* ; **/", 1),
        ("SELECT 4 - 2 / 1;", 1),
        ("CREATE TEMP TRIGGER t AFTER INSERT ON a BEGIN SELECT 1; SELECT CASE 1 WHEN 1 THEN 2 END; END;", 1),
        ("CREATE TABLE trigger_log(a); SELECT 1;", 2),
        ("CREATE TRIGGER t AFTER INSERT ON a BEGIN SELECT 1;", 0),
    ] {
        assert_eq!(ends(sql), statements, "{sql}");
    }
    assert_eq!(ended("CREATE TABLE t(a)"), "CREATE TABLE t(a);\n");
    assert_eq!(ended("CREATE TABLE t(a) -- note"), "CREATE TABLE t(a) -- note\n;\n");
    assert_eq!(ended("CREATE TABLE t(a) /* note"), "CREATE TABLE t(a) /* note*/;\n");
}
