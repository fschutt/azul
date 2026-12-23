use super::*;

fn plain() -> Reading {
    Reading::of("STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION", "utf8mb4")
}

/// The texts a server of this kind gets for these of the app, in a session that reads as `reading`.
fn said(server: Server, reading: Option<Reading>, texts: &[&str]) -> Vec<String> {
    let mut words = Translator::new(server);
    texts.iter().map(|text| words.translate(text.as_bytes(), true, &mut || reading).unwrap_or_else(|| (*text).to_string())).collect()
}

fn tidb(text: &str) -> String {
    said(Server::TiDb, Some(plain()), &[text]).remove(0)
}

/// What WordPress 7.2 sends at its start, for its tables and for a list of posts.
static WORDPRESS: [&str; 4] = [
    "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_520_ci'",
    "CREATE TABLE wp_terms (\n name varchar(200) NOT NULL default '',\n PRIMARY KEY  (term_id)\n) DEFAULT CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_520_ci",
    "SELECT SQL_CALC_FOUND_ROWS  wp_posts.ID\n\t\t\t\t\t FROM wp_posts \n\t\t\t\t\t WHERE 1=1  AND ((wp_posts.post_type = 'post'))\n\t\t\t\t\t \n\t\t\t\t\t ORDER BY wp_posts.post_date DESC\n\t\t\t\t\t LIMIT 0, 10",
    "SELECT FOUND_ROWS()",
];

#[test]
fn mysql_and_mariadb_get_every_text_as_it_is_and_nothing_is_asked() {
    for name in ["8.4.6", "11.4.14-MariaDB-ubu2404", "5.7.44-log", ""] {
        assert_eq!(Server::of(name), Server::MySql, "{name}");
        assert!(Server::of(name).translations().is_empty() && Server::of(name).keeps_read_only());
    }
    let mut words = Translator::new(Server::MySql);
    for text in WORDPRESS {
        assert_eq!(words.translate(text.as_bytes(), true, &mut || panic!("asked")), None);
    }
    assert_eq!(collation(Server::MySql, "utf8mb4_unicode_520_ci"), None);
    for name in ["8.0.11-TiDB-v8.5.8", "5.7.28-TiDB-Serverless", "TiDB Server (Apache License 2.0) Community Edition, MySQL 8.0 compatible"] {
        assert_eq!(Server::of(name), Server::TiDb, "{name}");
        assert!(!Server::of(name).keeps_read_only());
    }
}

#[test]
fn wordpress_is_understood_by_tidb() {
    let said = said(Server::TiDb, None, &WORDPRESS);
    assert_eq!(said[0], "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_ci'");
    assert_eq!(said[1], WORDPRESS[1].replace("_520", ""));
    assert_eq!(said[2], WORDPRESS[2].replace("SQL_CALC_FOUND_ROWS", ""));
    let inner = &said[2][..said[2].find("LIMIT").unwrap()];
    assert_eq!(said[3], format!("SELECT (SELECT COUNT(*) FROM ({inner}\n) AS azl_found) AS `FOUND_ROWS()`"));
}

#[test]
fn a_collation_changes_only_where_it_is_a_name_and_only_when_it_ignores_the_same() {
    for (name, expected) in [
        ("utf8mb4_unicode_520_ci", "utf8mb4_unicode_ci"),
        ("UTF8MB4_UCA1400_AI_CI", "utf8mb4_unicode_ci"),
        ("utf8mb4_german2_ci", "utf8mb4_unicode_ci"),
        ("utf8_unicode_520_ci", "utf8_unicode_ci"),
        // Known to TiDB, or one that tells apart what the other one does not.
        ("utf8mb4_general_ci", "utf8mb4_general_ci"),
        ("utf8mb4_unicode_ci", "utf8mb4_unicode_ci"),
        ("utf8mb4_0900_ai_ci", "utf8mb4_0900_ai_ci"),
        ("utf8mb4_bin", "utf8mb4_bin"),
        ("utf8mb4_0900_as_ci", "utf8mb4_0900_as_ci"),
        ("utf8mb4_0900_as_cs", "utf8mb4_0900_as_cs"),
        ("latin1_german1_ci", "latin1_german1_ci"),
    ] {
        for (before, after) in [("COLLATE ", ""), ("collate=", " ENGINE=InnoDB"), ("COLLATE = '", "'"), ("COLLATE `", "`"), ("Collate/* c */\"", "\"")] {
            assert_eq!(tidb(&format!("ALTER TABLE t CONVERT TO CHARACTER SET utf8mb4 {before}{name}{after}")), format!("ALTER TABLE t CONVERT TO CHARACTER SET utf8mb4 {before}{expected}{after}"));
        }
    }
    let twice = "SELECT a COLLATE utf8mb4_unicode_520_ci FROM t ORDER BY b COLLATE utf8mb4_unicode_520_ci LIMIT 5";
    assert_eq!(tidb(twice), twice.replace("_520", ""));
    for same in [
        "INSERT INTO wp_posts (post_content) VALUES ('ALTER TABLE t COLLATE utf8mb4_unicode_520_ci')",
        "SELECT * FROM t WHERE a = 'COLLATE' AND b = 'utf8mb4_unicode_520_ci'",
        "SELECT `COLLATE`, 'utf8mb4_unicode_520_ci' FROM t",
        "SELECT 1 /* COLLATE utf8mb4_unicode_520_ci */",
        "SELECT 1 -- COLLATE utf8mb4_unicode_520_ci",
        "SELECT * FROM information_schema.columns WHERE collation_name = 'utf8mb4_unicode_520_ci'",
        "CREATE TABLE t (a INT) COLLATE",
        "CREATE TABLE t (a INT) COLLATE '",
        "CREATE TABLE t (a INT) COLLATE 'é",
        "CREATE TABLE t (a INT) COLLATE 520",
    ] {
        assert_eq!(tidb(same), same);
    }
}

/// Where a string ends depends on the session. A text that another reading would cut elsewhere is read as the session reads it, and passes
/// as it is when nobody knows how that is.
#[test]
fn nothing_inside_a_string_changes_however_the_session_reads() {
    let backslash = plain();
    let none = Reading { backslash: false, ..backslash };
    let ansi = Reading { ansi_quotes: true, ..backslash };
    let gbk = Reading::of("", "gbk");
    // In the first reading the string goes on to the end; in the second it ends at its backslash, and a collation follows.
    let text = r"INSERT INTO t VALUES ('a\' COLLATE utf8mb4_unicode_520_ci -- ')";
    let changed = r"INSERT INTO t VALUES ('a\' COLLATE utf8mb4_unicode_ci -- ')";
    for (reading, expected) in [(Some(backslash), text), (Some(none), changed), (None, text)] {
        assert_eq!(said(Server::TiDb, reading, &[text]), [expected], "{reading:?}");
    }
    // `"` holds a string, or a name in which a backslash is a character.
    let text = r#"SELECT "a\" COLLATE utf8mb4_unicode_520_ci FROM t -- ""#;
    for (reading, expected) in [(backslash, text), (ansi, r#"SELECT "a\" COLLATE utf8mb4_unicode_ci FROM t -- ""#)] {
        assert_eq!(said(Server::TiDb, Some(reading), &[text]), [expected], "{reading:?}");
    }
    let umlaut = "SELECT 'Straße' COLLATE utf8mb4_unicode_520_ci";
    assert_eq!(said(Server::TiDb, Some(gbk), &[umlaut]), [umlaut], "a letter may take the quote with it there");
    assert_eq!(tidb(umlaut), "SELECT 'Straße' COLLATE utf8mb4_unicode_ci");
    // Bytes that are no UTF-8 pass, and so does a text that is long.
    assert_eq!(Translator::new(Server::TiDb).translate(b"SELECT '\xff' COLLATE utf8mb4_unicode_520_ci", true, &mut || Some(backslash)), None);
    let long = format!("INSERT INTO t VALUES ('{}' COLLATE utf8mb4_unicode_520_ci)", "x".repeat(MAX_TEXT));
    assert_eq!(tidb(&long), long);
}

#[test]
fn the_session_is_asked_only_when_it_matters_and_again_after_it_may_have_changed() {
    let asked = std::cell::Cell::new(0);
    let mut words = Translator::new(Server::TiDb);
    let mut say = |text: &str| {
        words.translate(text.as_bytes(), true, &mut || {
            asked.set(asked.get() + 1);
            Some(plain())
        });
        asked.get()
    };
    let search = r"SELECT SQL_CALC_FOUND_ROWS ID FROM p WHERE t LIKE '%it\'s%' LIMIT 0, 10";
    assert_eq!(say("SELECT SQL_CALC_FOUND_ROWS ID FROM p LIMIT 0, 10"), 0);
    assert_eq!(say(r"INSERT INTO p VALUES ('it\'s')"), 0, "nothing to translate");
    assert_eq!((say(search), say("INSERT INTO p VALUES (1)"), say("SELECT 1"), say(search)), (1, 1, 1, 1));
    assert_eq!((say("SET SESSION sql_mode='ANSI_QUOTES'"), say(search), say(search)), (1, 2, 2));
    assert_eq!((say("/*!40101 SET sql_mode='' */"), say(search)), (2, 3));
    words.forget();
    words.translate(search.as_bytes(), true, &mut || {
        asked.set(asked.get() + 1);
        None
    });
    assert_eq!(asked.get(), 4);
}

#[test]
fn the_count_belongs_to_the_last_statement_with_rows() {
    let of = |between: &str| said(Server::TiDb, Some(plain()), &["SELECT SQL_CALC_FOUND_ROWS a FROM t LIMIT 5", between, "SELECT FOUND_ROWS()"]).remove(2);
    for between in ["INSERT INTO p VALUES (1)", "SET @asked = 1", "START TRANSACTION", "rollback", "COMMIT", "DROP TABLE p"] {
        assert!(of(between).starts_with("SELECT (SELECT COUNT(*) FROM (SELECT  a FROM t "), "{between}: {}", of(between));
    }
    for between in ["SELECT 1", "SHOW TABLES", "DESCRIBE t", "SET sql_mode = 'NO_BACKSLASH_ESCAPES'", "set names gbk", "SET CHARACTER SET gbk", "SET character_set_client = gbk"] {
        assert_eq!(of(between), "SELECT FOUND_ROWS()", "{between}");
    }
}

/// The text without the word, and the rows that `FOUND_ROWS()` counts.
#[test]
fn the_rows_of_a_list_are_counted_without_its_limit() {
    for (text, counts) in [
        ("SELECT SQL_CALC_FOUND_ROWS a FROM t LIMIT 5", "SELECT  a FROM t "),
        ("select sql_calc_found_rows a from t limit 5 offset 10;", "select  a from t "),
        ("SELECT DISTINCT SQL_CALC_FOUND_ROWS a FROM t LIMIT 0,5", "SELECT DISTINCT  a FROM t "),
        ("SELECT SQL_CALC_FOUND_ROWS DISTINCT u.ID FROM u WHERE x IN (SELECT y FROM z LIMIT 3) GROUP BY u.ID HAVING COUNT(*) > 1 ORDER BY u.n LIMIT 20", "SELECT  DISTINCT u.ID FROM u WHERE x IN (SELECT y FROM z LIMIT 3) GROUP BY u.ID HAVING COUNT(*) > 1 ORDER BY u.n "),
        ("SELECT SQL_CALC_FOUND_ROWS a FROM t UNION ALL SELECT a FROM s LIMIT 5", "SELECT  a FROM t UNION ALL SELECT a FROM s "),
        (r"SELECT SQL_CALC_FOUND_ROWS a FROM t WHERE b LIKE '%LIMIT 5\' SQL_CALC_FOUND_ROWS%' LIMIT 5", r"SELECT  a FROM t WHERE b LIKE '%LIMIT 5\' SQL_CALC_FOUND_ROWS%' "),
        ("SELECT SQL_CALC_FOUND_ROWS a FROM t -- all of them\n LIMIT 5", "SELECT  a FROM t -- all of them\n "),
        ("SELECT SQL_CALC_FOUND_ROWS a COLLATE utf8mb4_unicode_520_ci FROM t LIMIT 5", "SELECT  a COLLATE utf8mb4_unicode_ci FROM t "),
    ] {
        let said = said(Server::TiDb, Some(plain()), &[text, "SELECT FOUND_ROWS()"]);
        let word = text.to_uppercase().find("SQL_CALC_FOUND_ROWS").unwrap();
        assert_eq!(said[0], format!("{}{}", &text[..word], &text[word + 19..]).replace("_520", ""), "{text}");
        assert_eq!(said[1], format!("SELECT (SELECT COUNT(*) FROM ({counts}\n) AS azl_found) AS `FOUND_ROWS()`"), "{text}");
    }
    // Without a limit the server's own count is the right one.
    assert_eq!(said(Server::TiDb, None, &["SELECT SQL_CALC_FOUND_ROWS a FROM t FOR UPDATE", "SELECT FOUND_ROWS()"]), ["SELECT  a FROM t FOR UPDATE", "SELECT FOUND_ROWS()"]);
}

#[test]
fn a_count_belongs_to_the_last_statement_with_rows_and_stands_in_its_place() {
    static LIST: &str = "SELECT SQL_CALC_FOUND_ROWS a FROM t LIMIT 5";
    static COUNT: &str = "(SELECT COUNT(*) FROM (SELECT  a FROM t \n) AS azl_found)";
    for (between, counted) in [
        (vec![], true),
        (vec!["INSERT INTO log VALUES (1)", "UPDATE t SET a = 1", "COMMIT"], true),
        (vec!["SELECT 1"], false),
        (vec!["SHOW TABLES"], false),
        (vec!["SET @a = 1", "START TRANSACTION"], true),
        (vec!["SET SESSION sql_mode=''"], false),
        (vec!["SELECT FOUND_ROWS()"], false),
        (vec!["CALL p()"], false),
    ] {
        let mut texts = vec![LIST];
        texts.extend(&between);
        texts.push("SELECT FOUND_ROWS()");
        assert_eq!(said(Server::TiDb, None, &texts).last().unwrap().contains(COUNT), counted, "{between:?}");
    }
    for (text, expected) in [
        ("SELECT FOUND_ROWS() AS total", format!("SELECT {COUNT} AS total")),
        ("SELECT found_rows ( ) total;", format!("SELECT {COUNT} total;")),
        ("SELECT FOUND_ROWS(), 1", format!("SELECT {COUNT} AS `FOUND_ROWS()`, 1")),
        ("SELECT FOUND_ROWS() + 1", format!("SELECT {COUNT} + 1")),
        ("SELECT 'FOUND_ROWS()', `FOUND_ROWS` FROM t", "SELECT 'FOUND_ROWS()', `FOUND_ROWS` FROM t".to_string()),
        ("INSERT INTO log SELECT FOUND_ROWS()", "INSERT INTO log SELECT FOUND_ROWS()".to_string()),
    ] {
        assert_eq!(said(Server::TiDb, None, &[LIST, text])[1], expected);
    }
    // A statement that is prepared runs later and with values that are not here: it passes, its collation in the words of the server.
    let mut words = Translator::new(Server::TiDb);
    assert_eq!(words.translate(LIST.as_bytes(), true, &mut || None).unwrap(), LIST.replace("SQL_CALC_FOUND_ROWS", ""));
    assert_eq!(words.translate(b"SELECT SQL_CALC_FOUND_ROWS a FROM t WHERE b = ? LIMIT ?", false, &mut || None), None);
    assert_eq!(words.translate(b"SELECT a COLLATE utf8mb4_unicode_520_ci FROM t WHERE b = ?", false, &mut || None).unwrap(), "SELECT a COLLATE utf8mb4_unicode_ci FROM t WHERE b = ?");
    assert!(words.translate(b"SELECT FOUND_ROWS()", true, &mut || None).unwrap().contains(COUNT), "to prepare is not to run");
}

/// A second run would do something, or the count would not be the one of the list: the server says what it thinks of the text.
#[test]
fn what_cannot_simply_run_twice_passes_as_it_is() {
    for text in [
        "SELECT SQL_CALC_FOUND_ROWS a FROM t LIMIT 5 FOR UPDATE",
        "SELECT SQL_CALC_FOUND_ROWS a FROM t LIMIT 5 INTO @x",
        "SELECT SQL_CALC_FOUND_ROWS a INTO @x FROM t LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS @n := @n + 1, a FROM t LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS SLEEP(1), GET_LOCK('a', 1) FROM t LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS NEXTVAL(s) FROM t LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS NEXT VALUE FOR s FROM t LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS LAST_INSERT_ID(a) FROM t LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS a FROM t) x LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS a FROM (SELECT 1 LIMIT 5",
        "SELECT SQL_CALC_FOUND_ROWS a FROM t /*! LIMIT 5 */",
        "(SELECT SQL_CALC_FOUND_ROWS a FROM t LIMIT 5)",
        "SELECT a, SQL_CALC_FOUND_ROWS FROM t LIMIT 5",
        "SELECT `SQL_CALC_FOUND_ROWS` FROM t LIMIT 5",
        "SELECT",
        "SELECT SQL_CALC_FOUND_ROWS SQL_CALC_FOUND_ROWS a FROM t LIMIT 5",
        "FOUND_ROWS",
    ] {
        assert_eq!(said(Server::TiDb, Some(plain()), &[text, "SELECT FOUND_ROWS()"]), [text, "SELECT FOUND_ROWS()"]);
    }
}

fn grants(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_string()).collect()
}

/// The lines are ones of TiDB 7.5.8 and 8.5.8, of MySQL 8.4 and of MariaDB 11.4.
#[test]
fn only_the_right_to_read_counts_as_reading_alone() {
    for reads in [
        &["GRANT USAGE ON *.* TO 'abc123.read'@'%'", "GRANT SELECT ON `wp`.* TO 'abc123.read'@'%'"][..],
        &["GRANT SELECT,SHOW VIEW ON *.* TO 'abc123.r1'@'%'"],
        &["GRANT SELECT(`id`) ON `wp`.`t` TO 'abc123.r3'@'%'"],
        &["GRANT SELECT(id, `insert`) ON `wp`.`t` TO 'u'@'%'"],
        &["GRANT SELECT ON `TO`.* TO `u`@`%`"],
    ] {
        assert_eq!(reads_alone(&grants(reads)), Rights::Reads(Vec::new()), "{reads:?}");
    }
    assert_eq!(reads_alone(&grants(&["GRANT USAGE ON *.* TO 'u'@'%'", "GRANT 'role_rw'@'%' TO 'u'@'%'", "GRANT `a`@`%`,`b`@`%` TO `u`@`%`"])), Rights::Reads(grants(&["'role_rw'@'%'", "`a`@`%`,`b`@`%`"])));
    for (more, said) in [
        (&["GRANT USAGE ON *.* TO 'u'@'%'", "GRANT ALL PRIVILEGES ON `wp`.* TO 'u'@'%'"][..], "GRANT ALL PRIVILEGES ON `wp`.*"),
        (&["GRANT SELECT,INSERT ON `wp`.* TO 'u'@'%'"], "GRANT SELECT,INSERT ON `wp`.*"),
        (&["GRANT SELECT ON `wp`.`t` TO 'u'@'%' WITH GRANT OPTION"], "GRANT SELECT ON `wp`.`t`"),
        (&["GRANT SELECT(a), UPDATE(b) ON `wp`.`t` TO 'u'@'%'"], "GRANT SELECT(a), UPDATE(b) ON `wp`.`t`"),
        (&["GRANT CREATE VIEW ON `wp`.* TO 'u'@'%'"], "GRANT CREATE VIEW ON `wp`.*"),
        (&["GRANT SELECT, FILE ON *.* TO 'u'@'%'"], "GRANT SELECT, FILE ON *.*"),
        (&["GRANT SYSTEM_VARIABLES_ADMIN ON *.* TO 'u'@'%'"], "GRANT SYSTEM_VARIABLES_ADMIN ON *.*"),
        (&["GRANT PROXY ON ''@'' TO 'u'@'%'"], "GRANT PROXY ON ''@''"),
        (&["GRANT role_rw TO 'u'@'%'"], "GRANT role_rw"),
        (&["GRANT TO 'u'@'%'"], "GRANT"),
        (&["something else"], "something else"),
        (&[], "no rights are named"),
    ] {
        assert_eq!(reads_alone(&grants(more)), Rights::More(said.to_string()), "{more:?}");
    }
}

/// A role that is not switched on is only named in the list, and the app can switch it on.
#[test]
fn the_rights_of_every_role_count() {
    let own = ["GRANT SELECT ON `wp`.* TO 'u'@'%'", "GRANT 'rw'@'%' TO 'u'@'%'", "GRANT 'ro'@'%' TO 'u'@'%'"];
    let ask = |with_roles: &[&str]| {
        let mut asked = Vec::new();
        let result = only_reads(&mut |question| {
            asked.push(question.to_string());
            Ok(grants(if question == "SHOW GRANTS" { &own } else { with_roles }))
        });
        assert_eq!(asked, ["SHOW GRANTS", "SHOW GRANTS FOR CURRENT_USER() USING 'rw'@'%', 'ro'@'%'"]);
        result
    };
    ask(&own).unwrap();
    let refused = |result: Result<(), RelayError>| match result {
        Err(RelayError::BadConfig(why)) => why,
        other => panic!("{other:?}"),
    };
    let why = refused(ask(&["GRANT SELECT,INSERT ON `wp`.* TO 'u'@'%'", own[1], own[2]]));
    assert!(why.contains("need a database user with SELECT alone") && why.ends_with("GRANT SELECT,INSERT ON `wp`.*") && !why.contains("'u'"), "{why}");
    assert!(refused(ask(&[own[0], own[1], own[2], "GRANT 'deeper'@'%' TO 'u'@'%'"])).contains("a role inside a role"));
    // An error of the server is no yes.
    assert_eq!(only_reads(&mut |_| Err(RelayError::Io("gone".into()))).unwrap_err().to_string(), "gone");
}

/// A statement of a visitor is prepared, and its values come beside it: the count takes the ones before the limit.
#[test]
fn a_statement_of_a_visitor_counts_with_the_values_before_its_limit() {
    let count = |inner: &str, values: usize| Some((format!("SELECT COUNT(*) FROM ({inner}\n) AS azl_found"), values));
    for (sql, text, expected) in [
        ("SELECT SQL_CALC_FOUND_ROWS id FROM t WHERE a = ? AND b > ? ORDER BY id LIMIT ?, ?", "SELECT  id FROM t WHERE a = ? AND b > ? ORDER BY id LIMIT ?, ?", count("SELECT  id FROM t WHERE a = ? AND b > ? ORDER BY id ", 2)),
        ("SELECT SQL_CALC_FOUND_ROWS id FROM t WHERE a IN (SELECT ? LIMIT ?) LIMIT ? OFFSET ?", "SELECT  id FROM t WHERE a IN (SELECT ? LIMIT ?) LIMIT ? OFFSET ?", count("SELECT  id FROM t WHERE a IN (SELECT ? LIMIT ?) ", 2)),
        ("SELECT SQL_CALC_FOUND_ROWS id FROM t WHERE a = ?", "SELECT  id FROM t WHERE a = ?", None),
        ("SELECT id FROM t WHERE a = ? COLLATE utf8mb4_unicode_520_ci", "SELECT id FROM t WHERE a = ? COLLATE utf8mb4_unicode_ci", None),
    ] {
        assert_eq!(of_visitor(Server::TiDb, sql), Some(Said { text: text.to_string(), count: expected }), "{sql}");
        assert_eq!(of_visitor(Server::MySql, sql), None);
    }
    for same in ["SELECT id FROM t WHERE a = ? LIMIT ?", "SELECT SQL_CALC_FOUND_ROWS id FROM t LIMIT ? FOR UPDATE"] {
        assert_eq!(of_visitor(Server::TiDb, same), None, "{same}");
    }
}

#[test]
fn a_right_that_cannot_be_read_is_never_left_out() {
    let text = |text: &str| BindValue::Text(text.to_string());
    let usage = text("GRANT USAGE ON *.* TO 'u'@'%'");
    assert_eq!(lines(&[vec![usage.clone()], vec![text("b")]]).unwrap().len(), 2);
    for odd in [BindValue::Blob(b"GRANT ALL PRIVILEGES ON `\xd6\xd0`.* TO 'u'@'%'".to_vec()), BindValue::Null, BindValue::Int(1)] {
        assert!(matches!(lines(&[vec![usage.clone()], vec![odd]]), Err(RelayError::BadConfig(_))));
    }
}

/// A statement that sets something is read as the session read before it, and the next one as it reads then.
#[test]
fn a_statement_that_changes_the_reading_is_the_last_one_of_the_old_reading() {
    let mut words = Translator::new(Server::TiDb);
    let now = std::cell::Cell::new(plain());
    let mut say = |text: &str| words.translate(text.as_bytes(), true, &mut || Some(now.get()));
    assert_eq!(say(r"SET @a = 'it\'s' COLLATE utf8mb4_unicode_520_ci, sql_mode = 'NO_BACKSLASH_ESCAPES'").unwrap(), r"SET @a = 'it\'s' COLLATE utf8mb4_unicode_ci, sql_mode = 'NO_BACKSLASH_ESCAPES'");
    now.set(Reading { backslash: false, ..plain() });
    let text = r"SELECT 'a\' COLLATE utf8mb4_unicode_520_ci, ' COLLATE utf8mb4_unicode_520_ci'";
    assert_eq!(say(text).unwrap(), r"SELECT 'a\' COLLATE utf8mb4_unicode_ci, ' COLLATE utf8mb4_unicode_520_ci'");
}

#[test]
fn a_setting_is_named_in_capitals_and_with_accents() {
    for (word, same) in [("TX_READ_ONLY", true), ("TX_RéAD_ONLY", true), ("TX_READ_ONLYX", false), ("TX_READ_ONL", false), ("AX_READ_ONLY", false)] {
        assert_eq!(names(word, "TX_READ_ONLY"), same, "{word}");
    }
}
