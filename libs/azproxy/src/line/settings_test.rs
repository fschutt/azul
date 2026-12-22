use super::*;

fn about() -> About {
    About { number: 7, database: "main".into(), last_insert_id: 42, affected: 3, found_rows: Some(9), warnings: vec![(1105, "cut".into())] }
}

fn one(text: &str) -> Option<(String, Option<String>)> {
    match answer(text, &about())? {
        Own::Rows(names, rows) if rows.len() == 1 && names.len() == 1 => Some((names[0].clone(), rows[0][0].clone())),
        other => panic!("{text}: {other:?}"),
    }
}

/// What drivers and frameworks send, as they write it.
#[test]
fn the_settings_of_drivers_are_answered_without_a_database() {
    let fine = [
        "SET NAMES utf8mb4",
        "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_520_ci'",
        "set names \"utf8\";",
        "SET CHARACTER SET utf8mb4",
        "SET SESSION sql_mode='NO_AUTO_VALUE_ON_ZERO,NO_ENGINE_SUBSTITUTION'",
        "set session sql_mode=''",
        "SET sql_mode = 'ANSI'",
        "SET @@SESSION.sql_mode = CONCAT(@@sql_mode, ',STRICT_TRANS_TABLES')",
        "set names 'utf8mb4' collate 'utf8mb4_unicode_ci', SESSION sql_mode='ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES'",
        "SET time_zone = '+00:00'",
        "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED",
        "SET time_zone := 'SYSTEM', SESSION wait_timeout = 5",
        "SET wait_timeout=100",
    ];
    for text in fine {
        assert_eq!(answer(text, &about()), Some(Own::Fine), "{text}");
    }
    assert_eq!(one("SELECT @@SESSION.sql_mode"), Some(("@@SESSION.sql_mode".into(), Some("STRICT_TRANS_TABLES,NO_ENGINE_SUBSTITUTION".into()))));
    assert_eq!(one("select version()"), Some(("version()".into(), Some(VERSION.into()))));
    assert_eq!(one("SELECT @@version AS v LIMIT 1"), Some(("v".into(), Some(VERSION.into()))));
    assert_eq!(one("SELECT LAST_INSERT_ID()"), Some(("LAST_INSERT_ID()".into(), Some("42".into()))));
    assert_eq!(one("SELECT FOUND_ROWS()"), Some(("FOUND_ROWS()".into(), Some("9".into()))));
    assert_eq!(one("SELECT 1"), Some(("1".into(), Some("1".into()))));
    let two = answer("SELECT DATABASE(), CONNECTION_ID() AS 'id'", &about()).unwrap();
    assert_eq!(two, Own::Rows(vec!["DATABASE()".into(), "id".into()], vec![vec![Some("main".into()), Some("7".into())]]));
    let Some(Own::Rows(_, rows)) = answer("SHOW VARIABLES LIKE 'character_set_%'", &about()) else { panic!() };
    assert_eq!(rows.len(), 5);
    let Some(Own::Rows(_, rows)) = answer("SHOW SESSION VARIABLES LIKE 'sql_mode'", &about()) else { panic!() };
    assert_eq!(rows.len(), 1);
    let Some(Own::Rows(_, rows)) = answer("SHOW WARNINGS", &about()) else { panic!() };
    assert_eq!(rows[0][2].as_deref(), Some("cut"));
}

#[test]
fn transactions_are_told_apart_from_settings() {
    for text in ["BEGIN", "begin work;", "START TRANSACTION", "START TRANSACTION READ ONLY"] {
        assert_eq!(answer(text, &about()), Some(Own::Begin), "{text}");
    }
    // A program that counts on it has to know that it is not so.
    for text in ["SET autocommit=0", "SET autocommit = OFF", "SET autocommit = (1)", "SET NAMES utf8, autocommit=0"] {
        assert!(matches!(answer(text, &about()), Some(Own::Cannot(_))), "{text}");
    }
    for text in ["SET autocommit=1", "SET @@SESSION.AUTOCOMMIT = ON, time_zone := 'SYSTEM'"] {
        assert_eq!(answer(text, &about()), Some(Own::Commit), "{text}");
    }
    assert_eq!(answer("COMMIT", &about()), Some(Own::Commit));
    assert_eq!(answer("ROLLBACK WORK", &about()), Some(Own::Rollback));
}

#[test]
fn everything_else_is_not_of_this_list() {
    let other = [
        "", ";", "SELECT", "SELECT ,", "SELECT * FROM t", "SELECT id FROM users", "SELECT 1 FROM users", "SELECT 1, id FROM t", "SELECT @@datadir", "SELECT @@hostname", "SELECT @@secure_file_priv", "SELECT USER(), SLEEP(5)", "SELECT SLEEP(5)",
        "SELECT LOAD_FILE('/etc/passwd')", "SELECT 1; DROP TABLE t", "SET GLOBAL sql_mode=''", "SET @a = 1", "SET PASSWORD = 'x'", "SET sql_log_bin=0", "SET sql_select_limit=1", "SET sql_mode", "SET NAMES", "SET", "SET sql_mode='', password='x'",
        "SELECT @@version/*!,1*/", "SELECT 1 -- x\n", "SELECT 'a\\'b'", "SHOW TABLES", "SHOW DATABASES", "SHOW VARIABLES", "SHOW GRANTS", "BEGIN; DROP TABLE t", "ROLLBACK TO a", "SAVEPOINT a", "SELECT 1 UNION SELECT 2", "SELECT 12345678901234567890",
        "SELECT (1)", "USE other", "DO 1", "SELECT 1 LIMIT 5",
    ];
    for text in other {
        assert_eq!(answer(text, &about()), None, "{text}");
    }
    assert_eq!(answer(&format!("SELECT {}1", "1,".repeat(300)), &about()), None);
    let unknown = About { found_rows: None, ..about() };
    assert!(matches!(answer("SELECT FOUND_ROWS()", &unknown), Some(Own::Cannot(_))));
}
