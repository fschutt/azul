use super::*;

fn of(conditions: &[(&str, &[&str])]) -> Option<Rows> {
    Some(Rows(conditions.iter().map(|(column, values)| Condition { column: (*column).to_string(), values: values.iter().map(|value| (*value).to_string()).collect() }).collect()))
}

#[test]
fn the_conditions_that_every_row_has_to_meet_name_the_rows() {
    for (text, rows) in [
        ("SELECT option_value FROM wp_options WHERE option_name = 'blogname' LIMIT 1", of(&[("option_name", &["blogname"])])),
        ("SELECT * FROM wp_postmeta WHERE post_id IN (6,7) ORDER BY meta_id ASC", of(&[("post_id", &["6", "7"])])),
        ("SELECT * FROM wp_posts p WHERE p.ID = 6 AND p.post_type = 'post' AND x > 3 AND (a = 1 OR b = 2)", of(&[("id", &["6"]), ("post_type", &["post"])])),
        ("SELECT * FROM t WHERE a = 'Way'", of(&[("a", &["vai"])])),
        ("SELECT * FROM t WHERE a = 1 OR b = 2", None),
        ("SELECT * FROM t WHERE a = 1 || b = 2", None),
        ("SELECT * FROM t WHERE NOT a = 1", None),
        ("SELECT * FROM t WHERE a NOT IN (1)", None),
        ("SELECT * FROM t WHERE a BETWEEN 1 AND 2", None),
        ("SELECT * FROM t WHERE (a = 1)", None),
        ("SELECT * FROM t WHERE a = 'Ärger'", None),
        ("SELECT * FROM t WHERE a = 'x '", None),
        ("SELECT * FROM t WHERE a = '6abc'", None),
        ("SELECT * FROM t WHERE a = 007", None),
        ("SELECT * FROM t WHERE a = ''", None),
        ("SELECT * FROM t WHERE a = 'a''b'", None),
        ("SELECT * FROM t WHERE a = b", None),
        ("SELECT * FROM t WHERE a = -1", None),
        ("SELECT * FROM t WHERE a = 1 = 0", None),
        ("SELECT * FROM t WHERE a = ?", None),
        ("SELECT * FROM t WHERE LOWER(a) = 'x'", None),
        ("SELECT * FROM t WHERE a = 'x' COLLATE utf8mb4_bin", None),
        ("SELECT * FROM t WHERE a IN (SELECT 1)", None),
        ("SELECT * FROM t JOIN u ON t.a = u.a WHERE a = 1", None),
        ("SELECT * FROM t WHERE a = 1 UNION SELECT * FROM t", None),
        ("SELECT * FROM t", None),
    ] {
        assert_eq!(read(text), rows, "{text}");
    }
}

#[test]
fn a_write_names_its_rows_when_none_comes_from_or_goes_to_others() {
    let unique: HashSet<String> = ["option_id", "option_name"].map(str::to_string).into();
    for (text, rows) in [
        ("UPDATE `wp_postmeta` SET `meta_value` = '1:1' WHERE `post_id` = 6 AND `meta_key` = '_edit_lock'", of(&[("post_id", &["6"]), ("meta_key", &["_edit_lock"])])),
        ("UPDATE wp_options SET option_name = 'b' WHERE option_name = 'a' AND autoload = 'no'", of(&[("autoload", &["no"])])),
        ("UPDATE wp_options SET option_name = 'b' WHERE option_name = 'a'", None),
        ("UPDATE t SET a = 1", None),
        ("UPDATE t, u SET t.a = 1 WHERE t.b = u.b", None),
        ("UPDATE t SET a = (SELECT 1) WHERE b = 1", None),
        ("DELETE FROM wp_options WHERE option_name = 'a'", of(&[("option_name", &["a"])])),
        ("DELETE FROM a USING a, b WHERE a.x = 1", None),
        ("INSERT INTO `wp_options` (`option_name`, `option_value`, `n`) VALUES ('a', NOW(), 5)", of(&[("option_name", &["a"]), ("n", &["5"])])),
        ("INSERT INTO `wp_options` (`option_name`, `option_value`, `autoload`) VALUES ('a', '1', 'off') ON DUPLICATE KEY UPDATE `option_name` = VALUES(`option_name`)", of(&[("option_name", &["a"])])),
        ("INSERT INTO wp_options (option_id, option_name) VALUES (1, 'a') ON DUPLICATE KEY UPDATE option_name = 'b'", None),
        ("INSERT INTO wp_options (option_value) VALUES ('a') ON DUPLICATE KEY UPDATE option_name = 'b'", None),
        ("REPLACE INTO wp_options (option_name, option_value) VALUES ('a', 'x')", of(&[("option_name", &["a"])])),
        ("INSERT INTO t (a) VALUES ('x'), ('y')", None),
        ("INSERT INTO t VALUES ('x')", None),
        ("INSERT INTO t (a) SELECT a FROM u", None),
        ("INSERT INTO t (a, b) VALUES (?, ?)", None),
        ("INSERT INTO t SET a = 'x'", None),
        ("UPDATE t /*!, u */ SET a = 1 WHERE b = 1", None),
        ("TRUNCATE t", None),
    ] {
        assert_eq!(written(text, Some(&unique)), rows, "{text}");
    }
    assert_eq!(written("REPLACE INTO t (a) VALUES ('x')", None), None, "nobody knows the keys");
}

#[test]
fn two_sets_of_rows_are_apart_when_a_column_would_need_two_values() {
    let rows = |text: &str| read(&format!("SELECT a FROM t WHERE {text}")).unwrap();
    assert!(rows("n = 'a'").is_apart_from(&rows("n = 'b' AND x = 1")) && rows("n IN (1, 2)").is_apart_from(&rows("n = 3")));
    assert!(!rows("n = 'a'").is_apart_from(&rows("n = 'A'")) && !rows("n = 'a'").is_apart_from(&rows("x = 'b'")) && !rows("n IN (1, 2)").is_apart_from(&rows("n IN (2, 3)")));
}
