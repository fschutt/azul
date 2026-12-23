use super::*;

fn reads(text: &str) -> Option<Vec<String>> {
    if let Does::Reads { tables, .. } = does(text) { Some(tables) } else { None }
}

#[test]
fn what_wordpress_asks_at_a_page_is_kept() {
    for (text, tables) in [
        ("SELECT option_name, option_value FROM wp_options WHERE autoload IN ( 'yes', 'on', 'auto-on', 'auto' )", &["wp_options"][..]),
        ("SELECT option_value FROM wp_options WHERE option_name = 'WPLANG' LIMIT 1", &["wp_options"]),
        ("SELECT   wp_posts.ID\n\t\t\t\t\t FROM wp_posts  LEFT JOIN wp_term_relationships ON (wp_posts.ID = wp_term_relationships.object_id) WHERE 1=1  AND ( wp_term_relationships.term_taxonomy_id IN (2,3) ) ORDER BY wp_posts.post_date DESC LIMIT 0, 10", &["wp_posts", "wp_term_relationships"]),
        ("SELECT YEAR(post_date) AS `year`, MONTH(post_date) AS `month`, count(ID) as posts FROM wp_posts WHERE post_type = 'post' GROUP BY YEAR(post_date), MONTH(post_date)", &["wp_posts"]),
        ("SELECT UNIX_TIMESTAMP(post_date) FROM wp_posts", &["wp_posts"]),
        ("SELECT @@SESSION.sql_mode", &[]),
        ("SELECT VERSION()", &[]),
    ] {
        assert_eq!(reads(text).as_deref(), Some(&tables.iter().map(|name| (*name).to_string()).collect::<Vec<_>>()[..]), "{text}");
    }
    assert_eq!(does("SELECT SQL_CALC_FOUND_ROWS wp_posts.ID FROM wp_posts LIMIT 0, 10"), Does::Reads { tables: vec!["wp_posts".to_string()], counts: true });
    assert_eq!(does("SELECT FOUND_ROWS()"), Does::FoundRows);
}

#[test]
fn what_gives_something_else_each_time_is_only_passed_on() {
    for text in [
        "SELECT * FROM wp_posts WHERE post_date < NOW()", "SELECT * FROM t WHERE d < CURRENT_TIMESTAMP", "SELECT * FROM t ORDER BY RAND()", "SELECT UNIX_TIMESTAMP(), id FROM t", "SELECT `shop_total`(1) FROM t", "SELECT shop_total(1) FROM t",
        "SELECT SQL_NO_CACHE * FROM t", "SELECT * FROM information_schema.tables", "SELECT UUID()", "SELECT LAST_INSERT_ID()", "SELECT CONNECTION_ID()", "SELECT 1", "INSERT INTO t VALUES (1)", "SHOW TABLES",
        "SHOW FULL COLUMNS FROM `wp_options`", "DELETE FROM t", "SELECT * FROM t WHERE id = 1 FOR UPDATE", "SELECT * FROM t LOCK IN SHARE MODE",
    ] {
        assert_eq!(does(text), Does::Passes, "{text}");
    }
}

#[test]
fn what_stays_in_the_connection_makes_it_one_of_its_own() {
    for text in [
        "START TRANSACTION READ ONLY", "COMMIT AND CHAIN", "ROLLBACK TO a", "SAVEPOINT a", "LOCK TABLES t READ", "SELECT GET_LOCK('a', 1)", "SELECT @a := 1", "SELECT id INTO @x FROM t", "SET @a = 1", "SET autocommit = 0",
        "SET SESSION TRANSACTION READ WRITE", "SET transaction_read_only = 0", "SET GLOBAL sql_mode = ''", "SET SESSION sql_mode = 'ANSI_QUOTES'", "SET sql_mode = (SELECT 1)", "SET NAMES gbk", "SET NAMES utf8mb4, @a = 1", "SET tidb_multi_statement_mode = 'ON'",
        "SET sql_mode = CONCAT(@@sql_mode, ',STRICT_ALL_TABLES')", "SET ,", "CREATE TEMPORARY TABLE x (a INT)", "PREPARE a FROM 'SELECT 1'", "CALL p()", "ALTER TABLE t ADD a INT", "UPDATE t SET a = (@n := @n + 1)", "USE other", "", "SELECT FOUND_ROWS(), 1", "SELECT /*!40001 SQL_NO_CACHE */ * FROM t", "SELECT /*+ SET_VAR(transaction_read_only = 0) */ * FROM t",
    ] {
        assert_eq!(does(text), Does::Own, "{text}");
    }
}

#[test]
fn a_transaction_has_a_beginning_and_an_end() {
    for (text, is) in [("START TRANSACTION", Does::Begins), ("begin", Does::Begins), ("BEGIN WORK;", Does::Own), ("COMMIT", Does::Ends), ("ROLLBACK WORK", Does::Ends), ("BEGIN NOT ATOMIC SELECT 1", Does::Own)] {
        assert_eq!(does(text), is, "{text}");
    }
}

#[test]
fn what_a_driver_sets_at_its_start_is_said_again_on_another_connection() {
    for text in ["SET NAMES utf8mb4", "SET NAMES 'utf8mb4' COLLATE 'utf8mb4_unicode_520_ci'", "SET SESSION sql_mode='NO_ZERO_IN_DATE,NO_ZERO_DATE'", "SET sql_mode=''", "SET @@SESSION.time_zone = '+00:00', sql_mode = ''", "SET character_set_results = utf8mb4"] {
        assert_eq!(does(text), Does::Sets, "{text}");
    }
}

#[test]
fn a_quote_in_a_text_in_double_quotes_hides_no_table() {
    let text = r#"SELECT id FROM a WHERE t = "x\"" UNION SELECT id FROM b WHERE u = "y""#;
    match does(text) {
        Does::Reads { tables, .. } => assert!(tables.contains(&"b".to_string()), "{tables:?}"),
        other => assert_eq!(other, Does::Passes),
    }
}

#[test]
fn a_number_of_the_connection_is_no_answer_to_keep() {
    for text in ["SELECT @@last_insert_id FROM wp_posts LIMIT 1", "SELECT @@identity AS id FROM wp_posts LIMIT 1", "SELECT id FROM wp_posts WHERE t < @@timestamp", "SELECT table_rows FROM `information_schema`.`tables`"] {
        assert!(!matches!(does(text), Does::Reads { .. }), "{text}: {:?}", does(text));
    }
}
